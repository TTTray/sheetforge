#!/usr/bin/env bash
# Build and install SheetForge for the current user (~/.local).
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release
BIN="${PREFIX:-$HOME/.local}/bin"
SHARE="${PREFIX:-$HOME/.local}/share"
install -Dm755 target/release/sheetforge "$BIN/sheetforge"
install -Dm755 target/release/sheetforge-mcp "$BIN/sheetforge-mcp"
install -Dm644 packaging/sheetforge.desktop "$SHARE/applications/sheetforge.desktop"
install -Dm644 packaging/sheetforge.svg "$SHARE/icons/hicolor/scalable/apps/sheetforge.svg"
install -Dm644 packaging/icons/16.png "$SHARE/icons/hicolor/16x16/apps/sheetforge.png"
install -Dm644 packaging/icons/32.png "$SHARE/icons/hicolor/32x32/apps/sheetforge.png"
install -Dm644 packaging/icons/48.png "$SHARE/icons/hicolor/48x48/apps/sheetforge.png"
install -Dm644 packaging/icons/64.png "$SHARE/icons/hicolor/64x64/apps/sheetforge.png"
install -Dm644 packaging/icons/128.png "$SHARE/icons/hicolor/128x128/apps/sheetforge.png"
install -Dm644 packaging/icons/512.png "$SHARE/icons/hicolor/512x512/apps/sheetforge.png"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$SHARE/icons/hicolor" || true
command -v update-desktop-database >/dev/null && update-desktop-database "$SHARE/applications" || true
echo "Installed to $BIN. Register the MCP server with:  claude mcp add --scope user sheetforge -- $BIN/sheetforge-mcp"
