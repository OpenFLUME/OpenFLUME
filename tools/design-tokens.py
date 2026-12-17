# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
"""Derive the OpenFLUME design-system colour data and its evidence.

    uv run tools/design-tokens.py            # print tables, write the doc images
    uv run tools/design-tokens.py --rust     # also print the Rust tables

What it does (see docs/dev/design-system.md):

* the accent scale: ten OKLCH steps at the logo's hue (#197cb4), each at the
  OKLab lightness of the Carbon gray step with the same number, chroma at the
  logo's chroma or the sRGB gamut edge, whichever is lower.  The logo itself
  lands on step 60 (its lightness matches Carbon gray 60), which is the step
  Carbon uses for `button-primary`, so it is kept exactly;
* WCAG 2.x contrast of every accent step on the four surface levels (Apple's
  dark-mode backgrounds, `tokens::color::SURFACES`);
* the colour maps, resampled to 33 stops from their published data:
  viridis and magma (matplotlib `_cm_listed.py`, CC0, van der Walt & Smith),
  Moreland's smooth cool-warm (computed in Msh space from the paper's
  endpoints, public algorithm), Carbon's dark categorical palette;
* CVD simulation (Machado, Oliveira & Fernandes 2009, severity 1.0) of every
  map and of the categorical order: minimum OKLab distance between adjacent
  stops / series, and the OKLab lightness profile of the sequential maps;
* PNG strips of every map (plain zlib, no dependencies) into
  docs/dev/design-system/.

The Rust tests (`crates/app/tests/design_tokens.rs`) re-check the same
properties on the constants that ship, so this script is evidence, not a
build step.
"""

from __future__ import annotations

import math
import struct
import sys
import urllib.request
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "dev" / "design-system"
MPL_COMMIT = "27d308e39656ea8e78a30105af711530246b8a04"
MPL_URL = f"https://raw.githubusercontent.com/matplotlib/matplotlib/{MPL_COMMIT}/lib/matplotlib/_cm_listed.py"

LOGO = "#197cb4"
# Carbon @carbon/colors 11.63.0 gray 10..100.
GRAY = {
    10: "#f4f4f4", 20: "#e0e0e0", 30: "#c6c6c6", 40: "#a8a8a8", 50: "#8d8d8d",
    60: "#6f6f6f", 70: "#525252", 80: "#393939", 90: "#262626", 100: "#161616",
}
# The surface levels the accent must work on: iOS dark systemBackground,
# secondarySystemBackground, tertiarySystemBackground and its elevated form.
SURFACES = {
    "background": "#000000", "layer-01": "#1c1c1e", "layer-02": "#2c2c2e", "layer-03": "#3a3a3c",
}
# Carbon charts 1.27.28 `$dark-theme-colors` '14' palette, in order.
CATEGORICAL = [
    ("purple-60", "#8a3ffc"), ("cyan-40", "#33b1ff"), ("teal-60", "#007d79"),
    ("magenta-40", "#ff7eb6"), ("red-50", "#fa4d56"), ("red-10", "#fff1f1"),
    ("green-30", "#6fdc8c"), ("blue-50", "#4589ff"), ("magenta-60", "#d02670"),
    ("yellow-40", "#d2a106"), ("teal-40", "#08bdba"), ("cyan-20", "#bae6ff"),
    ("orange-60", "#ba4e00"), ("purple-30", "#d4bbff"),
]


# ── colour science ──────────────────────────────────────────────────────────

def hex_rgb(h: str) -> tuple[float, float, float]:
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4))  # type: ignore[return-value]


def rgb_hex(c) -> str:
    return "#" + "".join(f"{round(max(0, min(1, v)) * 255):02x}" for v in c)


def to_lin(v: float) -> float:
    return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4


def from_lin(v: float) -> float:
    return 12.92 * v if v <= 0.0031308 else 1.055 * v ** (1 / 2.4) - 0.055


def luminance(c) -> float:
    r, g, b = (to_lin(v) for v in c)
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a, b) -> float:
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


