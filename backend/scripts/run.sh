#!/usr/bin/env bash
set -euo pipefail

cd "$(cd "$(dirname "$0")/.." && pwd)"
command -v cargo >/dev/null || { printf '%s\n' 'Rust Cargo is required to build the backend.' >&2; exit 1; }
command -v curl >/dev/null || { printf '%s\n' 'curl is required to check backend readiness.' >&2; exit 1; }

tunnel_enabled="${RECAP_TUNNEL:-1}"
if [[ "$tunnel_enabled" = 1 ]]; then
  command -v cloudflared >/dev/null || { printf '%s\n' 'cloudflared is required for a Quick Tunnel. Set RECAP_TUNNEL=0 for loopback only.' >&2; exit 1; }
fi

mock=0
for argument in "$@"; do
  if [[ "$argument" = --mock-stt ]]; then mock=1; fi
done
if [[ "$mock" = 1 ]]; then
  export STORE="${STORE:-memory}"
  cargo build --no-default-features --bin recap-backend
else
  cargo build --bin recap-backend
fi

export BIND_ADDR="${BIND_ADDR:-127.0.0.1:8080}"
server_url="http://$BIND_ADDR"
server_binary="${CARGO_TARGET_DIR:-target}/debug/recap-backend"
if [[ "$server_binary" != /* && "$server_binary" != ./* ]]; then server_binary="./$server_binary"; fi
logs="$(mktemp -d)"
backend_pid=""
tunnel_pid=""
cleanup() {
  if [[ -n "$tunnel_pid" ]]; then kill "$tunnel_pid" 2>/dev/null || true; fi
  if [[ -n "$backend_pid" ]]; then kill -INT "$backend_pid" 2>/dev/null || true; fi
  if [[ -n "$tunnel_pid" ]]; then wait "$tunnel_pid" 2>/dev/null || true; fi
  if [[ -n "$backend_pid" ]]; then wait "$backend_pid" 2>/dev/null || true; fi
  rm -rf "$logs"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

"$server_binary" "$@" &
backend_pid=$!
ready=0
for (( attempt=0; attempt<90; attempt++ )); do
  if ! kill -0 "$backend_pid" 2>/dev/null; then wait "$backend_pid"; exit 1; fi
  if curl --silent --fail --max-time 3 "$server_url/health" >/dev/null 2>&1; then ready=1; break; fi
  sleep 1
done
[[ "$ready" = 1 ]] || { printf '%s\n' 'RECAP did not become ready. Check the boot log above.' >&2; exit 1; }
printf 'Local health  %s/health\n' "$server_url"

if [[ "$tunnel_enabled" = 0 ]]; then
  wait "$backend_pid"
  exit
fi

cloudflared tunnel --url "$server_url" > "$logs/tunnel.log" 2>&1 &
tunnel_pid=$!
public=""
for (( attempt=0; attempt<60; attempt++ )); do
  public="$(sed -nE 's,.*(https://[a-z0-9-]+\.trycloudflare\.com).*,\1,p' "$logs/tunnel.log" | head -n 1)"
  if [[ -n "$public" ]] && curl --silent --fail --max-time 3 "$public/health" >/dev/null 2>&1; then break; fi
  if ! kill -0 "$tunnel_pid" 2>/dev/null; then break; fi
  sleep 1
done
if [[ -z "$public" ]] || ! curl --silent --fail --max-time 5 "$public/health" >/dev/null 2>&1; then
  cat "$logs/tunnel.log" >&2
  printf '%s\n' 'Quick Tunnel did not reach RECAP.' >&2
  exit 1
fi
printf 'RECAP_API_URL  %s\nRECAP_WS_URL   wss://%s/ws\n' "$public" "${public#https://}"

while kill -0 "$backend_pid" 2>/dev/null && kill -0 "$tunnel_pid" 2>/dev/null; do sleep 1; done
printf '%s\n' 'RECAP or Cloudflare Tunnel stopped.' >&2
exit 1
