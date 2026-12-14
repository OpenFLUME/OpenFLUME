#!/usr/bin/env python3
"""Pack CoolProp's incompressible-liquid data into `crates/heos/data/incomp.bin`.

Source: `dev/incompressible_liquids/json/*.json` of a CoolProp checkout
(MIT licensed).  OpenFLUME follows CoolProp commit a3c74302; the INCOMP
code and data there are identical to the v7.2.0 tag (see
crates/heos/data/README.md).

Usage (standard library only):

    git clone https://github.com/CoolProp/CoolProp && git -C CoolProp checkout a3c74302
    python3 tools/heos-incomp-pack.py CoolProp/dev/incompressible_liquids/json \\
        crates/heos/data/incomp.bin

Bit-exact numbers
-----------------
CoolProp does not read the per-fluid files.  dev/generate_headers.py loads
each with Python's `json` module and writes them into one document with
`json.dumps` (so every float becomes its Python repr, integers stay
integers); the library then parses that text with rapidjson's default,
normal-precision `strtod` (IncompressibleLibrary.cpp, `dd.Parse<0>`), which
is not always correctly rounded.  This script reproduces the chain
(`rapidjson_parse_number` is a transcription of rapidjson's `ParseNumber` +
`StrtodNormalPrecision`, the same emulation as the HEOS packer
tools/typescript-reference/overlay/scripts/rust-port/heos-pack-fluids.mjs),
so the stored doubles are the ones CoolProp evaluates.

Only what IncompressibleBackend reads is kept: name, description,
reference, the limits, the composition basis and the six property
functions.  `mass2input`/`volume2input`/`mole2input` are dropped because
CoolProp never evaluates them (`inputFromMass` etc. throw
NotImplementedError for any conversion), as are fit statistics (`NRMS`) and
the Chebyshev fits of later CoolProp versions (not present at a3c74302).

Binary format (little endian; decoder: crates/heos/src/incomp/data.rs):

    magic     "OFINCP01"
    u32       fluid count, fluids sorted by name
    per fluid
      str     name, description, reference      (varint length + UTF-8)
      u8      composition basis: 0 pure, 1 mass fraction, 2 volume fraction
      7 x f64 Tmin, Tmax, xmin, xmax, TminPsat, Tbase, xbase
      6 x fn  density, specific_heat, viscosity, conductivity,
              saturation_pressure, T_freeze
    fn        u8 kind: 0 not set, 1 polynomial, 2 exppolynomial,
                       3 exponential, 4 logexponential, 5 polyoffset
              if kind != 0: u8 rows, u8 cols, rows*cols f64 (row-major)

1-D coefficient lists (exponential, logexponential, polyoffset) are stored
as column vectors, the shape `vec_to_eigen(std::vector<double>)` gives them
in CoolProp.  The output is deterministic.
"""

import glob
import json
import os
import struct
import sys

# ---------------------------------------------------------------------------
# rapidjson ParseNumber with default flags (normal precision).
# ---------------------------------------------------------------------------
POW10 = [float("1e%d" % n) for n in range(309)]


def _fast_path(significand, exp):
    if exp < -308:
        return 0.0
    if exp >= 0:
        return significand * POW10[exp]
    return significand / POW10[-exp]


def _strtod_normal_precision(d, p):
    if p < -308:
        d = _fast_path(d, -308)
        d = _fast_path(d, p + 308)
    else:
        d = _fast_path(d, p)
    return d


def rapidjson_parse_number(s):
    pos = 0
    n = len(s)

    def peek():
        return s[pos] if pos < n else None

    def isdigit(c):
        return c is not None and "0" <= c <= "9"

    d = 0.0
    minus = peek() == "-"
    if minus:
        pos += 1
    i = 0
    i64 = 0
    use64 = False
    sig_digit = 0
    if peek() == "0":
        pos += 1
    elif isdigit(peek()):
        i = ord(s[pos]) - 48
        pos += 1
        while isdigit(peek()):
            if minus:
                if i >= 214748364 and (i != 214748364 or peek() > "8"):
                    i64 = i
                    use64 = True
                    break
            elif i >= 429496729 and (i != 429496729 or peek() > "5"):
                i64 = i
                use64 = True
                break
            i = i * 10 + (ord(s[pos]) - 48)
            pos += 1
            sig_digit += 1
    else:
        raise ValueError("bad number " + s)
    use_double = False
    if use64:
        lim = 0x0CCCCCCCCCCCCCCC if minus else 0x1999999999999999
        last = "8" if minus else "5"
        while isdigit(peek()):
            if i64 >= lim and (i64 != lim or peek() > last):
                d = float(i64)
                use_double = True
                break
            i64 = i64 * 10 + (ord(s[pos]) - 48)
            pos += 1
            sig_digit += 1
    if use_double:
        while isdigit(peek()):
            d = d * 10 + (ord(s[pos]) - 48)
            pos += 1
    exp_frac = 0
    if peek() == ".":
        pos += 1
        if not isdigit(peek()):
            raise ValueError("missing fraction " + s)
        if not use_double:
            if not use64:
                i64 = i
            while isdigit(peek()):
                if i64 > 0x1FFFFFFFFFFFFF:
                    break
                i64 = i64 * 10 + (ord(s[pos]) - 48)
                pos += 1
                exp_frac -= 1
                if i64 != 0:
                    sig_digit += 1
            d = float(i64)
            use_double = True
        while isdigit(peek()):
            if sig_digit < 17:
                d = d * 10.0 + (ord(s[pos]) - 48)
                pos += 1
                exp_frac -= 1
                if d > 0.0:
                    sig_digit += 1
            else:
                pos += 1
    exp = 0
    if peek() in ("e", "E"):
        pos += 1
        if not use_double:
            d = float(i64) if use64 else float(i)
            use_double = True
        exp_minus = False
        if peek() == "+":
            pos += 1
        elif peek() == "-":
            pos += 1
            exp_minus = True
        if not isdigit(peek()):
            raise ValueError("missing exponent " + s)
        exp = ord(s[pos]) - 48
        pos += 1
        while isdigit(peek()):
            exp = exp * 10 + (ord(s[pos]) - 48)
            pos += 1
        if exp_minus:
            exp = -exp
    if pos != n:
        raise ValueError("trailing characters in " + s)
    if use_double:
        d = _strtod_normal_precision(d, exp + exp_frac)
        return -d if minus else d
    if use64:
        return -float(i64) if minus else float(i64)
    return -float(i) if minus else float(i)


