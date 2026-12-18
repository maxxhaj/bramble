#!/bin/sh
# The bramble icon: a thorny vine bent into a terminal prompt, berries, a glowing cursor.
# gen.py writes the SVGs (bramble.svg = Mac plate, bramble-full.svg = square for connector/store/favicon,
# bramble-fg.svg = Android adaptive foreground); render.swift draws them with WebKit (full filter support).
# This script rebuilds Bramble.icns and the 512 px square. Needs macOS: python3, swiftc, sips, iconutil.
set -e
cd "$(dirname "$0")"
python3 gen.py bramble.svg
swiftc -O render.swift -o /tmp/bramble-render 2>/dev/null
/tmp/bramble-render bramble.svg /tmp/bramble-2x.png 1024
sips -Z 1024 /tmp/bramble-2x.png --out /tmp/bramble-1024.png >/dev/null
/tmp/bramble-render bramble-full.svg /tmp/bramble-full-2x.png 1024
sips -Z 512 /tmp/bramble-full-2x.png --out bramble-512.png >/dev/null
rm -rf Bramble.iconset && mkdir Bramble.iconset
for s in 16 32 128 256 512; do
  sips -z $s $s /tmp/bramble-1024.png --out Bramble.iconset/icon_${s}x${s}.png >/dev/null
  sips -z $((s*2)) $((s*2)) /tmp/bramble-1024.png --out Bramble.iconset/icon_${s}x${s}@2x.png >/dev/null
done
iconutil -c icns Bramble.iconset -o Bramble.icns
rm -rf Bramble.iconset
echo "wrote Bramble.icns and bramble-512.png"
