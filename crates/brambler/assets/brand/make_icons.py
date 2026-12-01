#!/usr/bin/env python3
"""bramble's icons. Each keeps the symbol you already know (folder, branch, chip,
Claude's burst, agy's arch...) and works the wolf into it: ears, eyes or the head.
Our own artwork. gpui tints these, so only the shape (alpha) matters.

    python3 make_icons.py                 # writes ico/<name>.svg
    python3 make_icons.py preview.svg     # a contact sheet, large and at dock size
"""
import math
import sys

# front-facing wolf head on a 100 x 100 field; eyes and nose are holes
HEAD = (
    "M16 3L34 28L50 35L66 28L84 3L86 48L95 63L81 63L88 76L72 71L59 90L50 97L41 90L28 71L12 76L19 63L5 63L14 48Z"
    "M24 44L44 52L31 61ZM76 44L56 52L69 61ZM40 75L60 75L50 87Z"
)


def head(x, y, s):
    """The head path scaled by s and moved to (x, y), as path data."""
    out, num, nums = [], "", []

    def flush():
        nonlocal num
        if num:
            nums.append(float(num))
            num = ""
        if len(nums) == 2:
            out.append(f"{x + nums[0] * s:.1f} {y + nums[1] * s:.1f}")
            nums.clear()

    for c in HEAD:
        if c.isdigit():
            num += c
        else:
            flush()
            if c in "MLZ":
                out.append(c)
    flush()
    return " ".join(out)


def fill(d):
    return f'<path d="{d}" fill="#fff" fill-rule="evenodd"/>'


def line(d, w):
    return f'<path d="{d}" fill="none" stroke="#fff" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"/>'


def claude():
    # the burst: uneven rays around the wolf
    rays = [(2, 49), (31, 44), (58, 49), (92, 42), (122, 49), (151, 45), (181, 49), (209, 43), (238, 49), (268, 44), (300, 49), (331, 45)]
    d = ""
    for deg, far in rays:
        c, s = math.cos(math.radians(deg)), math.sin(math.radians(deg))
        d += f"M{50 + 31 * c:.1f} {50 + 31 * s:.1f}L{50 + (far - 3) * c:.1f} {50 + (far - 3) * s:.1f}"
    return line(d, 8) + fill(head(24, 24, 0.52))


def agy():
    # the arch, with ears at its peak
    return fill(
        "M4 94C22 88 28 30 50 30C72 30 78 88 96 94C82 99 70 66 50 66C30 66 18 99 4 94Z"
        "M31 40L45 47L36 50ZM69 40L55 47L64 50Z"
    ) + fill("M32 44L30 4L49 31Z") + fill("M68 44L70 4L51 31Z")


def gear():
    pts = []
    for i in range(8):
        for off, r in ((-15, 37), (-9, 49), (9, 49), (15, 37)):
            a = math.radians(i * 45 + off + 22.5)
            pts.append(f"{50 + r * math.cos(a):.1f} {50 + r * math.sin(a):.1f}")
    return fill("M" + "L".join(pts) + "Z" + head(23, 23, 0.54))


def cpu():
    pins = "".join(f"M{p} 6V18M{p} 82V94M6 {p}H18M82 {p}H94" for p in (34, 50, 66))
    return line(pins, 7) + fill("M18 18H82V82H18Z" + head(23, 23, 0.54))


def team():
    gap = f'<mask id="m"><rect width="100" height="100" fill="#fff"/><path d="{head(17, 32, 0.66).split(" M ")[0]}" fill="#000" stroke="#000" stroke-width="11" stroke-linejoin="round"/></mask>'
    back = fill(head(-2, 4, 0.52)) + fill(head(50, 4, 0.52))
    return f'{gap}<g mask="url(#m)">{back}</g>' + fill(head(17, 32, 0.66))


