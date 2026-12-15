# `tabular` — lazily built bicubic tables over HEOS

Design, fallback rules, measured accuracy and cost:
[`docs/dev/tabular-backend.md`](../../../../docs/dev/tabular-backend.md).

| file | contents |
| --- | --- |
| `mod.rs` | `TabularFluid` (strips, regions, lookups for HmassP / PT / PQ / QT / PU, statistics), `TabularConfig`, `FallbackReason` |
| `state.rs` | `TabularState`: `HeosState`-shaped state, HEOS fallback, direct EOS evaluation of untabulated properties |
| `region.rs` | 2-D region in (ln p, stretched h): tiles, node data, cross partials, cell-centre check, chain rule to (p, h) |
| `line.rs` | 1-D Hermite curves in ln p: saturation curve, bounding isotherms |
| `sample.rs` | every HEOS evaluation the tables are built from (pure functions of the node coordinates) |
| `hermite.rs` | Hermite basis, bicubic evaluation, stretch maps, the pressure axis |
| `math.rs` | the only transcendental calls (`libm`, cross-platform bit-determinism) |

Rules for changes: node values must stay pure functions of grid indices
(fresh HEOS states, no guesses carried between nodes, difference formulas
chosen by global index and validity only); derivatives returned must stay the
exact derivatives of the interpolant; the scientific suite
`tests/tabular_accuracy.rs` states the accepted errors.
