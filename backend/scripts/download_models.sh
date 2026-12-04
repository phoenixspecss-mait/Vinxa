#!/usr/bin/env bash
set -euo pipefail

cd "$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p models
download_dir="$(mktemp -d models/.recap-download.XXXXXX)"
trap 'rm -rf "$download_dir"' EXIT
release=https://github.com/k2-fsa/sherpa-onnx/releases/download

fetch() {
  curl --fail --silent --show-error --location --retry 3 --connect-timeout 20 "$1" -o "$2"
}

install_archive() {
  local model="$1"
  if [[ -d "models/$model" ]]; then return; fi
  local payload="$download_dir/$model.tar.bz2"
  printf 'Fetching %s\n' "$model"
  fetch "$release/asr-models/$model.tar.bz2" "$payload"
  tar -xjf "$payload" -C "$download_dir"
  if [[ ! -d "$download_dir/$model" ]]; then printf 'Missing model folder in %s\n' "$payload" >&2; exit 1; fi
  mv "$download_dir/$model" models/
  rm "$payload"
}

install_asset() {
  local asset="$1"
  local destination="$2"
  if [[ -s "models/$destination" ]]; then return; fi
  printf 'Fetching %s\n' "$destination"
  fetch "$release/$asset" "$download_dir/$destination"
  mv "$download_dir/$destination" "models/$destination"
}

install_archive sherpa-onnx-streaming-zipformer-en-2023-06-26
install_archive sherpa-onnx-whisper-base
install_asset asr-models/silero_vad.onnx silero_vad.onnx
install_asset speaker-recongition-models/3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx speaker_embedding.onnx
printf '%s\n' 'Sherpa models are in ./models.'
