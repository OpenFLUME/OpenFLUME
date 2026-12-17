# /// script
# requires-python = ">=3.10"
# dependencies = ["pillow", "fonttools"]
# ///
"""Render the social-preview image (Open Graph / Twitter card), 1200 x 630.

The inset is the demo poster `docs/public/demo-poster.png`, a real render of
the editor from `tools/render-demo.py`, so run that first. Writes the same
bytes to `docs/public/og-image.png` (site) and `crates/app/assets/og-image.png`
(web app).

    uv run tools/render-og-image.py
"""

from __future__ import annotations

import re
from pathlib import Path

from fontTools.ttLib import TTFont
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
FONTS = ROOT / "crates" / "app" / "assets" / "fonts"
LOGO = ROOT / "docs" / "public" / "logo.svg"
POSTER = ROOT / "docs" / "public" / "demo-poster.png"
TARGETS = [ROOT / "docs" / "public" / "og-image.png", ROOT / "crates" / "app" / "assets" / "og-image.png"]

W, H = 1200, 630
BG = (22, 22, 22)  # GRAY_100, the app's base surface
TEXT = (244, 244, 244)
HELPER = (168, 168, 168)
TITLE = "Thermo-fluid network solver for propulsion and thermal systems"
LINES = [
    "Steady and transient, real fluids, two-phase flow, conjugate heat transfer.",
    "Desktop, web, command line and Python. Open source, MIT license.",
]
# Part of the poster shown in the inset (canvas header and canvas), in poster pixels.
CROP = (254, 64, 1440, 470)


def check_glyphs(font: Path, text: str) -> None:
    cmap = TTFont(font).getBestCmap()
    missing = sorted({c for c in text if ord(c) not in cmap and not c.isspace()})
    assert not missing, f"{font.name} lacks {missing}"


def path_polygons(d: str, scale: float, ox: float, oy: float) -> list[list[tuple[float, float]]]:
    """Flatten an SVG path (M, l, h, v, c, s, Z) into closed polygons."""
    tokens = re.findall(r"[MmLlHhVvCcSsZz]|-?(?:\d+\.?\d*|\.\d+)", d)
    polys, cur, i = [], [], 0
    x = y = 0.0
    last_ctrl = None
    cmd = None

    def num() -> float:
        nonlocal i
        v = float(tokens[i])
        i += 1
        return v

    def bez(p0, p1, p2, p3):
        for k in range(1, 13):
            t = k / 12
            a = (1 - t) ** 3
            b = 3 * (1 - t) ** 2 * t
            c = 3 * (1 - t) * t**2
            e = t**3
            cur.append((a * p0[0] + b * p1[0] + c * p2[0] + e * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + e * p3[1]))

    while i < len(tokens):
        if re.fullmatch(r"[A-Za-z]", tokens[i]):
            cmd = tokens[i]
            i += 1
        if cmd in "Zz":
            if cur:
                polys.append(cur)
            cur, last_ctrl = [], None
            continue
        if cmd == "M":
            x, y = num(), num()
            cur = [(x, y)]
            cmd = "L"
            last_ctrl = None
        elif cmd == "L":
            x, y = num(), num()
            cur.append((x, y))
            last_ctrl = None
        elif cmd == "l":
            x, y = x + num(), y + num()
            cur.append((x, y))
            last_ctrl = None
        elif cmd == "h":
            x += num()
            cur.append((x, y))
            last_ctrl = None
        elif cmd == "v":
            y += num()
            cur.append((x, y))
            last_ctrl = None
        elif cmd == "c":
            p1 = (x + num(), y + num())
            p2 = (x + num(), y + num())
            p3 = (x + num(), y + num())
            bez((x, y), p1, p2, p3)
            last_ctrl, (x, y) = p2, p3
        elif cmd == "s":
            p1 = (2 * x - last_ctrl[0], 2 * y - last_ctrl[1]) if last_ctrl else (x, y)
            p2 = (x + num(), y + num())
            p3 = (x + num(), y + num())
            bez((x, y), p1, p2, p3)
            last_ctrl, (x, y) = p2, p3
        else:
            raise ValueError(f"unsupported path command {cmd}")
    return [[(ox + (px * scale), oy + (py * scale)) for px, py in poly] for poly in polys]


def logo_mask(width: int, ss: int = 4) -> Image.Image:
    svg = LOGO.read_text()
    vx, vy, vw, vh = map(float, re.search(r'viewBox="([^"]+)"', svg).group(1).split())
    scale = width * ss / vw
    big = Image.new("L", (width * ss, round(vh * scale)), 0)
    for d in re.findall(r'<path d="([^"]+)"', svg):
        glyph = Image.new("L", big.size, 0)
        for poly in path_polygons(d, scale, -vx * scale, -vy * scale):
            sub = Image.new("L", big.size, 0)
            ImageDraw.Draw(sub).polygon(poly, fill=255)
            glyph = ImageChops.logical_xor(glyph.convert("1"), sub.convert("1")).convert("L")
        big = ImageChops.lighter(big, glyph)
    return big.resize((width, round(big.height / ss)), Image.LANCZOS)


def main() -> None:
    semibold, regular = FONTS / "inter-semibold.ttf", FONTS / "inter-regular.ttf"
    check_glyphs(semibold, TITLE)
    check_glyphs(regular, "".join(LINES))

    img = Image.new("RGB", (W, H), BG)
    d = ImageDraw.Draw(img)

    mask = logo_mask(300)
    img.paste((25, 124, 180), (64, 56), mask)
    title = ImageFont.truetype(str(semibold), 30)
    body = ImageFont.truetype(str(regular), 21)
    d.text((64, 56 + mask.height + 26), TITLE, font=title, fill=TEXT)
    y = 56 + mask.height + 26 + 44
    for line in LINES:
        d.text((64, y), line, font=body, fill=HELPER)
        y += 30

    # The inset: the editor mid-chilldown, bleeding off the bottom edge.
    top = y + 26
    inset_w = W - 2 * 64
    shot = Image.open(POSTER).convert("RGB").crop(CROP)
    shot = shot.resize((inset_w, round(shot.height * inset_w / shot.width)), Image.LANCZOS)
    shot = shot.crop((0, 0, inset_w, H - top))
    round_mask = Image.new("L", (shot.width * 4, (shot.height + 40) * 4), 0)
    ImageDraw.Draw(round_mask).rounded_rectangle((0, 0, round_mask.width - 1, round_mask.height - 1), 40, fill=255)
    round_mask = round_mask.resize((shot.width, shot.height + 40), Image.LANCZOS).crop((0, 0, shot.width, shot.height))
    glow = Image.new("L", (W, H), 0)
    glow.paste(round_mask, (64, top))
    glow = glow.filter(ImageFilter.GaussianBlur(18))
    img.paste((0, 0, 0), (0, 0), glow.point(lambda v: v * 0.7))
    border = Image.new("RGB", (shot.width + 2, shot.height + 1), (57, 57, 57))
    bmask = round_mask.resize((shot.width + 2, shot.height + 1))
    img.paste(border, (63, top - 1), bmask)
    img.paste(shot, (64, top), round_mask)

    for t in TARGETS:
        img.save(t, optimize=True)
        print(f"{t.relative_to(ROOT)}  {t.stat().st_size / 1e3:.0f} kB")


if __name__ == "__main__":
    main()
