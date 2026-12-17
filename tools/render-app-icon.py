# /// script
# requires-python = ">=3.10"
# dependencies = ["cairosvg==2.9.1", "pillow==13.0.0"]
# ///
"""Render the OpenFLUME app icon in every format the desktop packages use.

    uv run tools/render-app-icon.py

The icon is the "O" mark of `docs/public/favicon.svg` (also the web build's
favicon, `crates/app/assets/favicon.svg`) on a white rounded tile, laid out
on Apple's 1024 px icon grid: an 824 px tile with a 100 px margin and a soft
drop shadow. Windows and Linux use the same artwork. Writes

* `crates/app/assets/icon-256.png`, the window and Dock icon that
  `openflume_app::platform::window_icon` embeds;
* `crates/app/packaging/icons/`: `icon.icns` (macOS bundle), `icon.ico`
  (Windows: installer, shortcuts and the `.exe` resource) and
  `{32,64,128,256,512}x….png` (the Linux hicolor theme and the AppImage).

The output is a pure function of the SVG and the pinned libraries, so a rerun
leaves the files unchanged. cairosvg needs the Cairo C library (`brew install
cairo`; on macOS with Homebrew run with
`DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib`).
"""

import io
import re
from pathlib import Path

import cairosvg
from PIL import Image, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "docs" / "public" / "favicon.svg"
WINDOW_ICON = ROOT / "crates" / "app" / "assets" / "icon-256.png"
PACKAGE_DIR = ROOT / "crates" / "app" / "packaging" / "icons"

CANVAS = 1024
TILE = 824
MARGIN = (CANVAS - TILE) // 2
# Apple's macOS 11 template: corner radius 185.4 px on the 824 px tile.
RADIUS = 185.4
# The mark's own square viewBox, scaled so the "O" fills about 60 % of the
# tile's height (the glyph is 87 % of its viewBox).
MARK = 560
PNG_SIZES = (32, 64, 128, 256, 512)
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)


def mark_svg() -> tuple[str, str, str]:
    """The favicon's viewBox, fill and path data."""
    text = SOURCE.read_text()
    view_box = re.search(r'viewBox="([^"]+)"', text).group(1)
    fill = re.search(r'fill="([^"]+)"', text).group(1)
    path = re.search(r'<path d="([^"]+)"', text).group(1)
    return view_box, fill, path


def tile_svg() -> str:
    view_box, fill, path = mark_svg()
    at = (CANVAS - MARK) / 2
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="{CANVAS}" height="{CANVAS}">
  <defs>
    <linearGradient id="face" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#ffffff"/>
      <stop offset="1" stop-color="#e9eef3"/>
    </linearGradient>
  </defs>
  <rect x="{MARGIN}" y="{MARGIN}" width="{TILE}" height="{TILE}" rx="{RADIUS}" ry="{RADIUS}"
        fill="url(#face)" stroke="#d5dde5" stroke-width="2"/>
  <svg x="{at}" y="{at}" width="{MARK}" height="{MARK}" viewBox="{view_box}">
    <path d="{path}" fill="{fill}"/>
  </svg>
</svg>"""


def master() -> Image.Image:
    png = cairosvg.svg2png(bytestring=tile_svg().encode(), output_width=CANVAS, output_height=CANVAS)
    tile = Image.open(io.BytesIO(png)).convert("RGBA")
    # The drop shadow of Apple's template: black at 30 %, 10 px down, 20 px blur.
    alpha = tile.getchannel("A").point(lambda a: a * 3 // 10)
    shadow = Image.new("RGBA", tile.size, (0, 0, 0, 0))
    shadow.putalpha(alpha)
    shadow = shadow.filter(ImageFilter.GaussianBlur(20))
    out = Image.new("RGBA", tile.size, (0, 0, 0, 0))
    out.alpha_composite(shadow, (0, 10))
    out.alpha_composite(tile)
    return out


def scaled(image: Image.Image, size: int) -> Image.Image:
    return image.resize((size, size), Image.Resampling.LANCZOS)


def save_png(image: Image.Image, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    image.save(path, format="PNG", optimize=True)
    print(f"wrote {path.relative_to(ROOT)} ({image.width}x{image.height})")


def main() -> None:
    icon = master()
    save_png(scaled(icon, 256), WINDOW_ICON)
    for size in PNG_SIZES:
        save_png(scaled(icon, size), PACKAGE_DIR / f"{size}x{size}.png")
    icns = PACKAGE_DIR / "icon.icns"
    icon.save(icns, format="ICNS")
    print(f"wrote {icns.relative_to(ROOT)}")
    ico = PACKAGE_DIR / "icon.ico"
    icon.save(ico, format="ICO", sizes=[(s, s) for s in ICO_SIZES])
    print(f"wrote {ico.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
