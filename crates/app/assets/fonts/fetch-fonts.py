# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
"""Fetch the UI typefaces.

    uv run crates/app/assets/fonts/fetch-fonts.py

* Atkinson Hyperlegible Next Regular and SemiBold, Atkinson Hyperlegible Mono
  Regular: the static TTFs of the Google Fonts source repositories (Braille
  Institute design, SIL OFL 1.1, `OFL-Atkinson.txt`), pinned below.  Only the
  weights the type tokens use are bundled (`ui::tokens::font`).
* The fallback for what Atkinson lacks (Greek, ṁ, ˣ, sub/superscripts,
  arrows, math) is `noto-sans-fallback.ttf`, built by `subset-fallback.py`;
  `tests/design_tokens.rs` and `tests/glyph_coverage.rs` check the coverage.
"""

import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
NEXT = "https://raw.githubusercontent.com/googlefonts/atkinson-hyperlegible-next/7925f50f649b3813257faf2f4c0b381011f434f1"
MONO = "https://raw.githubusercontent.com/googlefonts/atkinson-hyperlegible-next-mono/154d50362016cc3e873eb21d242cd0772384c8f9"

FILES = {
    "AtkinsonHyperlegibleNext-Regular.ttf": f"{NEXT}/fonts/ttf/AtkinsonHyperlegibleNext-Regular.ttf",
    "AtkinsonHyperlegibleNext-SemiBold.ttf": f"{NEXT}/fonts/ttf/AtkinsonHyperlegibleNext-SemiBold.ttf",
    "AtkinsonHyperlegibleMono-Regular.ttf": f"{MONO}/fonts/ttf/AtkinsonHyperlegibleMono-Regular.ttf",
}


def fetch(url: str) -> bytes:
    return urllib.request.urlopen(url, timeout=120).read()


def main() -> None:
    for name, url in FILES.items():
        (HERE / name).write_bytes(fetch(url))


if __name__ == "__main__":
    main()
