#!/usr/bin/env python3
"""bramble's wolf mark: a front-facing head in a few flat facets (in the spirit
of geometric logos like GitLab's), once per screen colour. Our own artwork.

    python3 make_face.py                 # writes art-<screen>.svg
    python3 make_face.py preview.svg     # a solid version, to judge the drawing

The left half is drawn; the right half is its mirror (x = 50 is the centre).
Each facet picks one of three tones, which is all the depth it needs.
"""
import sys

# (tone, points) on a 100 x 100 field: tall ears, spiked ruff, long muzzle
FACETS = [
    (1, "16,3 34,28 22,40 14,48"),               # ear
    (0, "19,13 30,29 22,37"),                    # inner ear
    (1, "22,40 34,28 36,45"),                    # brow
    (2, "34,28 50,35 50,47 36,45"),              # forehead
    (2, "14,48 22,40 36,45 39,62 28,71 16,63"),  # cheek
    (1, "14,48 16,63 5,63"),                     # ruff, upper
    (0, "16,63 28,71 12,76"),                    # ruff, lower
    (0, "36,45 50,47 50,84 44,81 39,62"),        # muzzle
    (1, "28,71 39,62 44,81 50,97 40,90"),        # jaw
    (2, "44,81 50,84 50,97"),                    # chin
]
EYE = "26,46 39,51 31,53"
NOSE = "43,77 50,75 50,84 45,82"

# three tones per screen, dark to light
SCREENS = {  # all neutral: the art is only a watermark
    "home": ("#1a1e3a", "#2a3060", "#4a528c"),
    "live": ("#171b36", "#262c58", "#434b84"),
    "git": ("#1a1e3a", "#2a3060", "#4a528c"),
    "files": ("#1a1e3a", "#2a3060", "#4a528c"),
    "procs": ("#1a1e3a", "#2a3060", "#4a528c"),
    "units": ("#1a1e3a", "#2a3060", "#4a528c"),
    "web": ("#1a1e3a", "#2a3060", "#4a528c"),
    "boot": ("#2a3060", "#4a528c", "#a9b0e0"),
}
STRENGTH = {"live": 0.07, "boot": 0.40}  # terminals sit on Live; boot is the hero
DEFAULT_STRENGTH = 0.13


def face(tones, strength, background=""):
    half = "".join(f'<polygon points="{p}" fill="{tones[t]}"/>' for t, p in FACETS)
    half += "".join(f'<polygon points="{p}" fill="#0b0d1a"/>' for p in (EYE, NOSE))
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" width="800" height="800">'
        f'{background}<g opacity="{strength}">{half}<g transform="matrix(-1 0 0 1 100 0)">{half}</g></g></svg>\n'
    )


if __name__ == "__main__":
    if len(sys.argv) > 1:
        open(sys.argv[1], "w").write(face(SCREENS["procs"], 1.0, '<rect width="100" height="100" fill="#0b0d1a"/>'))
    else:
        for name, tones in SCREENS.items():
            open(f"art-{name}.svg", "w").write(face(tones, STRENGTH.get(name, DEFAULT_STRENGTH)))
        print("wrote", len(SCREENS), "artworks")
