#!/usr/bin/env python3
"""Near-critical reference tables for `openflume-heos` from NATIVE CoolProp.

The coolprop-wasm tables (heos-reference.mjs) have no flashes with
0.95 < p/pc < 1.05 except at p == pc exactly (heos-critical-edge.mjs), which
leaves the supercritical LOX / LN2 / CO2 cooling-channel regime untested.
This script fills that gap with the CoolProp Python wheel, in the same JSON
schema, so crates/heos/tests/common/mod.rs compares it with the same code and
tolerances (tests/reference_near_critical.rs).

CoolProp version: the wheel 7.2.0 (gitrevision 98b3523d).  It is a native
build, not the coolprop-wasm 6.6.0 build behind tests/reference/ (which
reports 7.2.1dev 45cb09d9), and five commits behind the a3c74302 source the
port follows; the only source change in between (CoolProp #2648) adds
melting-line checks to PT inputs, which do not fire this far above the
melting line.  The version used is recorded in the output ("coolprop").

Grid per fluid (KEY_FLUIDS of tests/common/mod.rs plus Argon and
n-Dodecane):
  pt     PT at p/pc in {0.99, 0.999, 1.0001, 1.001, 1.01}
              x T/Tc in {0.99, 0.995, 0.999, 1.001, 1.005, 1.01}
  flash  HmassP round trip from every successful PT state, and HmassP inside
         the dome at p/pc in {0.99, 0.999} for vapour quality 0.1, 0.5, 0.9
         (h from PQ).

Usage (no project environment needed):
  uv run --no-project --python 3.12 --with CoolProp==7.2.0 \\
      tools/typescript-reference/overlay/scripts/rust-port/heos-near-critical.py [fluid ...]

Output: crates/heos/tests/reference_near_critical/<fluid>.json.gz
(deterministic: shortest round-trip floats, gzip without timestamp).
"""

import gzip
import json
import math
import os
import sys

import CoolProp
import CoolProp.CoolProp as CP

FLUIDS = [
    "Nitrogen", "Water", "ParaHydrogen", "Hydrogen", "NitrousOxide",
    "CarbonDioxide", "Oxygen", "Helium", "Methane", "R21", "Ammonia", "Air",
    "Argon", "n-Dodecane",
]
P_FRACS = [0.99, 0.999, 1.0001, 1.001, 1.01]
T_FRACS = [0.99, 0.995, 0.999, 1.001, 1.005, 1.01]
DOME_P_FRACS = [0.99, 0.999]
DOME_Q = [0.1, 0.5, 0.9]

HERE = os.path.dirname(os.path.abspath(__file__))
OUT_DIR = os.path.normpath(
    os.path.join(HERE, "../../../../../crates/heos/tests/reference_near_critical")
)
VERSION = f"native python {CoolProp.__version__} {CoolProp.__gitrevision__}"


def num(v):
    if isinstance(v, (int, float)) and not isinstance(v, bool):
        v = float(v)
        if math.isnan(v):
            return "NaN"
        if math.isinf(v):
            return "Infinity" if v > 0 else "-Infinity"
        return v
    return f"E:non-number {v!r}"


def msg(e):
    return f"E:{str(e).split(' (Operation:')[0].strip()}"


def cell(f):
    try:
        return num(f())
    except Exception as e:  # CoolProp raises ValueError / RuntimeError
        return msg(e)


STATE_COLS = [
    ("T", lambda s: s.T()),
    ("P", lambda s: s.p()),
    ("Dmass", lambda s: s.rhomass()),
    ("Hmass", lambda s: s.hmass()),
    ("Smass", lambda s: s.smass()),
    ("Umass", lambda s: s.umass()),
    ("Q", lambda s: s.Q()),
    ("phase", lambda s: s.phase()),
]
PROP_COLS = [
    ("Cpmass", lambda s: s.cpmass()),
    ("Cvmass", lambda s: s.cvmass()),
    ("speed_sound", lambda s: s.speed_sound()),
    ("viscosity", lambda s: s.viscosity()),
    ("conductivity", lambda s: s.conductivity()),
]
PH_DERIV_COLS = [
    ("dDmass_dP_Hmass", lambda s: s.first_partial_deriv(CP.iDmass, CP.iP, CP.iHmass)),
    ("dDmass_dHmass_P", lambda s: s.first_partial_deriv(CP.iDmass, CP.iHmass, CP.iP)),
    ("dT_dP_Hmass", lambda s: s.first_partial_deriv(CP.iT, CP.iP, CP.iHmass)),
    ("dT_dHmass_P", lambda s: s.first_partial_deriv(CP.iT, CP.iHmass, CP.iP)),
    ("dCpmass_dP_Hmass", lambda s: s.first_partial_deriv(CP.iCpmass, CP.iP, CP.iHmass)),
    ("dCpmass_dHmass_P", lambda s: s.first_partial_deriv(CP.iCpmass, CP.iHmass, CP.iP)),
]
PT_COLS = STATE_COLS + PROP_COLS + PH_DERIV_COLS
# Same column set as the "flash" table of heos-reference.mjs.
FLASH_COLS = STATE_COLS + PROP_COLS[:1] + PROP_COLS[3:] + PH_DERIV_COLS

