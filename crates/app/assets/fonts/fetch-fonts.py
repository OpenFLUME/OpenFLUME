# /// script
# requires-python = ">=3.10"
# dependencies = ["fonttools>=4.60"]
# ///
"""Build the bundled UI typeface: the fallback for the system font.

    uv run crates/app/assets/fonts/fetch-fonts.py

The editor draws in the platform's UI font (SF Pro, Segoe UI, the
fontconfig `system-ui` match; `ui::fonts`).  The web build cannot read
system fonts (egui rasterises its own text), and a desktop without one
needs something too, so one face is bundled: **Inter** 4.1 (rsms/inter,
SIL OFL 1.1 with no Reserved Font Name, `LICENSE-inter.txt`), Regular and
SemiBold, from the static TTFs of the release archive pinned below.

Inter is the open face closest to SF Pro Text: at 13 px a sample UI line
sets within 1 % of SF's width (Plex Sans was 5 % narrower and a 1.3 em line
box against SF's 1.18), so the headless renders, which use this face,
lay out like the native app.  The OFL without a Reserved Font Name lets us
ship a modified subset under the same name, so each file is:

* subset to the blocks below (Latin, Greek, punctuation, super/subscripts,
  arrows, the math operators the UI uses); `noto-sans-fallback.ttf`
  (`subset-fallback.py`) and egui's faces cover the rest;
* with `tnum` baked into the cmap: the digits map to Inter's tabular
  figures, so columns of numbers align with no OpenType shaping (egui does
  none).  `ui::fonts` does the same at runtime for the system font;
* with the `kern` pairs of printable ASCII written as a legacy `kern`
  table, the only kerning egui's `ab_glyph` backend reads;
* with no layout tables and no hinting (egui uses neither).

`tests/design_tokens.rs` checks the digits are tabular and the faces load;
`tests/glyph_coverage.rs` checks every character the UI shows has a glyph.
"""

import hashlib
import io
import urllib.request
import zipfile
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont, newTable
from fontTools.ttLib.tables._k_e_r_n import KernTable_format_0

HERE = Path(__file__).resolve().parent
URL = "https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip"
ARCHIVE_SHA = "9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e"

# (member, bundled name)
FACES = [
    ("extras/ttf/Inter-Regular.ttf", "inter-regular.ttf"),
    ("extras/ttf/Inter-SemiBold.ttf", "inter-semibold.ttf"),
]

BLOCKS = [
    "U+0020-007E",  # Basic Latin
    "U+00A0-00FF",  # Latin-1 supplement (µ, °, ±, ×)
    "U+0100-017F",  # Latin extended-A
    "U+0370-03FF",  # Greek
    "U+2000-206F",  # general punctuation (– — … ‘ ’ “ ” •)
    "U+2070-209F",  # superscripts and subscripts
    "U+20AC",       # euro
    "U+2190-21FF",  # arrows
    "U+2212",       # minus
    "U+2248",       # almost equal
    "U+2260-2265",  # ≠ ≤ ≥
]


def single_subst(font: TTFont, feature: str) -> dict[str, str]:
    """The single substitutions of one GSUB feature."""
    gsub = font["GSUB"].table
    out: dict[str, str] = {}
    for rec in gsub.FeatureList.FeatureRecord:
        if rec.FeatureTag != feature:
            continue
        for index in rec.Feature.LookupListIndex:
            lookup = gsub.LookupList.Lookup[index]
            for st in lookup.SubTable:
                if lookup.LookupType == 7:
                    st = st.ExtSubTable
                if hasattr(st, "mapping"):
                    out.update(st.mapping)
    return out


def ascii_kerning(font: TTFont) -> dict[tuple[str, str], int]:
    """GPOS `kern` x-advance adjustments between printable ASCII glyphs."""
    cmap = font.getBestCmap()
    glyphs = [cmap[c] for c in range(0x20, 0x7F) if c in cmap]
    wanted = set(glyphs)
    gpos = font["GPOS"].table
    lookups = set()
    for rec in gpos.FeatureList.FeatureRecord:
        if rec.FeatureTag == "kern":
            lookups.update(rec.Feature.LookupListIndex)
    pairs: dict[tuple[str, str], int] = {}
    for index in sorted(lookups):
        lookup = gpos.LookupList.Lookup[index]
        for st in lookup.SubTable:
            if lookup.LookupType == 9:
                st = st.ExtSubTable
            if getattr(st, "LookupType", 2) != 2 and lookup.LookupType not in (2, 9):
                continue
            cov = st.Coverage.glyphs
            if st.Format == 1:
                for first, pset in zip(cov, st.PairSet):
                    if first not in wanted:
                        continue
                    for rec in pset.PairValueRecord:
                        v = getattr(rec.Value1, "XAdvance", 0) if rec.Value1 else 0
                        if rec.SecondGlyph in wanted and v:
                            pairs.setdefault((first, rec.SecondGlyph), v)
            elif st.Format == 2:
                c1 = st.ClassDef1.classDefs
                c2 = st.ClassDef2.classDefs
                covered = set(cov)
                for first in glyphs:
                    if first not in covered:
                        continue
                    row = st.Class1Record[c1.get(first, 0)].Class2Record
                    for second in glyphs:
                        rec = row[c2.get(second, 0)]
                        v = getattr(rec.Value1, "XAdvance", 0) if rec.Value1 else 0
                        if v:
                            pairs.setdefault((first, second), v)
    return pairs


def build(data: bytes, out: Path) -> None:
    font = TTFont(io.BytesIO(data))
    tnum = single_subst(font, "tnum")
    kerning = ascii_kerning(font)
    # Bake `tnum`: every code point whose glyph has a tabular form maps to it.
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap = {cp: tnum.get(g, g) for cp, g in table.cmap.items()}
    # Remap kerning pairs whose glyphs were swapped for their tabular forms.
    kern = newTable("kern")
    kern.version = 0
    sub = KernTable_format_0()
    sub.version, sub.coverage, sub.format = 0, 1, 0
    sub.kernTable = {(tnum.get(a, a), tnum.get(b, b)): v for (a, b), v in kerning.items()}
    kern.kernTables = [sub]
    font["kern"] = kern

    opts = subset.Options()
    opts.layout_features = []
    opts.drop_tables += ["GSUB", "GPOS", "GDEF", "STAT"]
    opts.hinting = False
    opts.legacy_kern = True
    opts.name_IDs = ["*"]
    opts.notdef_outline = True
    sub_ = subset.Subsetter(opts)
    unicodes = []
    for block in BLOCKS:
        lo, _, hi = block[2:].partition("-")
        unicodes.extend(range(int(lo, 16), int(hi or lo, 16) + 1))
    sub_.populate(unicodes=unicodes)
    sub_.subset(font)
    font.save(out)
    print(out.name, out.stat().st_size, "bytes,", len(sub.kernTable), "kerning pairs")


def main() -> None:
    raw = urllib.request.urlopen(URL, timeout=300).read()
    if hashlib.sha256(raw).hexdigest() != ARCHIVE_SHA:
        raise SystemExit("Inter-4.1.zip: SHA-256 differs from the pinned release")
    z = zipfile.ZipFile(io.BytesIO(raw))
    for member, name in FACES:
        build(z.read(member), HERE / name)
    lic = z.read("LICENSE.txt").replace(b"\r\n", b"\n")
    (HERE / "LICENSE-inter.txt").write_bytes(lic)


if __name__ == "__main__":
    main()
