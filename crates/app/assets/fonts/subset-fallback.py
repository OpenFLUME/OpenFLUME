#!/usr/bin/env python3
"""Rebuild noto-sans-fallback.ttf: the fallback face for glyphs the primary
UI font lacks (`theme::FALLBACK_FONTS`).

    uv run --with fonttools python3 crates/app/assets/fonts/subset-fallback.py path/to/NotoSans[wdth,wght].ttf

The source is Noto Sans from google/fonts (`ofl/notosans`, SIL Open Font
Licence 1.1, LICENSE-noto-sans.txt). The variable font is pinned to the
Regular weight and normal width, to sit beside the primary face (the system
UI font or the bundled Inter Regular), and subset to the Unicode blocks below. The blocks are whole ranges, not the
glyphs used today, so new labels with a modifier letter, accented Latin,
super/subscript or math symbol keep rendering without a rebuild.
`cargo test -p openflume-app --test glyph_coverage` fails when any shown
character has no glyph in the font chain.
"""
import os
import subprocess
import sys
import tempfile

BLOCKS = [
    "U+0250-02FF",  # IPA extensions, spacing modifier letters (ˣ)
    "U+0300-036F",  # combining diacritics
    "U+0370-03FF",  # Greek
    "U+1E00-1EFF",  # Latin extended additional (ṁ)
    "U+2070-209F",  # superscripts and subscripts
    "U+2190-21FF",  # arrows
    "U+2200-22FF",  # mathematical operators
]

if len(sys.argv) != 2:
    sys.exit(__doc__)
here = os.path.dirname(os.path.abspath(__file__))
out = os.path.join(here, "noto-sans-fallback.ttf")
with tempfile.TemporaryDirectory() as tmp:
    static = os.path.join(tmp, "regular.ttf")
    subprocess.check_call(
        [sys.executable, "-m", "fontTools.varLib.instancer", sys.argv[1],
         "wght=400", "wdth=100", "--static", "-o", static]
    )
    subprocess.check_call(
        [sys.executable, "-m", "fontTools.subset", static,
         f"--unicodes={','.join(BLOCKS)}", f"--output-file={out}",
         # egui draws glyphs without shaping: no layout tables, no hinting
         "--layout-features=", "--drop-tables+=GSUB,GPOS,GDEF", "--no-hinting",
         "--desubroutinize"]
    )
print(out, os.path.getsize(out), "bytes")
