#!/usr/bin/env bash
# Build the web version and publish it to GitHub Pages (any static host works the same way:
# upload the web/ folder). Everything runs on the phone or computer that opens it; the host only
# hands out the files.
#
#   scripts/publish-web.sh OWNER/REPO
#
# Pushes the built files to the gh-pages branch of OWNER/REPO (replacing what was there).
# Then, once, on GitHub: Settings > Pages > Source: "Deploy from a branch", branch gh-pages, / (root).
# The app is then at https://OWNER.github.io/REPO/ ; on a phone open it and use
# "Add to Home Screen" for an app icon. It keeps working offline after the first visit.
#
# Note: GitHub Pages sites are public, even from a private repository (Pages on a private
# repository needs a paid GitHub plan). The site holds only the app, never your drawings.
set -euo pipefail
cd "$(dirname "$0")/.."
REPO="${1:?usage: scripts/publish-web.sh OWNER/REPO}"
./scripts/build-web.sh
OUT=$(mktemp -d)
trap 'rm -rf "$OUT"' EXIT
cp -r web/index.html web/manifest.json web/sw.js web/icon.svg web/icon-512.png "$OUT"/
mkdir -p "$OUT/pkg" && cp web/pkg/sheetforge.js web/pkg/sheetforge_bg.wasm "$OUT/pkg/"
touch "$OUT/.nojekyll"   # serve files as they are
# A new cache name per publish, so phones drop the old copy once they've fetched the new one.
# (Written out and moved back: `sed -i` differs between Linux and macOS.)
sed "s/sheetforge-v1/sheetforge-$(date +%Y%m%d%H%M%S)/" "$OUT/sw.js" > "$OUT/sw.js.new" && mv "$OUT/sw.js.new" "$OUT/sw.js"
git -C "$OUT" init -q -b gh-pages
git -C "$OUT" add -A
git -C "$OUT" -c user.name="SheetForge publish" -c user.email="noreply@localhost" commit -q -m "SheetForge web $(git rev-parse --short HEAD)"
git -C "$OUT" push -q -f "https://github.com/$REPO.git" gh-pages
echo "Published. Turn on Pages for $REPO (branch gh-pages) once; then open https://${REPO%%/*}.github.io/${REPO#*/}/"
