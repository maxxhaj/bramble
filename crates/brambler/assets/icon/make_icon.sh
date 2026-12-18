#!/bin/sh
# Render bramble.svg (a terminal prompt with a bramble sprig) into Bramble.icns. Needs macOS: swift, sips, iconutil.
set -e
cd "$(dirname "$0")"
cat > /tmp/bramble-icon.swift <<'SW'
import AppKit
let img = NSImage(contentsOf: URL(fileURLWithPath: "bramble.svg"))!
let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1024, pixelsHigh: 1024, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
img.draw(in: NSRect(x: 0, y: 0, width: 1024, height: 1024))
NSGraphicsContext.restoreGraphicsState()
try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "/tmp/bramble-1024.png"))
SW
swift /tmp/bramble-icon.swift
rm -rf Bramble.iconset && mkdir Bramble.iconset
for s in 16 32 128 256 512; do
  sips -z $s $s /tmp/bramble-1024.png --out Bramble.iconset/icon_${s}x${s}.png >/dev/null
  sips -z $((s*2)) $((s*2)) /tmp/bramble-1024.png --out Bramble.iconset/icon_${s}x${s}@2x.png >/dev/null
done
iconutil -c icns Bramble.iconset -o Bramble.icns
rm -rf Bramble.iconset
echo "wrote Bramble.icns"
