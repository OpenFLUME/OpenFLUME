# /// script
# requires-python = ">=3.10"
# dependencies = ["cairosvg==2.8.2"]
# ///
"""Render the OpenFLUME "O" mark to the native app's window / Dock icon.

    uv run tools/render-app-icon.py

reads `docs/public/favicon.svg` (the square "O" mark, also the web build's
favicon as `crates/app/assets/favicon.svg`) and writes the 256 x 256 RGBA PNG
`crates/app/assets/icon-256.png`, which `openflume_app::platform::window_icon`
embeds.  cairosvg needs the Cairo C library (`brew install cairo`; on macOS
with Homebrew run with `DYLD_FALLBACK_LIBRARY_PATH=/opt/homebrew/lib`).
"""

from pathlib import Path

import cairosvg

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "docs" / "public" / "favicon.svg"
TARGET = ROOT / "crates" / "app" / "assets" / "icon-256.png"
SIZE = 256


def main() -> None:
    cairosvg.svg2png(
        url=str(SOURCE),
        write_to=str(TARGET),
        output_width=SIZE,
        output_height=SIZE,
    )
    print(f"wrote {TARGET.relative_to(ROOT)} ({SIZE}x{SIZE}) from {SOURCE.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
