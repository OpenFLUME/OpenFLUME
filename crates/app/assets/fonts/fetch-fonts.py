# /// script
# requires-python = ">=3.10"
# dependencies = ["fonttools==4.60.1"]
# ///
"""Fetch the UI typefaces and rebuild the symbol fallback subset.

    uv run crates/app/assets/fonts/fetch-fonts.py

* Atkinson Hyperlegible Next Regular and SemiBold, Atkinson Hyperlegible Mono
  Regular: the static TTFs of the Google Fonts source repositories (Braille
  Institute design, SIL OFL 1.1, `OFL-Atkinson.txt`), pinned below.  Only the
  weights the type tokens use are bundled (`ui::tokens::font`).
* `noto-fallback-subset.ttf`: Noto Sans (SIL OFL 1.1, `OFL-Noto.txt`) at
  wght 400 / wdth 100, subset to the characters Atkinson lacks that the UI
  writes: Greek (ρ η λ σ …), Latin Extended Additional (ṁ), super- and
  subscripts (₂ ⁻¹), primes.  Arrows and geometric shapes (→ ▲ ● ▾) still
  come from egui's bundled Hack, which `ui::theme::apply` keeps as the last
  fallback.  `tests/design_tokens.rs` checks the coverage.
"""

import urllib.request
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

HERE = Path(__file__).resolve().parent
NEXT = "https://raw.githubusercontent.com/googlefonts/atkinson-hyperlegible-next/7925f50f649b3813257faf2f4c0b381011f434f1"
MONO = "https://raw.githubusercontent.com/googlefonts/atkinson-hyperlegible-next-mono/154d50362016cc3e873eb21d242cd0772384c8f9"
NOTO = "https://raw.githubusercontent.com/google/fonts/99c71a05dd6b9e1224bd42d3ecef52ad91f72f65/ofl/notosans/NotoSans%5Bwdth,wght%5D.ttf"

FILES = {
    "AtkinsonHyperlegibleNext-Regular.ttf": f"{NEXT}/fonts/ttf/AtkinsonHyperlegibleNext-Regular.ttf",
    "AtkinsonHyperlegibleNext-SemiBold.ttf": f"{NEXT}/fonts/ttf/AtkinsonHyperlegibleNext-SemiBold.ttf",
    "AtkinsonHyperlegibleMono-Regular.ttf": f"{MONO}/fonts/ttf/AtkinsonHyperlegibleMono-Regular.ttf",
}
# Greek and Coptic, Latin Extended Additional, superscripts and subscripts,
# primes.
FALLBACK_RANGES = [(0x0370, 0x03FF), (0x1E00, 0x1EFF), (0x2070, 0x209F), (0x2032, 0x2033)]


def fetch(url: str) -> bytes:
    return urllib.request.urlopen(url, timeout=120).read()


def main() -> None:
    for name, url in FILES.items():
        (HERE / name).write_bytes(fetch(url))
    tmp = HERE / "_noto.ttf"
    tmp.write_bytes(fetch(NOTO))
    font = instancer.instantiateVariableFont(TTFont(tmp), {"wght": 400, "wdth": 100})
    tmp.unlink()
    opts = subset.Options()
    opts.layout_features = []
    opts.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    opts.notdef_outline = True
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=[c for lo, hi in FALLBACK_RANGES for c in range(lo, hi + 1)])
    sub.subset(font)
    font.save(HERE / "noto-fallback-subset.ttf")


if __name__ == "__main__":
    main()