def oklab(c):
    r, g, b = (to_lin(v) for v in c)
    l_ = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b
    m_ = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b
    s_ = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b
    l_, m_, s_ = (math.copysign(abs(x) ** (1 / 3), x) for x in (l_, m_, s_))
    return (
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    )


def oklab_to_lin(L, a, b):
    l_ = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m_ = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s_ = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3
    return (
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_,
    )


def oklch_to_rgb(L, C, h):
    lin = oklab_to_lin(L, C * math.cos(h), C * math.sin(h))
    return lin


def in_gamut(lin) -> bool:
    return all(-1e-6 <= v <= 1 + 1e-6 for v in lin)


def accent_scale():
    L0, a0, b0 = oklab(hex_rgb(LOGO))
    C0 = math.hypot(a0, b0)
    h = math.atan2(b0, a0)
    steps = {}
    for step, gray in GRAY.items():
        if step == 60:
            steps[step] = LOGO
            continue
        L = oklab(hex_rgb(gray))[0]
        lo, hi = 0.0, C0
        if in_gamut(oklch_to_rgb(L, C0, h)):
            lo = C0
        else:
            for _ in range(40):
                mid = (lo + hi) / 2
                (lo, hi) = (mid, hi) if in_gamut(oklch_to_rgb(L, mid, h)) else (lo, mid)
        lin = oklch_to_rgb(L, lo, h)
        steps[step] = rgb_hex(tuple(from_lin(max(0, min(1, v))) for v in lin))
    return (L0, C0, math.degrees(h) % 360), steps


# Machado, Oliveira & Fernandes (2009), severity 1.0, applied to linear RGB.
MACHADO = {
    "protanopia": ((0.152286, 1.052583, -0.204868), (0.114503, 0.786281, 0.099216), (-0.003882, -0.048116, 1.051998)),
    "deuteranopia": ((0.367322, 0.860646, -0.227968), (0.280085, 0.672501, 0.047413), (-0.011820, 0.042940, 0.968881)),
    "tritanopia": ((1.255528, -0.076749, -0.178779), (-0.078411, 0.930809, 0.147602), (0.004733, 0.691367, 0.303900)),
}


def simulate(c, kind):
    if kind == "normal":
        return c
    lin = [to_lin(v) for v in c]
    m = MACHADO[kind]
    out = [sum(m[i][j] * lin[j] for j in range(3)) for i in range(3)]
    return tuple(from_lin(max(0.0, min(1.0, v))) for v in out)


def dist(a, b) -> float:
    pa, pb = oklab(a), oklab(b)
    return math.dist(pa, pb)


# ── maps ────────────────────────────────────────────────────────────────────

def mpl_maps():
    src = urllib.request.urlopen(MPL_URL, timeout=60).read().decode()
    ns: dict = {}
    # Only the `_xxx_data = [...]` literals are needed.
    for name in ("_viridis_data", "_magma_data", "_cividis_data"):
        start = src.index(name + " = ")
        end = src.index("]]", start) + 2
        ns[name] = eval(src[start + len(name) + 3:end])  # noqa: S307 (pinned literal data)
    return ns


def sample(data, t0, t1, n=33):
    out = []
    for i in range(n):
        t = t0 + (t1 - t0) * i / (n - 1)
        x = t * (len(data) - 1)
        k = min(int(x), len(data) - 2)
        f = x - k
        out.append(tuple(data[k][j] * (1 - f) + data[k + 1][j] * f for j in range(3)))
    return out


# Moreland 2009, "Diverging Color Maps for Scientific Visualization": Msh.
def _lab(c):
    r, g, b = (to_lin(v) for v in c)
    X = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047
    Y = 0.2126 * r + 0.7152 * g + 0.0722 * b
    Z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883
    f = lambda t: t ** (1 / 3) if t > 0.008856 else 7.787 * t + 16 / 116
    return 116 * f(Y) - 16, 500 * (f(X) - f(Y)), 200 * (f(Y) - f(Z))


