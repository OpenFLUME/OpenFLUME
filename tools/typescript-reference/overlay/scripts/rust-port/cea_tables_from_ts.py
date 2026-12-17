#!/usr/bin/env python3
"""One-shot port helper: regenerate crates/core/src/combustion/cea_tables.rs
from the committed TypeScript tables (src/core/combustion/generated/ceaTables.ts)
without needing the `cea` package, by feeding the parsed numbers through the
emitter of scripts/build-cea-tables.py.  Afterwards it re-parses the written
Rust and asserts every number is bit-identical to the TypeScript one.

    python3 scripts/rust-port/cea_tables_from_ts.py [--check]

Delete together with the TypeScript tree.
"""

import importlib.util
import re
import sys
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parents[2]
TS = ROOT / "src/core/combustion/generated/ceaTables.ts"

spec = importlib.util.spec_from_file_location("build_cea", ROOT / "scripts/build-cea-tables.py")
build = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)

text = TS.read_text()
version = re.search(r'ceaVersion: "([^"]+)"', text).group(1)


def parse_block(body: str, field: str):
    """Numeric (nested) array literal following `field:` (bracket-balanced)."""
    i = re.search(rf"\b{field}: \[", body).end() - 1
    depth = 0
    for j in range(i, len(body)):
        depth += {"[": 1, "]": -1}.get(body[j], 0)
        if depth == 0:
            break
    return np.array(eval(body[i : j + 1]), dtype=float)  # numeric literals only


tables = {}
grids = {}
for key in ("lox-rp1", "lox-ch4"):
    start = text.index(f'"{key}": {{')
    end = text.index("\n  },", start)
    body = text[start:end]
    grids[key] = (parse_block(body, "pcGridPa"), parse_block(body, "ofGrid"))
    tables[key] = {f: parse_block(body, f) for f in ("t0", "mw", "gammaS", "muPaS", "cstar")}

# The emitter prints the module-level grids; they must be the TS grids.
for key, (pc, of) in grids.items():
    build.PC_GRID_PA = pc
    build.OF_GRID = of
    for k2, (pc2, of2) in grids.items():
        assert np.array_equal(pc, pc2) and np.array_equal(of, of2)

out = build.emit_file(tables, version)

if "--check" in sys.argv[1:]:
    ok = build.OUT_PATH.read_text() == out
    print("up to date" if ok else "STALE")
    sys.exit(0 if ok else 1)

build.OUT_PATH.write_text(out)

# Bit-identity check: re-parse the Rust text.
rs = build.OUT_PATH.read_text()
for key in tables:
    name = key.upper().replace("-", "_")
    start = rs.index(f"pub static {name}")
    end = rs.index("\n};", start)
    body = rs[start:end]

    def rs_block(field):
        return parse_block(body, field)

    pc, of = grids[key]
    assert np.array_equal(rs_block("pc_grid_pa"), pc)
    assert np.array_equal(rs_block("of_grid"), of)
    for ts_field, rs_field in (("t0", "t0"), ("mw", "mw"), ("gammaS", "gamma_s"),
                               ("muPaS", "mu_pa_s"), ("cstar", "cstar")):
        a, b = tables[key][ts_field], rs_block(rs_field)
        assert a.shape == b.shape == (25, 33), (key, ts_field, a.shape, b.shape)
        assert a.tobytes() == b.tobytes(), (key, ts_field)
print(f"wrote {build.OUT_PATH} (CEA {version}); all 6600 numbers bit-identical to the TS tables")
