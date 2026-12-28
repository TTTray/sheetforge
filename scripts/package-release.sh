#!/usr/bin/env bash
# Build the files of a release into dist/release/: SheetForge.exe (all most people need), a .zip
# for Windows (the Update button uses it), one for Linux, and their checksums. The names stay the same from release to release: the Update button and the README's
# download links look for them.
#
#   scripts/package-release.sh [windows] [linux]      (both when none is named)
#
# Then, with the version in Cargo.toml committed and pushed:
#   gh release create v<version> dist/release/* --title "SheetForge <version>" --notes-file <notes>
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
WHAT="${*:-windows linux}"
OUT=dist/release
mkdir -p "$OUT"
rm -f "$OUT"/sheetforge-*.zip "$OUT/SheetForge.exe" "$OUT/SHA256SUMS.txt"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

# pack ZIP TARGET START FILES PROGRAM...
pack() {
  local zip=$1 target=$2 start=$3 files=$4; shift 4
  local dir="$TMP/$target/SheetForge"
  mkdir -p "$dir"
  install -m755 "$@" "$dir/"
  cp LICENSE-MIT LICENSE-APACHE THIRD-PARTY.md docs/USER_GUIDE.md "$dir/"
  scripts/licenses.py "$target" > "$dir/THIRD-PARTY-LICENSES.txt"
  V="$VERSION" START="$start" FILES="$files" python3 - > "$dir/README.txt" <<'P'
import os
t = open("packaging/README-package.txt").read()
for k, v in (("@VERSION@", os.environ["V"]), ("@START@", os.environ["START"]), ("@FILES@", os.environ["FILES"])):
    t = t.replace(k, v)
print(t, end="")
P
  if [[ $target == *windows* ]]; then sed -i 's/$/\r/' "$dir/README.txt"; fi
  (cd "$TMP/$target" && zip -q -X -r - SheetForge) > "$OUT/$zip"
}

# Both builds at once.
build_linux() {
  local S=$'\x1f'
  CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~$S--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo$S--remap-path-prefix=${RUSTUP_HOME:-$HOME/.rustup}=/rustup$S--remap-path-prefix=$PWD=/sheetforge" \
    CARGO_TARGET_DIR=target/linux cargo build --release --locked -p sheetforge -p sheetforge-mcp
}
PIDS=()
if [[ " $WHAT " == *" windows "* ]]; then scripts/build-windows.sh & PIDS+=($!); fi
if [[ " $WHAT " == *" linux "* ]]; then build_linux & PIDS+=($!); fi
for p in "${PIDS[@]}"; do wait "$p"; done

if [[ " $WHAT " == *" windows "* ]]; then
  pack sheetforge-windows-x64.zip x86_64-pc-windows-msvc \
"TO START
Unzip the whole folder somewhere you can write to, like Documents (not Program Files), and
double-click sheetforge.exe. Nothing gets installed.
The first time, Windows may say \"Windows protected your PC\", because these files aren't signed.
Click \"More info\", then \"Run anyway\"." \
"sheetforge.exe       the app
sheetforge-mcp.exe   lets an AI assistant drive the app (optional)
USER_GUIDE.md        the manual" dist/windows/sheetforge.exe dist/windows/sheetforge-mcp.exe
  cp dist/windows/sheetforge.exe "$OUT/SheetForge.exe"
fi
if [[ " $WHAT " == *" linux "* ]]; then
  pack sheetforge-linux-x86_64.zip x86_64-unknown-linux-gnu \
"TO START
Unzip the folder and run ./sheetforge. For a menu entry and icon, build it from the source with
scripts/install.sh instead. That is also the way if it says GLIBC is too old." \
"sheetforge        the app
sheetforge-mcp    lets an AI assistant drive the app (optional)
USER_GUIDE.md     the manual" target/linux/release/sheetforge target/linux/release/sheetforge-mcp
fi
(cd "$OUT" && sha256sum *.exe *.zip > SHA256SUMS.txt && cat SHA256SUMS.txt && ls -la)
