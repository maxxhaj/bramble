#!/usr/bin/env python3
"""bramble's geometric wolf: a handful of triangles on a 100 grid, mirrored about x=50, each facet
pulled in a little so thin gaps separate them. Our own artwork. gpui tints these, so only alpha matters.

    python3 geo.py            # writes ico/wolf-howl.svg (the front mark) and ico/direwolf.svg (small, profile-free pack mark)
"""
import math

# left half, front view: ear, ear-inner, brow, forehead (with an eye cut out), cheek, muzzle, jaw, chin
# Points of the left half (x < 50), a wolf seen head on: tall ears, a skull that narrows into a long muzzle.
P = dict(
    tip=(23, 3), earin=(40, 27), top=(50, 28), temple=(13, 40), brow=(34, 38),
    eo=(20, 49), ei=(43, 55), eb=(33, 59), cheek=(6, 68), jaw=(22, 86),
    mz=(41, 73), mj=(44, 91), nose=(50, 100), bridge=(50, 66), stop=(50, 52),
)
FACETS = [
    ("tip", "earin", "temple"),
    ("earin", "top", "brow"),
    ("top", "stop", "brow"),
    ("earin", "brow", "temple"),
    ("temple", "brow", "eo"),
    ("brow", "stop", "ei"),
    ("brow", "ei", "eo"),
    ("temple", "eo", "cheek"),
    ("eo", "eb", "cheek"),
    ("eb", "ei", "mz"),
    ("cheek", "eb", "jaw"),
    ("eb", "mz", "jaw"),
    ("ei", "stop", "bridge"),
    ("ei", "bridge", "mz"),
    ("jaw", "mz", "mj"),
    ("mz", "bridge", "mj"),
    ("mj", "bridge", "nose"),
]
# the eye is the slit left open between eo, ei and es; the nose is the dark tip
HALF = [[P[k] for k in f] for f in FACETS]
EYE = None


def inset(pts, g):
    cx = sum(x for x, _ in pts) / len(pts)
    cy = sum(y for _, y in pts) / len(pts)
    out = []
    for x, y in pts:
        d = math.hypot(x - cx, y - cy) or 1
        k = max(0.0, (d - g * 1.6) / d)  # pull each corner toward the centre
        out.append((cx + (x - cx) * k, cy + (y - cy) * k))
    return out


def poly(pts):
    return "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in pts) + "Z"


def mirror(pts):
    return [(100 - x, y) for x, y in pts]


def head(ox=0.0, oy=0.0, s=1.0, g=1.1, eyes=True):
    t = lambda pts: [(ox + x * s, oy + y * s) for x, y in pts]
    d = ""
    for i, f in enumerate(HALF):
        for m in (f, mirror(f)):
            p = inset(m, g)
            d += poly(t(p))
    return d


def svg(d):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="{d}" fill="#fff" fill-rule="evenodd"/></svg>\n'


if __name__ == "__main__":
    open("ico/wolf-howl.svg", "w").write(svg(head()))
    # a pack of three for the small mark: one large, two flanking, no eyes
    open("ico/direwolf.svg", "w").write(svg(head(0, 4, 0.42, 1.6, False) + head(58, 4, 0.42, 1.6, False) + head(19, 34, 0.62, 1.6, False)))
    print("ok")
