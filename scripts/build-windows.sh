#!/usr/bin/env bash
# Cross-compile Windows x64 binaries from Linux with cargo-xwin (MSVC target).
# One-time: cargo install cargo-xwin && rustup target add x86_64-pc-windows-msvc
# (cargo-xwin downloads the Windows SDK/CRT on first use; that requires accepting Microsoft's license.)
set -euo pipefail
cd "$(dirname "$0")/.."
CARGO_TARGET_DIR=target/win cargo xwin build --release --target x86_64-pc-windows-msvc
mkdir -p dist/windows
cp target/win/x86_64-pc-windows-msvc/release/sheetforge.exe target/win/x86_64-pc-windows-msvc/release/sheetforge-mcp.exe dist/windows/
echo "Windows binaries in dist/windows/"
