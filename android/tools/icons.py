#!/usr/bin/env python3
"""Converts the Mac's icons (Lucide line set + the wolf brand set) into Android
VectorDrawables, so the phone draws the very same shapes. Run from the repo root:
  python3 android/tools/icons.py LUCIDE_DIR
Writes android/app/src/main/res/drawable/ic_<name>.xml (white; tinted in Compose)."""
import re, sys, xml.etree.ElementTree as ET
from pathlib import Path

LUCIDE = Path(sys.argv[1])
BRAND = Path("crates/brambler/assets/brand/ico")
OUT = Path("android/app/src/main/res/drawable")
# Names the app uses. Same map as crates/brambler/src/brand.rs wolf_for.
WOLF = {"bot": "claude", "sparkles": "agy", "terminal": "shell", "layout-grid": "home",
        "square-terminal": "live", "folder-open": "files", "folder": "files", "git-branch": "git",
        "globe": "web", "braces": "client", "cpu": "procs", "server-cog": "services",
        "users": "team", "search": "search", "panel-left": "sessions"}
LINE = ["x", "plus", "check", "chevron-left", "chevron-right", "chevron-down", "arrow-up", "arrow-down",
        "rotate-cw", "refresh-cw", "play", "square", "trash", "git-pull-request", "git-commit-horizontal",
        "file", "file-text", "image", "settings", "ellipsis", "send", "eye", "maximize", "link", "qr-code",
        "clipboard", "copy", "download", "upload", "power", "log-out", "scroll-text", "database",
        "wifi-off", "keyboard", "circle-alert", "shield", "asterisk", "users", "search", "zap", "history",
        "arrow-left", "external-link", "message-square", "git-merge", "file-diff", "list-tree"]

def num(v): return float(v or 0)

def shape_to_d(el):
    t = el.tag.split('}')[-1]; a = el.attrib
    if t == "path": return a["d"]
    if t == "line": return f"M{a['x1']} {a['y1']}L{a['x2']} {a['y2']}"
    if t in ("polyline", "polygon"):
        p = re.findall(r"-?[\d.]+", a["points"]); pts = list(zip(p[::2], p[1::2]))
        d = "M" + "L".join(f"{x} {y}" for x, y in pts)
        return d + ("Z" if t == "polygon" else "")
    if t == "circle":
        cx, cy, r = num(a.get("cx")), num(a.get("cy")), num(a["r"])
        return f"M{cx-r} {cy}a{r} {r} 0 1 0 {2*r} 0a{r} {r} 0 1 0 {-2*r} 0"
    if t == "ellipse":
        cx, cy, rx, ry = num(a.get("cx")), num(a.get("cy")), num(a["rx"]), num(a["ry"])
        return f"M{cx-rx} {cy}a{rx} {ry} 0 1 0 {2*rx} 0a{rx} {ry} 0 1 0 {-2*rx} 0"
    if t == "rect":
        x, y, w, h = num(a.get("x")), num(a.get("y")), num(a["width"]), num(a["height"])
        r = min(num(a.get("rx", a.get("ry", 0))), w / 2, h / 2)
        if not r: return f"M{x} {y}h{w}v{h}h{-w}Z"
        return (f"M{x+r} {y}h{w-2*r}a{r} {r} 0 0 1 {r} {r}v{h-2*r}a{r} {r} 0 0 1 {-r} {r}"
                f"h{-(w-2*r)}a{r} {r} 0 0 1 {-r} {-r}v{-(h-2*r)}a{r} {r} 0 0 1 {r} {-r}Z")
    return None

def convert(src, name, defaults):
    root = ET.parse(src).getroot()
    vb = [float(v) for v in root.attrib.get("viewBox", "0 0 24 24").split()]
    paths = []
    for el in root.iter():
        d = shape_to_d(el)
        if d is None or el is root: continue
        g = {**defaults, **{k: v for k, v in root.attrib.items() if k in ("fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin")}, **el.attrib}
        attrs = [f'android:pathData="{d}"']
        fill = g.get("fill", "#000")
        if fill not in ("none",): attrs.append('android:fillColor="#FFFFFFFF"')
        if g.get("fill-rule") == "evenodd": attrs.append('android:fillType="evenOdd"')
        if g.get("stroke", "none") != "none":
            attrs += ['android:strokeColor="#FFFFFFFF"', f'android:strokeWidth="{g.get("stroke-width", "1")}"']
            cap = g.get("stroke-linecap"); join = g.get("stroke-linejoin")
            if cap: attrs.append(f'android:strokeLineCap="{cap}"')
            if join: attrs.append(f'android:strokeLineJoin="{join}"')
        paths.append("  <path " + " ".join(attrs) + "/>")
    body = "\n".join(paths)
    (OUT / f"ic_{name.replace('-', '_')}.xml").write_text(
        f'<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp"\n'
        f'  android:viewportWidth="{vb[2]}" android:viewportHeight="{vb[3]}">\n{body}\n</vector>\n')

OUT.mkdir(parents=True, exist_ok=True)
for n in LINE:
    src = LUCIDE / f"{n}.svg"
    if not src.exists(): print("missing", n); continue
    convert(src, n, {})
for n, w in WOLF.items():
    convert(BRAND / f"{w}.svg", "w_" + n, {})
convert(BRAND / "wolf-howl.svg", "wolf_howl", {})
convert(BRAND / "direwolf.svg", "direwolf", {})
print("ok")
