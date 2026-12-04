$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$models = New-Item -Path 'models' -ItemType Directory -Force
$temp = New-Item -Path (Join-Path $models.FullName ('.recap-download-' + [Guid]::NewGuid().ToString('N'))) -ItemType Directory
$release = 'https://github.com/k2-fsa/sherpa-onnx/releases/download'

function Get-ReleaseFile([string] $Uri, [string] $Output) {
    for ($attempt=1; $attempt -le 3; $attempt++) {
        try {
            Invoke-WebRequest -Uri $Uri -OutFile $Output -UseBasicParsing
            return
        } catch {
            if ($attempt -eq 3) { throw }
            Start-Sleep -Seconds $attempt
        }
    }
}

function Install-Model([string] $Name) {
    if (Test-Path (Join-Path $models.FullName $Name) -PathType Container) { return }
    Write-Host "Fetching $Name"
    $archive = Join-Path $temp.FullName "$Name.tar.bz2"
    Get-ReleaseFile "$release/asr-models/$Name.tar.bz2" $archive
    & tar -xjf $archive -C $temp.FullName
    if ($LASTEXITCODE -ne 0) { throw "Could not extract $Name" }
    $directory = Join-Path $temp.FullName $Name
    if (-not (Test-Path $directory -PathType Container)) { throw "Missing model folder in $Name" }
    Move-Item $directory $models.FullName
    Remove-Item $archive
}

function Install-Asset([string] $Asset, [string] $Name) {
    $output = Join-Path $models.FullName $Name
    if ((Test-Path $output -PathType Leaf) -and (Get-Item $output).Length -gt 0) { return }
    Write-Host "Fetching $Name"
    $staged = Join-Path $temp.FullName $Name
    Get-ReleaseFile "$release/$Asset" $staged
    Move-Item -Path $staged -Destination $output -Force
}

try {
    Install-Model 'sherpa-onnx-streaming-zipformer-en-2023-06-26'
    Install-Model 'sherpa-onnx-whisper-base'
    Install-Asset 'asr-models/silero_vad.onnx' 'silero_vad.onnx'
    Install-Asset 'speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx' 'speaker_embedding.onnx'
    Write-Host 'Sherpa models are in ./models.'
} finally {
    Remove-Item $temp.FullName -Recurse -Force
}