def _rgb_from_lab(L, a, b):
    fy = (L + 16) / 116
    fx, fz = fy + a / 500, fy - b / 200
    finv = lambda t: t ** 3 if t ** 3 > 0.008856 else (t - 16 / 116) / 7.787
    X, Y, Z = finv(fx) * 0.95047, finv(fy), finv(fz) * 1.08883
    r = 3.2406 * X - 1.5372 * Y - 0.4986 * Z
    g = -0.9689 * X + 1.8758 * Y + 0.0415 * Z
    bb = 0.0557 * X - 0.2040 * Y + 1.0570 * Z
    return tuple(from_lin(max(0, min(1, v))) for v in (r, g, bb))


def _msh(c):
    L, a, b = _lab(c)
    M = math.sqrt(L * L + a * a + b * b)
    return M, math.acos(L / M), math.atan2(b, a)


def _from_msh(M, s, h):
    return _rgb_from_lab(M * math.cos(s), M * math.sin(s) * math.cos(h), M * math.sin(s) * math.sin(h))


def _adjust_hue(msat, munsat):
    if msat[0] >= munsat:
        return msat[2]
    spin = msat[1] * math.sqrt(munsat ** 2 - msat[0] ** 2) / (msat[0] * math.sin(msat[1]))
    return msat[2] + spin if msat[2] > -math.pi / 3 else msat[2] - spin


def cool_warm(n=33):
    c1, c2 = (59 / 255, 76 / 255, 192 / 255), (180 / 255, 4 / 255, 38 / 255)
    out = []
    for i in range(n):
        t = i / (n - 1)
        m1, m2 = list(_msh(c1)), list(_msh(c2))
        if m1[1] > 0.05 and m2[1] > 0.05 and abs(m1[2] - m2[2]) > math.pi / 3:
            mmid = max(m1[0], m2[0], 88)
            if t < 0.5:
                m2 = [mmid, 0, 0]
                t = 2 * t
            else:
                m1 = [mmid, 0, 0]
                t = 2 * t - 1
        if m1[1] < 0.05 and m2[1] > 0.05:
            m1[2] = _adjust_hue(m2, m1[0])
        elif m2[1] < 0.05 and m1[1] > 0.05:
            m2[2] = _adjust_hue(m1, m2[0])
        out.append(_from_msh(*((1 - t) * a + t * b for a, b in zip(m1, m2))))
    return out


# ── PNG ─────────────────────────────────────────────────────────────────────

