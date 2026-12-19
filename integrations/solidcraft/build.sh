#!/usr/bin/env bash
# Build the "Send to SheetForge" SolidCraft plugin into sheetforge.zip.
# Needs: rustup target add wasm32-unknown-unknown ; cargo install wasm-tools ; solidcraft-cli
set -euo pipefail
cd "$(dirname "$0")"
# Keep this computer's folder and user names out of the plugin (panic messages carry source paths).
S=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~$S--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo$S--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup$S--remap-path-prefix=$(cd ../.. && pwd)=/sheetforge"
( cd sheetforge-src && cargo build --release --target wasm32-unknown-unknown )
wasm-tools component new sheetforge-src/target/wasm32-unknown-unknown/release/sheetforge_solidcraft_plugin.wasm -o sheetforge/sheetforge.wasm
solidcraft-cli plugin check sheetforge
solidcraft-cli plugin test sheetforge --require-cases
rm -f sheetforge.zip
( cd sheetforge && zip -q ../sheetforge.zip plugin.json sheetforge.wasm )
echo "Built $(pwd)/sheetforge.zip — install it in SolidCraft: Preferences › Plugins › Install plugin…"
echo "When asked for the 'inbox' folder, choose SheetForge's inbox (default ~/SheetForge/Inbox)."
