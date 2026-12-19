#!/usr/bin/env bash
# Build SheetForge for the web (phones, tablets, any browser) into web/.
# One-time: rustup target add wasm32-unknown-unknown
#           cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock>
# Then serve the folder, e.g.:  scripts/serve-web.sh   (or any static web server)
set -euo pipefail
cd "$(dirname "$0")/.."
# Keep this computer's folder and user names out of the built file (panic messages carry source
# paths). The later remaps win, so the most specific comes last. Encoded flags allow spaces.
S=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~$S--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo$S--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup$S--remap-path-prefix=$PWD=/sheetforge"
# Keep the wasm feature section wasm-bindgen reads (the desktop profile strips symbols).
CARGO_PROFILE_RELEASE_STRIP=false CARGO_TARGET_DIR=target/wasm cargo build --release --target wasm32-unknown-unknown -p sheetforge
wasm-bindgen --target web --no-typescript --remove-name-section --remove-producers-section --out-dir web/pkg --out-name sheetforge \
  target/wasm/wasm32-unknown-unknown/release/sheetforge.wasm
# Optional: shrink it further when Binaryen's wasm-opt is installed.
if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int -o web/pkg/sheetforge_bg.wasm web/pkg/sheetforge_bg.wasm
fi
ls -la web/pkg
echo "Web build in web/ — serve it with scripts/serve-web.sh"
