#!/usr/bin/env python3
"""Rebuild phosphor-subset.ttf: the Phosphor Regular glyphs `src/ui/icons.rs` names.

    python3 crates/app/assets/fonts/subset-icons.py [path/to/Phosphor.ttf]

Needs `pip install fonttools`.  Without an argument the font and the
codepoint table are read from the `egui-phosphor` 0.11 crate in the cargo
registry (`cargo fetch` first).  Phosphor Icons are MIT licensed
(LICENSE-phosphor.txt).  Run it after adding an `Icon` to icons.rs;
`cargo test -p openflume-app --test icons` fails when a glyph is missing.
"""
import glob
import os
import re
import subprocess
import sys

here = os.path.dirname(os.path.abspath(__file__))
icons_rs = os.path.join(here, "..", "..", "src", "ui", "icons.rs")
crate = glob.glob(os.path.expanduser("~/.cargo/registry/src/*/egui-phosphor-0.11.0"))
if not crate:
    sys.exit("egui-phosphor 0.11.0 not found in the cargo registry; run `cargo fetch`")
crate = crate[0]
font = sys.argv[1] if len(sys.argv) > 1 else os.path.join(crate, "res", "Phosphor.ttf")

table = {}
for line in open(os.path.join(crate, "src", "variants", "regular.rs")):
    m = re.match(r'pub const (\w+): &str = "\\u\{([0-9A-Fa-f]+)\}";', line)
    if m:
        table[m.group(1)] = m.group(2)

names = sorted(set(re.findall(r"=>\s*([A-Z0-9_]+),", open(icons_rs).read())))
missing = [n for n in names if n not in table]
if missing:
    sys.exit(f"unknown Phosphor glyph names: {missing}")
unicodes = ",".join(f"U+{table[n]}" for n in names)
out = os.path.join(here, "phosphor-subset.ttf")
subprocess.check_call(
    [
        "pyftsubset", font, f"--unicodes={unicodes}", f"--output-file={out}",
        "--layout-features=", "--no-hinting", "--drop-tables+=DSIG",
        "--name-IDs=*", "--notdef-outline",
    ]
)
print(f"{len(names)} glyphs -> {out} ({os.path.getsize(out)} bytes)")
