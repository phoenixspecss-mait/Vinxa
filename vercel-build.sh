#!/usr/bin/env bash
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"
if ! command -v rustup >/dev/null 2>&1; then
  curl --fail --silent --show-error --location --retry 3 https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
fi
rustup toolchain install 1.100.1 --profile minimal --target wasm32-unknown-unknown
export RUSTUP_TOOLCHAIN=1.100.1
export CARGO_TERM_COLOR=never
export CARGO_HTTP_MULTIPLEXING=false

case "$(uname -m)" in
  x86_64) trunk_arch=x86_64 ;;
  aarch64) trunk_arch=aarch64 ;;
  *) printf 'Unsupported Vercel build architecture\n' >&2; exit 1 ;;
esac

build_tools="$(mktemp -d)"
trap 'rm -rf "$build_tools"' EXIT
trunk_archive="trunk-${trunk_arch}-unknown-linux-musl.tar.gz"
trunk_url="https://github.com/trunk-rs/trunk/releases/download/v0.21.14/${trunk_archive}"
curl --fail --silent --show-error --location --retry 3 "$trunk_url" -o "${build_tools}/${trunk_archive}"
curl --fail --silent --show-error --location --retry 3 "${trunk_url}.sha256" -o "${build_tools}/trunk.sha256"
trunk_sha="$(awk 'NR == 1 {print $1}' "${build_tools}/trunk.sha256")"
printf '%s  %s\n' "$trunk_sha" "${build_tools}/${trunk_archive}" | sha256sum --check --status
tar -xzf "${build_tools}/${trunk_archive}" -C "$build_tools"

"${build_tools}/trunk" build --release
cp -R font-licenses dist/font-licenses

if [[ "${VERCEL_ENV:-}" == "preview" ]]; then
  cargo test --manifest-path backend/Cargo.toml --no-default-features --test mock_contract
fi