PAIRS = {"PT": CP.PT_INPUTS, "HmassP": CP.HmassP_INPUTS, "PQ": CP.PQ_INPUTS}


def state(name):
    return CP.AbstractState("HEOS", name)


def run(name, cols, pair, v1, v2):
    """One row; a fresh AbstractState so rows are independent of history."""
    s = state(name)
    try:
        s.update(PAIRS[pair], v1, v2)
    except Exception as e:
        return [pair, v1, v2, msg(e)]
    return [pair, v1, v2] + [cell(lambda f=f: f(s)) for _, f in cols]


def fluid_doc(name):
    s = state(name)
    trivial = {
        "T_critical": cell(s.T_critical),
        "p_critical": cell(s.p_critical),
        "rhomolar_critical": cell(s.rhomolar_critical),
        "rhomass_critical": cell(s.rhomass_critical),
        "T_reducing": cell(s.T_reducing),
        "rhomolar_reducing": cell(s.rhomolar_reducing),
        "Tmin": cell(lambda: s.trivial_keyed_output(CP.iT_min)),
        "Tmax": cell(lambda: s.trivial_keyed_output(CP.iT_max)),
        "pmax": cell(lambda: s.trivial_keyed_output(CP.iP_max)),
        "Ttriple": cell(lambda: s.trivial_keyed_output(CP.iT_triple)),
        "ptriple": cell(lambda: s.trivial_keyed_output(CP.iP_triple)),
        "molar_mass": cell(s.molar_mass),
        "gas_constant": cell(s.gas_constant),
        "acentric": cell(s.acentric_factor),
    }
    info = {
        "CAS": CP.get_fluid_param_string(name, "CAS"),
        "aliases": CP.get_fluid_param_string(name, "aliases"),
        "pure": CP.get_fluid_param_string(name, "pure"),
    }
    tc, pc = trivial["T_critical"], trivial["p_critical"]
    pt_rows, flash_rows = [], []
    for fp in P_FRACS:
        for ft in T_FRACS:
            r = run(name, PT_COLS, "PT", fp * pc, ft * tc)
            pt_rows.append(r)
            h = r[3 + [c for c, _ in PT_COLS].index("Hmass")] if len(r) > 4 else None
            p = r[3 + [c for c, _ in PT_COLS].index("P")] if len(r) > 4 else None
            if isinstance(h, float) and isinstance(p, float):
                flash_rows.append(run(name, FLASH_COLS, "HmassP", h, p))
    for fp in DOME_P_FRACS:
        p = fp * pc
        hs = []
        for q in (0.0, 1.0):
            s = state(name)
            try:
                s.update(CP.PQ_INPUTS, p, q)
                hs.append(s.hmass())
            except Exception:
                hs.append(float("nan"))
        if not all(math.isfinite(h) for h in hs):
            continue
        for q in DOME_Q:
            flash_rows.append(
                run(name, FLASH_COLS, "HmassP", hs[0] + q * (hs[1] - hs[0]), p)
            )
    cols = lambda cs: ["pair", "v1", "v2"] + [c for c, _ in cs]
    return {
        "fluid": name,
        "coolprop": VERSION,
        "info": info,
        "trivial": trivial,
        "tables": {
            "pt": {"cols": cols(PT_COLS), "rows": pt_rows},
            "flash": {"cols": cols(FLASH_COLS), "rows": flash_rows},
        },
    }


def main():
    names = sys.argv[1:] or FLUIDS
    os.makedirs(OUT_DIR, exist_ok=True)
    for name in names:
        doc = fluid_doc(name)
        text = json.dumps(doc, separators=(",", ":"), allow_nan=False)
        path = os.path.join(OUT_DIR, f"{name}.json.gz")
        with open(path, "wb") as f:
            f.write(gzip.compress(text.encode(), compresslevel=9, mtime=0))
        n = sum(len(t["rows"]) for t in doc["tables"].values())
        print(f"{name}: {n} rows -> {os.path.relpath(path)}", file=sys.stderr)


if __name__ == "__main__":
    main()