ICONS = {
    "claude": claude(),
    "agy": agy(),
    # a terminal window with ears: >_
    "shell": line("M10 28H90V90H10Z", 8) + fill("M8 28L15 3L38 28ZM92 28L85 3L62 28Z") + line("M26 45L40 58L26 71M52 73H74", 9),
    # a house whose roof ends in ears
    "home": fill("M10 46L16 5L38 29Q50 24 62 29L84 5L90 46V95H62V68H38V95H10ZM23 41L43 49L31 57ZM77 41L57 49L69 57Z"),
    # four panes that make a face
    "live": fill("M5 28L11 3L33 28ZM95 28L89 3L67 28Z")
    + fill("M5 28H47V60H5ZM15 38L38 45L25 52Z")
    + fill("M53 28H95V60H53ZM85 38L62 45L75 52Z")
    + fill("M5 66H47V96H5ZM53 66H95V96H53Z"),
    # a folder with the head cut into it
    "files": fill("M5 14H39L49 27H95V94H5Z" + head(22, 31, 0.56)),
    # a branch whose tip is the wolf
    "git": line("M23 26V74M23 66C23 52 40 55 62 50", 9) + fill("M23 4a13 13 0 1 0 0.1 0ZM23 70a13 13 0 1 0 0.1 0Z") + fill(head(45, 5, 0.54)),
    "procs": cpu(),
    "services": gear(),
    "team": team(),
    # the globe, ears up
    "web": line("M50 22a35 35 0 1 0 0.1 0ZM16 57H84M50 22C28 40 28 76 50 92C72 76 72 40 50 22", 7)
    + fill("M15 40L14 3L40 24ZM85 40L86 3L60 24Z"),
    # a lens holding a wolf's eye
    "search": line("M43 17a29 29 0 1 0 0.1 0ZM65 67L90 92", 10)
    + fill("M20 46Q43 24 66 46Q43 68 20 46ZM43 35Q50 46 43 57Q36 46 43 35Z")
    + fill("M12 28L12 2L33 15ZM74 28L74 2L53 15Z"),
    # the side drawer, ears up
    "sessions": line("M10 28H90V92H10Z", 8)
    + fill("M8 28L15 3L38 28ZM92 28L85 3L62 28Z")
    + fill("M10 28H40V92H10Z")
    + line("M53 46H76M53 60H76M53 74H68", 7),
}


def svg(body):
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">{body}</svg>\n'


def sheet():
    tint = {"claude": "#d97757", "agy": "#5a9cf8"}
    out = ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 900 900" width="900" height="900"><rect width="900" height="900" fill="#0b0d11"/>']
    for i, (name, body) in enumerate(ICONS.items()):
        x, y = 40 + (i % 4) * 215, 25 + (i // 4) * 190
        body = body.replace('"#fff"', f'"{tint.get(name, "#dbe2ea")}"')
        # the mask itself must stay white
        body = body.replace(f'<rect width="100" height="100" fill="{tint.get(name, "#dbe2ea")}"/>', '<rect width="100" height="100" fill="#fff"/>')
        out.append(f'<svg x="{x}" y="{y}" width="110" height="110" viewBox="0 0 100 100">{body}</svg>')
        out.append(f'<svg x="{x + 135}" y="{y + 44}" width="22" height="22" viewBox="0 0 100 100">{body.replace("id=" + chr(34) + "m", "id=" + chr(34) + "n").replace("url(#m)", "url(#n)")}</svg>')
        out.append(f'<text x="{x + 55}" y="{y + 140}" fill="#93a1b1" font-size="18" font-family="monospace" text-anchor="middle">{name}</text>')
    return "".join(out) + "</svg>"


if __name__ == "__main__":
    if len(sys.argv) > 1:
        open(sys.argv[1], "w").write(sheet())
    else:
        for name, body in ICONS.items():
            open(f"ico/{name}.svg", "w").write(svg(body))
        print("wrote", len(ICONS), "icons")
