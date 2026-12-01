#!/usr/bin/env python3
"""Android adaptive launcher icon from the same wolf face as the Mac icon
(crates/brambler/assets/icon/make_icon.sh): grey facets on near-black, red eyes."""
import sys, pathlib
root = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "crates/brambler/assets/brand"))
import make_face as f
res = root / "android/app/src/main/res"
TONES = ["#737373", "#A8A8A8", "#E6DED6"]
k, o = 0.6, 24.0  # 100-unit face → 60dp, centred in the 108dp adaptive canvas
def path(pts, mirror, color):
    q = [tuple(map(float, p.split(","))) for p in pts.split()]
    d = "M" + " L".join(f"{o + ((100 - x) if mirror else x) * k:.2f},{o + y * k:.2f}" for x, y in q) + " Z"
    return f'    <path android:fillColor="{color}" android:pathData="{d}"/>\n'
body = "".join(path(p, m, TONES[t]) for m in (False, True) for t, p in f.FACETS)
body += "".join(path(f.EYE, m, "#D93833") for m in (False, True))
head = '<?xml version="1.0" encoding="utf-8"?>\n<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">\n'
(res / "drawable/ic_launcher_fg.xml").write_text(head + body + "</vector>\n")
(res / "drawable/ic_launcher_bg.xml").write_text(head.replace("<vector", '<vector xmlns:aapt="http://schemas.android.com/aapt"') +
  '    <path android:pathData="M0,0h108v108h-108z">\n      <aapt:attr name="android:fillColor">\n        <gradient android:type="linear" android:startX="54" android:startY="0" android:endX="54" android:endY="108" android:startColor="#1A1212" android:endColor="#050505"/>\n      </aapt:attr>\n    </path>\n</vector>\n')
(res / "mipmap-anydpi-v26/ic_launcher.xml").write_text('<?xml version="1.0" encoding="utf-8"?>\n<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n    <background android:drawable="@drawable/ic_launcher_bg"/>\n    <foreground android:drawable="@drawable/ic_launcher_fg"/>\n    <monochrome android:drawable="@drawable/ic_launcher_fg"/>\n</adaptive-icon>\n')
# a flat copy for the in-app pair screen and API < 26 (min is 29, so this is just the in-app mark)
print("launcher icon written")
