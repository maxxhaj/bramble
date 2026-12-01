#!/usr/bin/env python3
"""Draw the front-facing wolf emblem (our own art) as faceted SVG, once per
screen colour. Run from this directory:  python3 make_face.py [preview.svg]

The left half is drawn; the right half is its mirror. Each facet has its own
strength, which is what gives the face depth under a single gradient.
"""
import sys

# (strength 0..1, points) for the left half; x = 500 is the centre line
FACETS = [
    # ear: rim, hollow, back
    (0.62, "150,40 372,262 318,292 206,150"),
    (0.20, "206,150 318,292 262,352 214,262"),
    (0.84, "150,40 206,150 214,262 262,352 222,392 150,230"),
    # forehead and the dark blaze between the eyes
    (0.50, "372,262 500,214 500,300 424,352"),
    (0.30, "372,262 424,352 330,372 318,292"),
    (0.74, "500,300 500,452 462,432 424,352"),
    # brow above the eye
    (0.88, "318,292 330,372 424,352 462,432 440,470 300,408 262,352"),
    # temple and outer ruff
    (0.44, "222,392 262,352 300,408 246,486"),
    (0.66, "150,230 222,392 246,486 118,520 168,420"),
    (0.34, "118,520 246,486 262,566 92,668 150,574"),
    (0.54, "92,668 262,566 292,646 162,792 188,694"),
    (0.28, "162,792 292,646 330,730 292,880 262,780"),
    # cheek: the pale mask
    (0.96, "246,486 300,408 440,470 424,548 330,590 262,566"),
    (0.80, "262,566 330,590 424,548 404,660 330,730 292,646"),
    # bridge of the nose
    (0.40, "462,432 500,452 500,668 452,650 424,548 440,470"),
    (0.60, "424,548 452,650 404,660"),
    # muzzle
    (0.90, "404,660 452,650 444,684 468,738 500,752 500,788 418,780 330,730"),
    # jaw and chin
    (0.50, "330,730 418,780 436,848 292,880"),
    (0.70, "418,780 500,788 500,822 462,824 436,848"),
    (0.38, "436,848 462,824 500,822 500,946 470,904"),
]
NOSE = "452,650 500,640 500,752 468,738 444,684"
EYE = "322,420 424,462 408,494 356,482"
PUPIL = "384,448 398,458 392,486 380,470"

STRENGTH = {"home": 0.34, "live": 0.17, "boot": 0.55}
SCREENS = {
    "home": ("#9fdcf5", "#6f8ff0"),
    "live": ("#8fe0d4", "#5fa8e8"),
    "git": ("#a8e6bf", "#5fb8d8"),
    "files": ("#a8e6bf", "#5fa8e8"),
    "procs": ("#f2cd8a", "#ee7f6a"),
    "units": ("#f29c92", "#e3b062"),
    "boot": ("#f2f6fa", "#6fc3e8"),
}


def half(points_fill):
    return "".join(f'<polygon points="{p}" fill="url(#g)" fill-opacity="{s}"/>' for s, p in points_fill)


def face(top, bottom, base, eye):
    side = half(FACETS)
    side += f'<polygon points="{NOSE}" fill="#05070a" fill-opacity="0.55"/>'
    side += f'<polygon points="{EYE}" fill="{eye}" fill-opacity="{min(1.0, base * 1.6):.2f}"/>'
    side += f'<polygon points="{PUPIL}" fill="#05070a" fill-opacity="0.75"/>'
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000" width="1600" height="1600">'
        '<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="880" y1="40" x2="240" y2="960">'
        f'<stop offset="0" stop-color="{top}" stop-opacity="{base:.3f}"/>'
        f'<stop offset="0.62" stop-color="{bottom}" stop-opacity="{base * 0.55:.3f}"/>'
        f'<stop offset="1" stop-color="{bottom}" stop-opacity="0"/>'
        "</linearGradient></defs>"
        f'<g stroke="#0b0d11" stroke-width="3" stroke-linejoin="round">{side}'
        f'<g transform="matrix(-1 0 0 1 1000 0)">{side}</g></g></svg>\n'
    )


if __name__ == "__main__":
    if len(sys.argv) > 1:  # a strong version on a dark field, to judge the drawing
        svg = face("#9fdcf5", "#6f8ff0", 0.95, "#e3b062")
        svg = svg.replace("<defs>", '<rect width="1000" height="1000" fill="#0b0d11"/><defs>')
        open(sys.argv[1], "w").write(svg)
    else:
        for name, (top, bottom) in SCREENS.items():
            open(f"art-{name}.svg", "w").write(face(top, bottom, STRENGTH.get(name, 0.24), "#e3b062"))
        print("wrote", len(SCREENS), "artworks")
