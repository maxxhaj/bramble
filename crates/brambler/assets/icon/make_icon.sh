#!/bin/sh
# Draw the app icon (the wolf mark on navy, saffron eyes: the app's palette) and write Bramble.icns here.
# Needs macOS: swift, sips, iconutil.
set -e
cd "$(dirname "$0")"
python3 - <<'PY' > /tmp/bramble-facets.json
import json, sys
sys.path.insert(0, "../brand")
import make_face as f
print(json.dumps({"facets": [[t, p] for t, p in f.FACETS], "eye": f.EYE}))
PY
cat > /tmp/bramble-icon.swift <<'SW'
import AppKit
let d = try! JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: "/tmp/bramble-facets.json"))) as! [String: Any]
let facets = d["facets"] as! [[Any]]
let eye = d["eye"] as! String
func pts(_ s: String) -> [CGPoint] { s.split(separator: " ").map { let a = $0.split(separator: ",").map { Double($0)! }; return CGPoint(x: a[0], y: a[1]) } }
let S: CGFloat = 1024
let img = NSImage(size: NSSize(width: S, height: S))
img.lockFocus()
let ctx = NSGraphicsContext.current!.cgContext
// macOS icon grid: the shape fills 824 of 1024
let body = CGRect(x: 100, y: 100, width: 824, height: 824)
let path = CGPath(roundedRect: body, cornerWidth: 185, cornerHeight: 185, transform: nil)
ctx.addPath(path); ctx.clip()
let g = CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: [NSColor(red: 0.082, green: 0.102, blue: 0.208, alpha: 1).cgColor, NSColor(red: 0.043, green: 0.051, blue: 0.102, alpha: 1).cgColor] as CFArray, locations: [0, 1])!
ctx.drawLinearGradient(g, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
let tones = [NSColor(red: 0.29, green: 0.32, blue: 0.44, alpha: 1), NSColor(red: 0.55, green: 0.58, blue: 0.71, alpha: 1), NSColor(red: 0.94, green: 0.90, blue: 0.85, alpha: 1)]
// the face on a 100 x 100 field, centred, 560 px wide; y is flipped
let k: CGFloat = 5.6, ox: CGFloat = 512 - 280, oy: CGFloat = 512 - 280
func P(_ p: CGPoint, mirror: Bool) -> CGPoint { CGPoint(x: ox + (mirror ? 100 - p.x : p.x) * k, y: oy + (100 - p.y) * k) }
for mirror in [false, true] {
  for f in facets {
    let q = pts(f[1] as! String)
    ctx.beginPath(); ctx.move(to: P(q[0], mirror: mirror)); for p in q.dropFirst() { ctx.addLine(to: P(p, mirror: mirror)) }; ctx.closePath()
    ctx.setFillColor(tones[f[0] as! Int].cgColor); ctx.fillPath()
  }
  let e = pts(eye)
  ctx.beginPath(); ctx.move(to: P(e[0], mirror: mirror)); for p in e.dropFirst() { ctx.addLine(to: P(p, mirror: mirror)) }; ctx.closePath()
  ctx.setFillColor(NSColor(red: 0.949, green: 0.757, blue: 0.306, alpha: 1).cgColor); ctx.fillPath()
}
img.unlockFocus()
let rep = NSBitmapImageRep(data: img.tiffRepresentation!)!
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
