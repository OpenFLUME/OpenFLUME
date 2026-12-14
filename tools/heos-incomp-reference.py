#!/usr/bin/env python3
"""Reference table for the incompressible backend of `openflume-heos`
(`crates/heos/src/incomp/`) from NATIVE CoolProp.

CoolProp version: the 7.2.0 wheel (gitrevision 98b3523d).  Its INCOMP
sources (src/Backends/Incompressible, PolyMath, Solvers, MatrixMath,
IncompressibleFluid.h, the high-level name parsing in CoolProp.cpp) and data
(dev/incompressible_liquids/json, dev/generate_headers.py) are identical to
commit a3c74302, which the port follows (`git diff --stat v7.2.0 a3c74302`
over those paths is empty).  CoolProp 8.x is NOT a valid reference: it
refits the coefficients, adds Chebyshev forms and drops the placeholder
fits, so its values differ.

Grid per fluid (all 126 of CoolProp's library):
  x      pure fluids: none; solutions: 5 points from xmin to xmax plus xbase
  T      11 points from Tmin to Tmax plus Tbase, 293.15 K and TminPsat when
         inside the range (exercises the expansion points and the reference
         state exactly)
  p      101325, 2e6 and 5e7 Pa
  pt     PT update -> D, Cpmass, Hmass, Smass, Umass, viscosity,
         conductivity, (dD/dT)_p, (dH/dp)_T, (dS/dp)_T
  flash  HmassP and PSmass round trips from every successful PT state
  curves T_freeze(101325 Pa, x) and psat(T) (QT with Q = 0)
  reject out-of-range probes (T beyond the limits, below freezing, h beyond
         the range, negative p)

Every cell is a number or "E:<CoolProp message>".

Usage (no project environment needed):
  uv run --no-project --python 3.12 --with CoolProp==7.2.0 \\
      tools/heos-incomp-reference.py

Output: crates/heos/tests/reference_incomp/incomp.json.gz (deterministic:
shortest round-trip floats, sorted keys, gzip without timestamp).
"""

import gzip
import json
import math
import os

import CoolProp
import CoolProp.CoolProp as CP

PRESSURES = [101325.0, 2.0e6, 5.0e7]
PT_KEYS = ["D", "C", "H", "S", "U", "V", "L", "dDdT", "dHdp", "dSdp"]


def num(v):
    if isinstance(v, float) and not math.isfinite(v):
        return "nan" if math.isnan(v) else ("inf" if v > 0 else "-inf")
    return v


def err(e):
    return "E:" + str(e).strip()


def linspace(a, b, n):
    return [a + (b - a) * i / (n - 1) for i in range(n - 1)] + [b]


def new_state(name, x):
    s = CP.AbstractState("INCOMP", name)
    if x is None:
        return s, "pure"
    try:
        s.set_mass_fractions([x])
        return s, "mass"
    except Exception:
        s.set_volu_fractions([x])
        return s, "volume"


def output(fn):
    try:
        return num(fn())
    except Exception as e:  # noqa: BLE001 - CoolProp raises ValueError & co.
        return err(e)


def pt_row(s, p, t):
    try:
        s.update(CP.PT_INPUTS, p, t)
    except Exception as e:  # noqa: BLE001
        return err(e)
    return [
        output(s.rhomass),
        output(s.cpmass),
        output(s.hmass),
        output(s.smass),
        output(s.umass),
        output(s.viscosity),
        output(s.conductivity),
        output(lambda: s.first_partial_deriv(CP.iDmass, CP.iT, CP.iP)),
        output(lambda: s.first_partial_deriv(CP.iHmass, CP.iP, CP.iT)),
        output(lambda: s.first_partial_deriv(CP.iSmass, CP.iP, CP.iT)),
    ]


def flash(s, pair, v1, v2):
    try:
        s.update(pair, v1, v2)
        return num(s.T())
    except Exception as e:  # noqa: BLE001
        return err(e)