def coolprop_double(v):
    """The double CoolProp holds for a JSON number loaded by Python as `v`."""
    if isinstance(v, bool):
        raise TypeError("boolean where a number was expected")
    text = json.dumps(v)  # exactly what generate_headers.py writes
    return rapidjson_parse_number(text)


# ---------------------------------------------------------------------------
# Fluid records (IncompressibleLibrary.cpp, JSONIncompressibleLibrary::add_one)
# ---------------------------------------------------------------------------
KINDS = {
    "polynomial": 1,
    "exppolynomial": 2,
    "exponential": 3,
    "logexponential": 4,
    "polyoffset": 5,
}
BASIS = {"pure": 0, "mass": 1, "volume": 2}
FUNCTIONS = [
    ("density", True),
    ("specific_heat", True),
    ("viscosity", False),
    ("conductivity", False),
    ("saturation_pressure", False),
    ("T_freeze", False),
]


def parse_value(obj, key, vital, default):
    if key in obj:
        return coolprop_double(obj[key])
    if vital:
        raise ValueError("missing vital value " + key)
    return default


def parse_function(obj, key, vital):
    """`parse_coefficients`: unknown types are NOT_SET unless vital."""
    if key not in obj:
        if vital:
            raise ValueError("missing vital function " + key)
        return (0, 0, 0, [])
    f = obj[key]
    kind = KINDS.get(f["type"])
    if kind is None:
        if vital:
            raise ValueError("unknown type for vital function " + key)
        return (0, 0, 0, [])
    c = f["coeffs"]
    if kind in (1, 2):  # get_double_array2D -> vec_to_eigen(2D)
        rows = [[coolprop_double(v) for v in r] for r in c]
        ncols = {len(r) for r in rows}
        if len(ncols) != 1:
            # vec_to_eigen would read past ragged rows; none exist at a3c74302.
            raise ValueError("ragged coefficient matrix for " + key)
        r, cc = len(rows), ncols.pop()
        flat = [v for row in rows for v in row]
    else:  # get_double_array -> column vector
        flat = [coolprop_double(v) for v in c]
        r, cc = len(flat), 1
    if not (0 < r < 256 and 0 < cc < 256):
        raise ValueError("bad coefficient shape for " + key)
    return (kind, r, cc, flat)


def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def string(s):
    b = s.encode("utf-8")
    return varint(len(b)) + b


def pack(src_dir):
    fluids = []
    for path in glob.glob(os.path.join(src_dir, "*.json")):
        with open(path, "r") as fp:
            fluids.append(json.load(fp))
    fluids.sort(key=lambda f: f["name"])
    out = bytearray(b"OFINCP01")
    out += struct.pack("<I", len(fluids))
    for f in fluids:
        out += string(f["name"]) + string(f["description"]) + string(f["reference"])
        if f["xid"] not in BASIS:
            raise ValueError("unsupported composition basis %r" % f["xid"])
        out.append(BASIS[f["xid"]])
        for key, vital, default in (
            ("Tmin", True, 0.0),
            ("Tmax", True, 0.0),
            ("xmin", False, 0.0),
            ("xmax", False, 1.0),
            ("TminPsat", False, 0.0),
            ("Tbase", False, 0.0),
            ("xbase", False, 0.0),
        ):
            out += struct.pack("<d", parse_value(f, key, vital, default))
        for key, vital in FUNCTIONS:
            kind, r, c, flat = parse_function(f, key, vital)
            out.append(kind)
            if kind:
                out += bytes([r, c])
                out += struct.pack("<%dd" % len(flat), *flat)
    return bytes(out), len(fluids)


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit("usage: heos-incomp-pack.py <CoolProp>/dev/incompressible_liquids/json [out]")
    here = os.path.dirname(os.path.abspath(__file__))
    out_path = (
        sys.argv[2]
        if len(sys.argv) == 3
        else os.path.join(here, "..", "crates", "heos", "data", "incomp.bin")
    )
    blob, n = pack(sys.argv[1])
    with open(out_path, "wb") as fp:
        fp.write(blob)
    print("%d fluids, %d bytes -> %s" % (n, len(blob), out_path))


if __name__ == "__main__":
    main()
