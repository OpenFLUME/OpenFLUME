# Real-fluid performance

Real-fluid solves spend their time in property flashes and in the Newton
solver around them. The numbers below are for the Rust implementation.

## Property backend

`RealFluid` (`openflume_core::fluids`, `params.backend = "heos"`) wraps
`openflume-heos`, a pure-Rust implementation of CoolProp's HEOS backend (see
[Fluid catalog](fluid-catalogue.md)). Its structure:

- The default Jacobian is the hybrid one (analytic derivatives per node per
  build, finite-difference patches only on non-differentiable pieces); the
  residual is written once, generic over `Scalar` (`f64` or dual number), so there is no
  separate dual copy to keep in step.
- Exact-key value caches are bounded (`PROPERTY_CACHE_CAPACITY` = 8192 entries in each of
  the `(P, h)`, saturation, saturation-slope and surface-tension caches; the first three are split
  into 16 shards), per `RealFluid` instance, with the fused `(P, h)` entry
  serving state, internal energy and derivatives together. An eviction only
  forces a bit-identical recomputation.
- A flash checks a `HeosState` out of a pool (a state carries nothing from one
  `update` to the next; verified bitwise), so flashes never run under a lock and
  threads sharing one `RealFluid` scale.
- A failed flash maps to a non-finite value, and the `PropsSI`-style
  `is_finite` fallbacks (limits, compressed-liquid floor, inverses, surface
  tension) take over.

## Property throughput

Apple M4 Max, release build, one thread, measured with `cargo run --release -p
openflume-heos --example bench_flash` and `cargo run --release -p
openflume-core --example bench_real_fluid`. Absolute numbers are
machine-dependent.

| Operation (Nitrogen, 1 MPa) | Rust |
| --- | --- |
| `HmassP` flash, liquid | 12.1 µs per flash |
| `HmassP` flash, vapor | 12.7 µs per flash |
| `HmassP` flash, two-phase | 1.2 µs per flash |
| `RealFluid::state_ph`, cache miss, liquid / vapor | 13.1 µs / 13.8 µs |
| `RealFluid::state_ph`, cache hit | about 0.02 µs |
| Shared-instance scaling, miss path (calls/s total) | 72 k (1 thread), 142 k (2), 278 k (4), 490 k (8) |

## Whole solves against 0.4.1

Wall time of the solve on the same configurations, release build, one core,
measured in the golden comparison of the two solvers
([verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md#1-verification-tiers)).
The 0.4.1 time excludes its WebAssembly initialization.

| Example | 0.5.0 | 0.4.1 |
| --- | --- | --- |
| `nitrous-oxide-cavitating-venturi` (transient, 9 nodes) | 10.2 ms | 31.8 ms |
| `extension-cryo-tank-vent-control-transient` | 28.2 ms | 69.2 ms |
| `cryogenic-line-chilldown-two-phase` | 167.8 ms | 451.1 ms |
| `chilldown2p-default` | 201.5 ms | 436.0 ms |
| `lh2-tank-no-vent-fill` | 229.0 ms | 500.7 ms |
| `cryogenic-line-cooldown` | 2.68 s | 16.7 s |

Across all shipped examples 0.5.0 is 1.6× to 109× faster than 0.4.1 (median
about 3.9×). To profile a transient model, run `cargo run --release -p
openflume-validation --example transient_perf -- model.fn`. It prints the
per-step timing and exact attribution counters (`openflume_core::perf`:
residual evaluations, Jacobian builds, dense solves, custom-h evaluations,
property calls).

## Tabular backend

The default backend is `params.backend = "tabular"`
(`TabularRealFluid`) answers `(P, h)` states from lazily built bicubic tables
over HEOS ([tabular backend](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/tabular-backend.md):
0.3–1.1 µs per state with its partials, 20–35× below a flash). The tables are built tile by tile on first
touch (5–25 ms per tile), so the first solve of a fluid in a process pays for
the tiles around its states. Shipped real-fluid examples, release CLI on an
Apple M-series machine, best of 5: "cold" is one `openflume solve` process per
run (table builds included), "warm" a repeat solve in the same process (tables
built):

| Example (fluid) | HEOS cold | tabular cold | tiles built (MB) | share of cold tabular spent building | HEOS warm | tabular warm |
| --- | --- | --- | --- | --- | --- | --- |
| spacecraft radiator (Ammonia, steady) | 11 ms | 69 ms | 5 (0.3) | 98 % | 4 ms | 1 ms |
| cryo tank vent control (Nitrogen) | 26 ms | 200 ms | 16 (0.8) | 99 % | 18 ms | 2 ms |
| LH2 tank no-vent fill (ParaHydrogen) | 179 ms | 268 ms | 19 (0.9) | 40 % | 170 ms | 156 ms |
| cryogenic line cool-down (Hydrogen) | 2.59 s | 1.69 s | 57 (2.8) | 23 % | 2.60 s | 1.31 s |

A single short solve is slower cold, because the tables cost more than the
flashes they save. Long solves and every repeat solve (sweeps, the editor's
re-runs, Python loops) are faster, up to 9× here. The LH2 fill time is
dominated by its register and logic machinery. The tables are process-wide
(`TabularFluid::shared`), so every model and sweep worker of a process shares
them. `--backend heos` gives the HEOS timings.

## Real-fluid isentropes

Nozzles, injectors, turbines and compressors on a real fluid flash along the
isentrope with `(P, s)` inputs. The tables do not serve those, so HEOS
answers each one. The Newton kernel keeps each isentrope law's last values
by the exact bits of its inputs, so a Jacobian column that leaves a law's
inputs alone does not re-run it, and the nozzle and turbomachine laws carry
analytic partials. The single-spool gas turbine with Air on the EOS
(`crates/core/tests/fixtures/real-air-single-spool-gas-turbine.fn`) takes 78
Newton iterations over six network solves and about 4,800 `(P, s)` flashes:
0.17 s on HEOS, 0.6 s on cold tables and 0.15 s on warm ones (release CLI,
Apple M-series).

## Derivative accuracy

The `property_derivatives` and `analytic_jacobian` scientific-tier test
targets (`cargo test -p openflume-core --features scientific`) check the
analytic partials against finite differences of `state_ph`. The momentum-row
∂/∂h entry uses a frozen-μ convention; see
[solver convergence](solver-convergence.md#_4-limitations).
