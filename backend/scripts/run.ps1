$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust Cargo is required to build the backend.' }
$useTunnel = $env:RECAP_TUNNEL -ne '0'
if ($useTunnel -and -not (Get-Command cloudflared -ErrorAction SilentlyContinue)) {
    throw 'cloudflared is required for a Quick Tunnel. Set RECAP_TUNNEL=0 for loopback only.'
}
if ($args -contains '--mock-stt') {
    if (-not $env:STORE) { $env:STORE='memory' }
    & cargo build --no-default-features --bin recap-backend
} else {
    & cargo build --bin recap-backend
}
if ($LASTEXITCODE -ne 0) { throw 'Could not build RECAP.' }

if (-not $env:BIND_ADDR) { $env:BIND_ADDR = '127.0.0.1:8080' }
$localUrl = "http://$env:BIND_ADDR"
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$executable = Join-Path $target 'debug/recap-backend.exe'
$logs = Join-Path ([System.IO.Path]::GetTempPath()) ("recap-" + [Guid]::NewGuid().ToString('N'))
New-Item -Path $logs -ItemType Directory | Out-Null

function Test-RecapHealth([string] $Url) {
    try {
        $result = Invoke-WebRequest -Uri "$Url/health" -TimeoutSec 4 -UseBasicParsing
        return $result.StatusCode -eq 200 -and $result.Content -eq 'ready'
    } catch {
        return $false
    }
}

$backend = $null
$tunnel = $null
try {
    $backendOptions = @{ FilePath = $executable; PassThru = $true; NoNewWindow = $true }
    if ($args.Count -gt 0) { $backendOptions.ArgumentList = $args }
    $backend = Start-Process @backendOptions
    $ready = $false
    for ($count = 0; $count -lt 90; $count++) {
        if ($backend.HasExited) { throw "RECAP exited with code $($backend.ExitCode)." }
        if (Test-RecapHealth $localUrl) { $ready = $true; break }
        Start-Sleep -Seconds 1
    }
    if (-not $ready) { throw 'RECAP did not become ready. Check the boot log above.' }
    Write-Host "Local health  $localUrl/health"
    if (-not $useTunnel) { $backend.WaitForExit(); exit $backend.ExitCode }

    $errorLog = Join-Path $logs 'tunnel.stderr'
    $outputLog = Join-Path $logs 'tunnel.stdout'
    $tunnel = Start-Process -FilePath 'cloudflared' -ArgumentList @('tunnel', '--url', $localUrl) -PassThru -NoNewWindow -RedirectStandardError $errorLog -RedirectStandardOutput $outputLog

    $public = $null
    $reachable = $false
    for ($count = 0; $count -lt 60; $count++) {
        $content = (Get-Content $errorLog, $outputLog -Raw -ErrorAction SilentlyContinue) -join "`n"
        if ($content -match 'https://[a-z0-9-]+\.trycloudflare\.com') {
            $public = $Matches[0]
            if (Test-RecapHealth $public) { $reachable = $true; break }
        }
        if ($tunnel.HasExited) { break }
        Start-Sleep -Seconds 1
    }
    if (-not $reachable) { Get-Content $errorLog; throw 'Quick Tunnel did not reach RECAP.' }
    Write-Host "RECAP_API_URL  $public"
    Write-Host ('RECAP_WS_URL   ' + ($public -replace '^https://', 'wss://') + '/ws')
    while (-not $backend.HasExited -and -not $tunnel.HasExited) { Start-Sleep -Seconds 1 }
    throw 'RECAP or Cloudflare Tunnel stopped.'
} finally {
    if ($tunnel -and -not $tunnel.HasExited) { Stop-Process -Id $tunnel.Id -ErrorAction SilentlyContinue }
    if ($backend -and -not $backend.HasExited) { Stop-Process -Id $backend.Id -ErrorAction SilentlyContinue }
    Remove-Item $logs -Recurse -Force -ErrorAction SilentlyContinue
}