def write_png(path: Path, rows):
    h, w = len(rows), len(rows[0])
    raw = b"".join(b"\x00" + bytes(v for px in row for v in px) for row in rows)
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    path.write_bytes(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def lerp_stops(stops, t):
    x = t * (len(stops) - 1)
    k = min(int(x), len(stops) - 2)
    f = x - k
    return tuple(stops[k][j] * (1 - f) + stops[k + 1][j] * f for j in range(3))


def strip(stops, kinds, w=512, band=28):
    rows = []
    for kind in kinds:
        row = [tuple(round(v * 255) for v in simulate(lerp_stops(stops, x / (w - 1)), kind)) for x in range(w)]
        rows += [row] * band
        rows += [[(0x16, 0x16, 0x16)] * w] * 4
    return rows[:-4]


def swatches(colors, kinds, cell=36):
    rows = []
    for kind in kinds:
        row = []
        for c in colors:
            px = tuple(round(v * 255) for v in simulate(c, kind))
            row += [px] * (cell - 4) + [(0x16, 0x16, 0x16)] * 4
        rows += [row] * cell
        rows += [[(0x16, 0x16, 0x16)] * len(row)] * 4
    return rows[:-4]


# ── report ──────────────────────────────────────────────────────────────────

KINDS = ["normal", "deuteranopia", "protanopia", "tritanopia"]


def main() -> None:
    rust = "--rust" in sys.argv
    (L0, C0, H0), acc = accent_scale()
    print(f"logo {LOGO}: OKLCH L={L0:.3f} C={C0:.3f} h={H0:.1f}")
    print("\n| step | hex | " + " | ".join(f"on {k} {v}" for k, v in SURFACES.items()) + " | white text on it |")
    print("|---|---|" + "---|" * len(SURFACES) + "---|")
    for s, hx in acc.items():
        cs = " | ".join(f"{contrast(hex_rgb(hx), hex_rgb(v)):.2f}" for v in SURFACES.values())
        print(f"| {s} | `{hx}` | {cs} | {contrast(hex_rgb(hx), (1, 1, 1)):.2f} |")

    L60, L70 = oklab(hex_rgb(acc[60]))[0], oklab(hex_rgb(acc[70]))[0]
    a60 = oklab(hex_rgb(acc[60]))
    hov = oklab_to_lin((L60 + L70) / 2, a60[1], a60[2])
    hov_hex = rgb_hex(tuple(from_lin(max(0, min(1, v))) for v in hov))
    print(f"\n60-hover (OKLab L midway 60/70, the logo's a, b): `{hov_hex}`, white text {contrast(hex_rgb(hov_hex), (1, 1, 1)):.2f}")

    maps = mpl_maps()
    chosen = {
        "MAGNITUDE (viridis 0.15–1.00)": sample(maps["_viridis_data"], 0.15, 1.0),
        "TEMPERATURE (Moreland cool-warm)": cool_warm(),
        "QUALITY (magma 0.25–0.98)": sample(maps["_magma_data"], 0.25, 0.98),
    }
    OUT.mkdir(parents=True, exist_ok=True)
    files = ["map-magnitude.png", "map-temperature.png", "map-quality.png"]
    for (name, stops), fname in zip(chosen.items(), files):
        Ls = [oklab(c)[0] for c in stops]
        mono = all(b > a for a, b in zip(Ls, Ls[1:]))
        print(f"\n{name}: OKLab L {Ls[0]:.3f} → {Ls[-1]:.3f}, monotonic={mono}, "
              f"low end vs canvas {contrast(stops[0], hex_rgb(SURFACES['background'])):.2f}:1")
        for kind in KINDS:
            sim = [simulate(c, kind) for c in stops]
            d = min(dist(a, b) for a, b in zip(sim, sim[1:]))
            ends = dist(sim[0], sim[-1])
            sl = [oklab(c)[0] for c in sim]
            half = len(sl) // 2
            if "TEMPERATURE" in name:
                m = all(b > a for a, b in zip(sl[:half + 1], sl[1:half + 1])) and all(b < a for a, b in zip(sl[half:], sl[half + 1:]))
            else:
                m = all(b > a for a, b in zip(sl, sl[1:]))
            print(f"  {kind:13s} min adjacent ΔE_ok {d:.4f}  end-to-end {ends:.3f}  lightness monotonic{' per half' if 'TEMPERATURE' in name else ''}={m}")
        write_png(OUT / fname, strip(stops, KINDS))
        if rust:
            print("  [" + ", ".join(f"rgb({rgb_hex(c)[1:]})" for c in stops) + "]")
    cat = [hex_rgb(h) for _, h in CATEGORICAL]
    print("\nCategorical (Carbon dark 14), min pairwise OKLab distance among the first n:")
    for kind in KINDS:
        sim = [simulate(c, kind) for c in cat]
        res = []
        for n in (4, 6, 8, 14):
            pairs = [(dist(sim[i], sim[j]), i, j) for i in range(n) for j in range(i + 1, n)]
            d, i, j = min(pairs)
            res.append(f"n={n}: {d:.3f} ({CATEGORICAL[i][0]}~{CATEGORICAL[j][0]})")
        print(f"  {kind:13s} " + "; ".join(res))
    write_png(OUT / "categorical.png", swatches(cat, KINDS))
    write_png(OUT / "accent.png", swatches([hex_rgb(v) for v in acc.values()], ["normal"]))


if __name__ == "__main__":
    main()