def fluid_table(name):
    probe = CP.AbstractState("INCOMP", name)
    tmin, tmax = probe.Tmin(), probe.Tmax()
    xmin = probe.keyed_output(CP.ifraction_min)
    xmax = probe.keyed_output(CP.ifraction_max)
    pure = name in PURE
    meta = json.load(open(os.path.join(JSON_DIR, name + ".json")))
    tbase, tminpsat, xbase = meta["Tbase"], meta["TminPsat"], meta["xbase"]
    xs = [None] if pure else sorted(set(linspace(xmin, xmax, 5) + [xbase]))
    ts = linspace(tmin, tmax, 11)
    for extra in (tbase, 293.15, tminpsat):
        if tmin < extra < tmax:
            ts.append(extra)
    ts = sorted(set(ts))
    out = {
        "name": name,
        "Tmin": tmin,
        "Tmax": tmax,
        "xmin": xmin,
        "xmax": xmax,
        "description": meta["description"],
        "cases": [],
    }
    for x in xs:
        s, basis = new_state(name, x)
        out["basis"] = basis
        case = {"x": x, "T": ts, "p": PRESSURES, "pt": [], "flash_h": [], "flash_s": []}
        for p in PRESSURES:
            rows, fh, fs = [], [], []
            for t in ts:
                row = pt_row(s, p, t)
                rows.append(row)
                if isinstance(row, list) and isinstance(row[2], float):
                    fh.append(flash(s, CP.HmassP_INPUTS, row[2], p))
                    fs.append(flash(s, CP.PSmass_INPUTS, p, row[3]))
                else:
                    fh.append(None)
                    fs.append(None)
            case["pt"].append(rows)
            case["flash_h"].append(fh)
            case["flash_s"].append(fs)
        case["T_freeze"] = output(lambda: s.melting_line(CP.iT, CP.iP, 101325.0))
        case["psat"] = [flash_p(s, t) for t in ts]
        # Rejections: (p, T) probes and h outside [h(Tmin), h(Tmax)].
        rej = []
        for p, t in [
            (101325.0, tmin - 0.01),
            (101325.0, tmax + 0.01),
            (-1.0, 0.5 * (tmin + tmax)),
        ]:
            rej.append({"p": p, "T": t, "r": pt_row(s, p, t)})
        if isinstance(case["T_freeze"], float) and case["T_freeze"] - 0.01 > tmin:
            t = case["T_freeze"] - 0.01
            rej.append({"p": 101325.0, "T": t, "r": pt_row(s, 101325.0, t)})
        case["reject_pt"] = rej
        hr = []
        for t, dh in ((tmin, -1.0e4), (tmax, 1.0e4)):
            row = pt_row(s, 2.0e6, t)
            if isinstance(row, list) and isinstance(row[2], float):
                h = row[2] + dh
                hr.append({"p": 2.0e6, "h": h, "T": flash(s, CP.HmassP_INPUTS, h, 2.0e6)})
        case["reject_h"] = hr
        out["cases"].append(case)
    return out


def flash_p(s, t):
    try:
        s.update(CP.QT_INPUTS, 0.0, t)
        return num(s.p())
    except Exception as e:  # noqa: BLE001
        return err(e)


HERE = os.path.dirname(os.path.abspath(__file__))
JSON_DIR = os.environ.get("COOLPROP_INCOMP_JSON", "")
PURE = set(CP.get_global_param_string("incompressible_list_pure").split(","))
SOLUTION = set(CP.get_global_param_string("incompressible_list_solution").split(","))


def main():
    if not JSON_DIR:
        raise SystemExit(
            "set COOLPROP_INCOMP_JSON to <CoolProp a3c74302>/dev/incompressible_liquids/json "
            "(for Tbase, xbase and TminPsat, which CoolProp does not expose)"
        )
    names = sorted(PURE | SOLUTION)
    doc = {
        "coolprop": CoolProp.__version__ + " " + CoolProp.__gitrevision__,
        "keys": PT_KEYS,
        "fluids": [fluid_table(n) for n in names],
    }
    out = os.path.join(HERE, "..", "crates", "heos", "tests", "reference_incomp", "incomp.json.gz")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    text = json.dumps(doc, sort_keys=True, separators=(",", ":")).encode()
    with open(out, "wb") as fp:
        with gzip.GzipFile(filename="", mode="wb", fileobj=fp, mtime=0, compresslevel=9) as gz:
            gz.write(text)
    print("%d fluids, %d bytes raw -> %s" % (len(names), len(text), out))


if __name__ == "__main__":
    main()
