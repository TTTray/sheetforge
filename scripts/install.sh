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
command -v update-desktop-database >/dev/null && update-desktop-database "$SHARE/applications" || true
echo "Installed to $BIN. Register the MCP server with:  claude mcp add --scope user sheetforge -- $BIN/sheetforge-mcp"
