#!/usr/bin/env python3
"""bramble's icons. Each keeps the symbol you already know (folder, branch, chip,
Claude's burst, agy's arch...), drawn thin and sharp. The wolf is in the details:
narrow slit eyes, fangs, claw cuts. Our own artwork. gpui tints these, so only
the shape (alpha) matters.

    python3 make_icons.py                 # writes ico/<name>.svg
    python3 make_icons.py preview.svg     # a contact sheet, large and at dock size
"""
import math
import sys

W = 6.5  # stroke width on the 100 x 100 field


def fill(d):
    return f'<path d="{d}" fill="#fff" fill-rule="evenodd"/>'


def line(d, w=W):
    return f'<path d="{d}" fill="none" stroke="#fff" stroke-width="{w}" stroke-linejoin="miter" stroke-linecap="butt"/>'


def poly(points):
    return "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in points) + "Z"


def eyes(cx, cy, s=1.0):
    """A pair of narrow eyes slanting in towards the middle."""
    left = [(-23, -9), (-4, 1), (-7, 6), (-17, 3)]
    return fill("".join(poly([(cx + m * x * s, cy + y * s) for x, y in left]) for m in (1, -1)))


def head(x, y, s):
    """A lean wolf head, eyes cut out."""
    outline = [(14, 2), (36, 31), (50, 25), (64, 31), (86, 2), (82, 40), (95, 59), (76, 60), (68, 74),
               (50, 98), (32, 74), (24, 60), (5, 59), (18, 40)]
    holes = [[(25, 44), (45, 55), (41, 61), (29, 55)], [(75, 44), (55, 55), (59, 61), (71, 55)], [(43, 79), (57, 79), (50, 89)]]
    return "".join(poly([(x + a * s, y + b * s) for a, b in part]) for part in [outline, *holes])


def claude():
    # the burst, each ray a fang, uneven like the original
    d = ""
    for deg, far in [(0, 48), (32, 41), (61, 49), (90, 40), (121, 49), (150, 43), (180, 48), (212, 41), (240, 49), (270, 42), (299, 48), (329, 40)]:
        a = math.radians(deg - 90)
        at = lambda r, off: (50 + r * math.cos(a + off), 50 + r * math.sin(a + off))
        d += poly([at(23, -0.25), at(far, 0.0), at(23, 0.25)])
    return fill(d) + eyes(50, 50, 0.82)


def gear():
    pts = []
    for i in range(8):  # hooked teeth, all raked the same way
        for off, r in ((0, 34), (6, 49), (17, 44), (30, 34)):
            a = math.radians(i * 45 + off)
            pts.append((50 + r * math.cos(a), 50 + r * math.sin(a)))
    return line(poly(pts), 6) + eyes(50, 49, 0.9)


ICONS = {
    "claude": claude(),
    # the arch drawn to a blade point, legs tapering away
    "agy": fill("M2 96C24 82 36 40 50 3C64 40 76 82 98 96C80 91 66 66 50 66C34 66 20 91 2 96Z" + poly([(35, 43), (47, 51), (44, 55), (37, 52)]) + poly([(65, 43), (53, 51), (56, 55), (63, 52)])),
    # a terminal: cut-corner frame, a claw for a prompt
    "shell": line("M16 12H95V76L83 88H5V24Z") + fill("M20 28L48 48L20 70L33 48Z") + line("M52 70H78", 8),
    # a den with eyes in it
    "home": line("M50 7L93 42L86 42V93H14V42L7 42Z") + eyes(50, 62, 1.05),
    # four panes, the upper two watching
    "live": line("M16 6H44V44H6V16ZM56 6H84L94 16V44H56ZM6 56H44V94H16L6 84ZM56 56H94V84L84 94H56Z", 6)
    + fill(poly([(14, 18), (36, 28), (33, 33), (19, 29)]) + poly([(86, 18), (64, 28), (67, 33), (81, 29)])),
    # a folder raked by three claws
    "files": line("M6 24L14 14H38L48 26H94V80L84 90H6Z")
    + fill("M33 76L52 38L45 70ZM48 80L70 38L60 74ZM64 80L83 46L74 76Z"),
    # a branch ending in the wolf
    "git": line("M23 22V78M23 68C25 52 44 56 58 46") + fill(poly([(23, 3), (35, 15), (23, 27), (11, 15)]) + poly([(23, 73), (35, 85), (23, 97), (11, 85)])) + fill(head(46, 3, 0.54)),
    "procs": line("M32 20H80V68L68 80H20V32Z")
    + line("".join(f"M{p} 3V20M{p} 80V97M3 {p}H20M80 {p}H97" for p in (36, 50, 64)), 5)
    + eyes(50, 49, 0.88),
    "services": gear(),
    # the pack: one leads, two flank
    "team": fill(head(0, 6, 0.40)) + fill(head(60, 6, 0.40)) + fill(head(18, 32, 0.66)),
    # a lens around an eye, the handle a fang
    "search": line("M27 8H57L76 27V57L57 76H27L8 57V27Z") + fill("M17 42Q42 16 67 42Q42 66 17 42ZM42 29Q49 42 42 55Q35 42 42 29Z") + fill("M63 73L73 63L97 97Z"),
    # the side drawer
    "sessions": line("M16 10H94V78L82 90H6V22Z") + fill("M10 20L18 13H34V87H10Z") + fill("M46 28H82L76 36H46ZM46 46H82L76 54H46ZM46 64H70L64 72H46Z"),
    # braces drawn as claws, eyes between them
    "client": line("M34 6C20 6 22 22 22 34C22 44 16 48 6 50C16 52 22 56 22 66C22 78 20 94 34 94M66 6C80 6 78 22 78 34C78 44 84 48 94 50C84 52 78 56 78 66C78 78 80 94 66 94", 7)
    + eyes(50, 50, 0.62),
    # the globe as an eye on the world
    "web": line("M50 5a45 45 0 1 0 0.1 0Z") + line("M5 50C24 20 76 20 95 50C76 80 24 80 5 50Z", 5) + fill("M50 26Q64 50 50 74Q36 50 50 26Z"),
}


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{body}</svg>\n'


def sheet():
    tint = {"claude": "#d97757", "agy": "#5a9cf8"}
    out = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 900 900" width="900" height="900"><rect width="900" height="900" fill="#0b0d11"/>']
    for i, (name, body) in enumerate(ICONS.items()):
        x, y = 40 + (i % 4) * 215, 25 + (i // 4) * 190
        body = body.replace('"#fff"', f'"{tint.get(name, "#dbe2ea")}"')
        out.append(f'<svg x="{x}" y="{y}" width="110" height="110" viewBox="0 0 100 100">{body}</svg>')
        out.append(f'<svg x="{x + 135}" y="{y + 44}" width="22" height="22" viewBox="0 0 100 100">{body}</svg>')
        out.append(f'<text x="{x + 55}" y="{y + 140}" fill="#93a1b1" font-size="18" font-family="monospace" text-anchor="middle">{name}</text>')
    return "".join(out) + "</svg>"


if __name__ == "__main__":
    if len(sys.argv) > 1:
        open(sys.argv[1], "w").write(sheet())
    else:
        for name, body in ICONS.items():
            open(f"ico/{name}.svg", "w").write(svg(body))
        print("wrote", len(ICONS), "icons")
