# `fluids.bin` — embedded CoolProp fluid data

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

## Provenance and licence

The data is CoolProp's `dev/fluids/*.json` at CoolProp commit
[`a3c74302`](https://github.com/CoolProp/CoolProp/tree/a3c743026521ff557f8c2e85701c726898b00e0b)
(7.2.1dev, 2025-11-10), the source the port follows. It was the head of
CoolProp's `master` when `coolprop-wasm` 6.6.0 was published (2026-01-02;
there are no `master` commits in between). That build of `coolprop-wasm`
generated the reference tables in `tests/reference/`, and reports itself as
`7.2.1dev 45cb09d9`, which is the npm package's `gitHead`. That commit is not
in CoolProp's public history. The reference tables agree with the port to
the tolerances in `tests/common/mod.rs`, which is the evidence that the two
builds use the same data.

Checked on 2026-12-14 by decoding the blob and comparing it with
`a3c74302`'s JSON for Nitrogen, Water, R134a and SES36. Every number agrees
exactly or to within 2 ulp; the ulp-level differences are the rapidjson
parse described below. CoolProp's current `master` differs in thousands of
values. The packer drops documentation-only keys (`BibTeX`, `_note`,
`description`, `max_abs_error_units`, …) that the solver never reads.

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
correctly rounded values of the JSON text. CoolProp's build re-serialises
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
the revision here, in `src/lib.rs` and in `docs/architecture.md`.
