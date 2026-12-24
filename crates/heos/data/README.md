# `fluids.bin`: embedded CoolProp fluid data

`fluids.bin` holds the equation-of-state, ancillary, superancillary, transport
and melting-line data of the 124 pure and pseudo-pure fluids that
`openflume-heos` supports. It is embedded in the crate with `include_bytes!`
(`src/data.rs`), so the crate needs no files at run time.

| | |
| --- | --- |
| Size | 3,220,239 bytes raw (3.22 MB); 2,439,714 bytes with `gzip -9n` (2.44 MB) |
| SHA-256 | `702aaae339c49cc7400660fa5f13e97eab325cf6423ef97d117c3114587b4246` |
| Fluids | 124 (the `dev/fluids/*.json` files of CoolProp) |
| Packer | `tools/typescript-reference/overlay/scripts/rust-port/heos-pack-fluids.mjs` |
| Decoder | `src/data.rs` |

## Provenance and license

The data is CoolProp's `dev/fluids/*.json` at CoolProp commit
[`a3c74302`](https://github.com/CoolProp/CoolProp/tree/a3c743026521ff557f8c2e85701c726898b00e0b)
(7.2.1dev, 2025-11-10), the revision this crate implements. It was the head
of CoolProp's `master` when `coolprop-wasm` 6.6.0 was published (2026-01-02;
there are no `master` commits in between). That build of `coolprop-wasm`
generated the reference tables in `tests/reference/`, and reports itself as
`7.2.1dev 45cb09d9`, the npm package's `gitHead`. That commit is not in
CoolProp's public history. The reference tables agree with this crate to the
tolerances in `tests/common/mod.rs`, which is the evidence that the two builds
use the same data.

The decoded blob was compared with `a3c74302`'s JSON for Nitrogen, Water,
R134a and SES36. Every number agrees exactly or to within 2 ulp; the ulp-level
differences are the rapidjson parse described below. CoolProp's current `master` differs in thousands of
values. The packer drops documentation-only keys (`BibTeX`, `_note`,
`description`, `max_abs_error_units`, …) that the solver never reads.

`NitrousOxide.json` has no `TRANSPORT` block. The nitrous oxide viscosity
and conductivity models (NISTIR 8209, doi:10.6028/NIST.IR.8209) are
defined in `src/transport.rs` (`TransportData::nitrous_oxide`) and are not
part of this file, whose bytes and SHA-256 stay CoolProp's.

CoolProp and its fluid files are MIT licensed. Copyright (c) 2012-2018 Ian H.
Bell and other CoolProp developers; the full notice is in
[`../LICENSE-CoolProp`](../LICENSE-CoolProp).

## Format

All integers are little-endian. The format is kept trivial so that the
decoder stays small:

```
magic      "OFHEOS01"                         8 bytes
keys       u32 count, then count × (varint len, UTF-8)
fluids     u32 count, then count × (varint len, UTF-8 name, u32 offset, u32 length)
blobs      one encoded value per fluid, at base + offset
           (base = first byte after the fluid table)

value      0 null | 1 false | 2 true
           3 f64 (8 bytes)
           4 string (varint len, UTF-8)
           5 array  (varint n, n × value)
           6 object (varint n, n × (varint key index, value))
           7 f64 array (varint n, n × f64)
```

`varint` is unsigned LEB128 (7 bits per byte, low bits first). Object keys
are indices into the shared key table.

### Bit-exact numbers

The stored doubles are the values CoolProp holds in memory, not the
correctly rounded values of the JSON text. CoolProp's build re-serializes
each file with Python's `json` module and then parses it with rapidjson's
default, normal-precision `strtod`, which is not always correctly rounded.
The packer reproduces that chain, so the coefficients match CoolProp's to
the last bit. Without it, results would differ from CoolProp at the
1e-16 level. See the header of `heos-pack-fluids.mjs` for the details.

## Regenerating

The packer needs Node.js and a CoolProp checkout at `a3c74302`:

```sh
git clone https://github.com/CoolProp/CoolProp && git -C CoolProp checkout a3c74302
node tools/typescript-reference/overlay/scripts/rust-port/heos-pack-fluids.mjs \
    CoolProp/dev/fluids crates/heos/data/fluids.bin
```

The output is deterministic, so rerunning it must reproduce the SHA-256
above. Changing the CoolProp revision changes the physics: regenerate the
reference tables (`heos-reference.mjs`, `heos-critical-edge.mjs`,
`heos-native-spot.sh`, `heos-near-critical.py`) with the matching CoolProp
build, rerun `cargo test -p openflume-heos --features scientific`, and record
the revision here, in `src/lib.rs` and in
`docs/dev/verification-record.md`.

