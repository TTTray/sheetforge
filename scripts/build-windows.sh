#!/usr/bin/env bash
# Cross-compile Windows x64 binaries from Linux with cargo-xwin (MSVC target).
# One-time: cargo install cargo-xwin && rustup target add x86_64-pc-windows-msvc
# (cargo-xwin downloads the Windows SDK/CRT on first use; that requires accepting Microsoft's license.)
set -euo pipefail
cd "$(dirname "$0")/.."
# The C runtime goes inside the .exe files, so they run on a PC without the Visual C++ runtime.
# The rest keeps this computer's folder and user names out of them (see build-web.sh).
S=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=+crt-static$S--remap-path-prefix=$HOME=~$S--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo$S--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup$S--remap-path-prefix=$PWD=/sheetforge"
CARGO_TARGET_DIR=target/win cargo xwin build --release --locked --target x86_64-pc-windows-msvc
mkdir -p dist/windows
cp target/win/x86_64-pc-windows-msvc/release/sheetforge.exe target/win/x86_64-pc-windows-msvc/release/sheetforge-mcp.exe dist/windows/
echo "Windows binaries in dist/windows/"
