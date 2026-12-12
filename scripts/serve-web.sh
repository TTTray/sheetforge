#!/usr/bin/env bash
# Serve the web build on your network so a phone or tablet on the same Wi-Fi can open it.
set -euo pipefail
cd "$(dirname "$0")/../web"
PORT="${1:-8080}"
# Linux has `hostname -I`; macOS doesn't (ask for the Wi-Fi / Ethernet address instead).
IP=$( { hostname -I 2>/dev/null || ipconfig getifaddr en0 2>/dev/null || ipconfig getifaddr en1 2>/dev/null || true; } | awk '{print $1}')
echo "On this computer:  http://localhost:$PORT"
[ -n "$IP" ] && echo "On your phone (same Wi-Fi):  http://$IP:$PORT"
exec python3 -m http.server "$PORT" --bind 0.0.0.0