# `incomp.bin`: embedded CoolProp incompressible liquids

`incomp.bin` holds CoolProp's whole incompressible library (the `INCOMP`
backend): 126 fluids, 74 pure heat-transfer fluids and 52 binary solutions
(39 mass-based, 13 volume-based). It is embedded with `include_bytes!`
(`src/incomp/data.rs`) and evaluated by `src/incomp/`.

| | |
| --- | --- |
| Size | 66,589 bytes raw (67 kB); 40,283 bytes with `gzip -9n` |
| SHA-256 | `130d310e4a63cfa83e35dd65824d1ab8cc9e80e1687e01c4e40b6a9e91402125` |
| Fluids | 126 (CoolProp's `dev/incompressible_liquids/json/*.json`) |
| Packer | `tools/heos-incomp-pack.py` (Python standard library only) |
| Decoder | `src/incomp/data.rs` |

## Provenance and license

The data are CoolProp's `dev/incompressible_liquids/json/*.json` at commit
[`a3c74302`](https://github.com/CoolProp/CoolProp/tree/a3c743026521ff557f8c2e85701c726898b00e0b),
the revision the rest of the crate follows. The INCOMP sources and data are
identical at the `v7.2.0` tag (`git diff --stat v7.2.0 a3c74302` over
`src/Backends/Incompressible`, `src/PolyMath.cpp`, `src/Solvers.cpp`,
`include/{IncompressibleFluid,PolyMath,Solvers,MatrixMath}.h`,
`src/CoolProp.cpp`, `dev/generate_headers.py` and
`dev/incompressible_liquids/json` is empty), so the CoolProp 7.2.0 Python
wheel (gitrevision `98b3523d`) generates the reference table
`tests/reference_incomp/incomp.json.gz` (`tools/heos-incomp-reference.py`).
CoolProp 8.x is not a valid reference: it refits most coefficients (e.g.
AEG density `coeffs[3][0]` −3.72545e-09 → −3.725179e-09), adds Chebyshev
forms (`density_cheb`, `specific_heat_cheb`), drops placeholder fits
(Acetone, Air, DSF, Ethanol saturation pressure, ExampleDigital freezing
curve, …), adds a fluid (LBE) and rewrites the backend.

The incompressible data are part of CoolProp and covered by the same MIT
notice in [`../LICENSE-CoolProp`](../LICENSE-CoolProp).

The packer keeps what `IncompressibleBackend` evaluates: name,
description, reference, the limits (`Tmin`, `Tmax`, `xmin`, `xmax`,
`TminPsat`), the expansion point (`Tbase`, `xbase`), the composition basis
and the six correlations (density, specific heat, viscosity, conductivity,
saturation pressure, freezing temperature). It drops `mass2input`,
`volume2input` and `mole2input` (CoolProp never evaluates them) and fit
statistics. Numbers are reproduced bit-exactly through CoolProp's
`json.dumps` + rapidjson normal-precision parse (37 of the 8,211 floats
differ by an ulp from a correctly rounded parse); the format is in the
packer's header.

## Verification

`cargo test -p openflume-heos --features scientific --test incomp_reference`
compares every fluid on 10,053 valid (p, T, x) states (3 pressures, 11–14
temperatures, 6 concentrations per solution including the limits and
`xbase`) plus round trips, freezing and saturation curves and 5,969
rejected states. Worst relative deviation from CoolProp 7.2.0: density
2.4e-16, cp 3.9e-16, conductivity 2.7e-16, viscosity 5.4e-15, enthalpy
4.6e-15, internal energy 4.7e-15, (∂ρ/∂T)_p 3.6e-14, (∂h/∂p)_T 9.4e-15,
freezing temperature 2.4e-16, saturation pressure 1.9e-15, T(p,h) 1.4e-15
(tolerance 1e-12); entropy 5.4e-12 and T(p,s) 1.8e-12 (tolerance 1e-11:
CoolProp's centered entropy integral is ill-conditioned; against 60-digit
arithmetic CoolProp and this crate are both off by about 1e-12, see
`tests/incomp_reference.rs`). Native CoolProp uses the platform libm and
FMA contraction; this crate uses `libm` (`src/incomp/math.rs`), so
last-ulp differences are expected.

## Regenerating

```sh
git clone https://github.com/CoolProp/CoolProp && git -C CoolProp checkout a3c74302
python3 tools/heos-incomp-pack.py CoolProp/dev/incompressible_liquids/json crates/heos/data/incomp.bin
COOLPROP_INCOMP_JSON=CoolProp/dev/incompressible_liquids/json \
    uv run --no-project --python 3.12 --with CoolProp==7.2.0 tools/heos-incomp-reference.py
```

Both outputs are deterministic.
