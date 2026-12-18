#!/usr/bin/env python3
"""
Generator for crates/core/src/fluids/nasa_species.rs: the NASA Glenn
thermodynamic coefficients of the gas species the thermally perfect gas
model (`thermallyPerfectGas`) mixes.

Source: the thermodynamic library of NASA CEA, `data/thermo.inp` of
https://github.com/nasa/cea (Apache-2.0), documented in McBride, Zehe and
Gordon, "NASA Glenn Coefficients for Calculating Thermodynamic Properties of
Individual Species", NASA/TP-2002-211556, 2002.  Each species carries a
seven-term cp(T)/R polynomial and two integration constants per temperature
interval:

    cp/R = a1 T^-2 + a2 T^-1 + a3 + a4 T + a5 T^2 + a6 T^3 + a7 T^4
    H/RT = -a1 T^-2 + a2 ln(T)/T + a3 + a4 T/2 + a5 T^2/3 + a6 T^3/4
           + a7 T^4/5 + b1/T
    S/R  = -a1 T^-2/2 - a2 T^-1 + a3 ln(T) + a4 T + a5 T^2/2 + a6 T^3/3
           + a7 T^4/4 + b2

The generator keeps the 200-1000 K and 1000-6000 K intervals; every species
listed here has exactly those two (the 6000-20000 K interval is dropped).

Usage:

    git clone https://github.com/nasa/cea
    python3 tools/build-nasa-species.py cea/data/thermo.inp           # regenerate
    python3 tools/build-nasa-species.py cea/data/thermo.inp --check   # diff only
"""

import pathlib
import sys

SPECIES = ["N2", "O2", "Ar", "CO2", "H2O", "CO", "H2", "H", "O", "OH"]

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/core/src/fluids/nasa_species.rs"


def num(s):
    return float(s.replace("D", "E"))


def parse(lines, name):
    for i, line in enumerate(lines):
        if line[:18].strip() == name and not line.startswith("!"):
            header = line.rstrip("\n")
            rec2 = lines[i + 1]
            n_int = int(rec2[0:2])
            mw = float(rec2[52:65])
            intervals = []
            for k in range(n_int):
                r = lines[i + 2 + 3 * k]
                t_lo, t_hi = float(r[0:11]), float(r[11:22])
                c1 = lines[i + 3 + 3 * k]
                c2 = lines[i + 4 + 3 * k]
                a = [num(c1[16 * j : 16 * j + 16]) for j in range(5)]
                a += [num(c2[0:16]), num(c2[16:32])]
                b = [num(c2[48:64]), num(c2[64:80])]
                intervals.append((t_lo, t_hi, a, b))
            return header, mw, intervals
    raise SystemExit(f"species {name} not found")


def render(path):
    lines = pathlib.Path(path).read_text().splitlines()
    out = []
    out.append("//! GENERATED FILE: do not edit by hand.")
    out.append("//! Regenerate with: `python3 tools/build-nasa-species.py <cea>/data/thermo.inp`")
    out.append("//!")
    out.append("//! NASA Glenn coefficients (McBride, Zehe & Gordon, NASA/TP-2002-211556,")
    out.append("//! 2002) from the CEA thermodynamic library `data/thermo.inp`")
    out.append("//! (<https://github.com/nasa/cea>, Apache-2.0):")
    out.append("//! `cp/R = a1/T^2 + a2/T + a3 + a4 T + a5 T^2 + a6 T^3 + a7 T^4` with the")
    out.append("//! integration constants b1 (H/R) and b2 (S/R), on 200-1000 K and")
    out.append("//! 1000-6000 K.")
    out.append("")
    out.append("// Coefficients are data, not mathematical constants.")
    out.append("#![allow(clippy::approx_constant, clippy::excessive_precision)]")
    out.append("")
    out.append("use super::thermally_perfect::{NasaInterval, NasaSpecies};")
    out.append("")
    for name in SPECIES:
        header, mw, ints = parse(lines, name)
        sel = [iv for iv in ints if iv[1] <= 6000.0 + 1e-9]
        assert len(sel) == 2 and sel[0][0] == 200.0 and sel[0][1] == 1000.0 and sel[1][1] == 6000.0, name
        ident = name.upper()
        out.append(f"/// {name}: `{header[18:].strip()}`")
        out.append(f"pub const {ident}: NasaSpecies = NasaSpecies {{")
        out.append(f"    name: \"{name}\",")
        out.append(f"    molar_mass: {mw!r}e-3,")
        out.append("    intervals: [")
        for t_lo, t_hi, a, b in sel:
            out.append("        NasaInterval {")
            out.append(f"            t_min: {t_lo!r},")
            out.append(f"            t_max: {t_hi!r},")
            out.append("            a: [" + ", ".join(repr(x) for x in a) + "],")
            out.append("            b: [" + ", ".join(repr(x) for x in b) + "],")
            out.append("        },")
        out.append("    ],")
        out.append("};")
        out.append("")
    return "\n".join(out)


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    text = render(sys.argv[1])
    if "--check" in sys.argv:
        if OUT.read_text() != text:
            print(f"{OUT} differs from the generator output", file=sys.stderr)
            sys.exit(1)
        return
    OUT.write_text(text)


if __name__ == "__main__":
    main()
