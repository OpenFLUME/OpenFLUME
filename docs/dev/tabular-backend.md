# Tabular real-fluid backend (`openflume_heos::tabular`)

The default real-fluid backend. Core reaches it as
`PropertyBackend::Tabular` / `TabularRealFluid` through the `EosState` /
`EosSource` traits (below, and [fluid-model-api.md](fluid-model-api.md)).
`params.backend = "heos"` selects HEOS. The goldens check HEOS against the
0.4.1 results, and `crates/core/tests/tabular_vs_heos.rs` checks the tabular
backend against HEOS on every shipped example and golden builder that uses a
real fluid ([verification record](verification-record.md)).

## Why

Every Newton iterate of a real-fluid solve runs full Helmholtz flashes
(mostly HmassP, 4–40 µs each) per node, and core's property caches are keyed
on exact doubles, so they rarely hit inside an iteration.  Interpolated
tables answer the same (p, h) state with its partials in 0.3–1.1 µs.

## API for core

Core's real-fluid model is `EosFluid<S: EosState>` (`RealFluid =
EosFluid<HeosState>`, `crates/core/src/fluids/real_fluid/eos_state.rs`).
`TabularState` and `TabularFluid` have exactly the method set — names,
signatures, `HeosError` — of `HeosState` and `Fluid` that the traits
describe, so the integration is two one-to-one impls in core (each method
forwards to the inherent method of the same name):

```rust
impl EosSource for TabularFluid {           // type Error = HeosError
    fn load(name: &str) -> Result<Arc<Self>, HeosError> { TabularFluid::by_name(name) }
    // p_critical, t_critical, t_min, t_max, t_triple, melting_temperature:
    // TabularFluid's inherent methods (Fluid's values; melting_temperature
    // already returns Option<Result<f64>>).
}
impl EosState for TabularState {            // type Source = TabularFluid
    const BACKEND: PropertyBackend = PropertyBackend::Tabular;
    fn new(source: Arc<TabularFluid>) -> Self { TabularState::new(source) }
    // update, t, p, q, phase, rhomass, hmass, umass, smass, cpmass, cvmass,
    // speed_sound, viscosity, conductivity, surface_tension,
    // first_partial_deriv, first_saturation_deriv: inherent methods.
}
```

`TabularFluid::by_name` returns the process-wide shared tables
(`TabularFluid::shared`), so every `EosFluid<TabularState>` of a fluid uses
one lazily built table set.  `tests/tabular_smoke.rs` type-checks a mirror
of both traits against `HeosState`/`Fluid` and `TabularState`/
`TabularFluid` with identical forwarding impls, and runs a generic
flash-and-read on both.  `TabularState` also has HEOS's remaining getters
(`rhomolar`, `hmolar`, `smolar`, `umolar`, `gibbsmolar`, `cpmolar`,
`cvmolar`, `cp0mass`, `tau`, `delta`, `second_partial_deriv`,
`saturated_*_rhomolar`, `helmholtz_derivatives`, `melting_*`, `fluid`).

Diagnostics: `TabularFluid::stats()` (hits, fallbacks per `FallbackReason`,
tiles built / total, bytes, cell-check rejections), `reset_counters()`,
`TabularState::last_fallback()` / `is_tabular()`.

## Design

### Strips in pressure

| strip | range | regions (in h) |
|---|---|---|
| sub-triple | `p_t·10⁻³ … 0.9999·p_t` | vapor: `T_lower,gas` … `T_max` |
| saturation | `p_t … p_s = 0.95·p_sat,max` | liquid: `T_lower(p)` … bubble line; vapor: dew line … `T_max` |
| near-critical | `p_s … p_c2 = 1.05·p_c` | low: `T_lower(p)` … `h_bl`; **band (HEOS)**; high: `h_bh` … `T_max` |
| refined | `p_c2 … p_c3 = 6·p_c` | low, band tabulated on a fine grid (`Δln p = 0.008`, 256 nodes), high |
| supercritical | `p_c3 … p_max`, pieces ≤ 10× in p | dense fluid: `T_lower(p)` … `3·T_lower(p)`; gas: … `T_max` |

`T_lower(p)` is the bound HEOS's HmassP flash uses (melting line above its
minimum pressure, else `T_min`).  Strips are cut 1e-9 short of every
melting-line segment end (slope discontinuities of `T_lower`; Water's ice
V/VI junction even jumps by 0.8 K).  The band `[h_bl, h_bh]` is the dome's
enthalpy range on `[p_s, p_sat,max]` (sampled) widened by 25 % of the latent
heat at `p_s` on each side.

### Coordinates and interpolation

- `x = ln p` on a per-strip axis stretched (`expm1` map) towards the
  critical end of the saturation strip and the low end of the refined strip.
- `ξ = (h − h_lo(p)) / (h_hi(p) − h_lo(p))`, `η = g⁻¹(ξ)` uniform.  `g`
  composes an exponential map of strength `ln(T_hi/T_lo)` of the region
  (nodes uniform in ln T when h is roughly linear in T) with, for
  liquid-side regions, a two-sided tanh map (dense at the cold end and at
  the bubble line).  Node counts follow the region's ln T span (`Δln T ≈
  0.02`, minimum 64–128).
- Bounds are 1-D cubic Hermite curves in the axis coordinate: the
  saturation curve (bubble/dew line) and isotherms `h(p, T)`; the dome is a
  region *boundary*, so no bicubic cell straddles it, and the nodes on that
  edge are the saturated states themselves.
- Per node and property `F = ln f` for f ∈ {T, ρ, cp, μ, k}: `F`, `F_x`,
  `F_η` from HEOS's analytic `first_partial_deriv` (transport: central
  differences in (T, ρ) chained with analytic ∂T, ∂ρ), `F_xη` from
  second-order differences of neighbors' first partials (one-node halo).
  Bicubic Hermite, C1.
- Derivatives returned are the exact derivatives of the interpolant through
  the coordinate map (including the bound curves' slopes): verified against
  central differences of the interpolant to ≤ 5e-8 of the log-sensitivity
  scale.
- u = h − p/ρ (EOS identity) so u and its partials are consistent with ρ.
  Not tabulated (s, cv, w, Helmholtz derivatives, other partials): HEOS's EOS
  evaluated directly at the table's (T, ρ) — no flash, same expression.

### Saturation and two-phase

A Hermite curve in the axis coordinate (4 knots per 2-D column) carries
T_l, T_v, h, ρ, s, cp, μ, k of both saturated states exactly as HEOS reports
them after a PQ flash (knot slopes: second-order differences, δ = 1e-5 in
ln p).  Two-phase (p, h): `q = (h − h_l)/(h_v − h_l)` with HEOS's
`[−1e-9, 1 + 1e-9]` window; T, ρ, h, s, u mixed as HEOS mixes SatL/SatV
(pseudo-pure T = q·T_v + (1−q)·T_l).  cp, cv, μ, k inside the dome: HEOS's
value at the bulk (T, ρ), as HEOS does (Q = 0 / 1: the curve).
`first_saturation_deriv` at Q = 0 / 1 returns the curve's exact slopes, so it
is consistent with the PQ values.  PQ / QT (Newton on T_sat(ln p) from HEOS's
superancillary/ancillary guess) / PT / PU (safeguarded Newton along the
isobar through the table) are served from the same tables.

### Fallback rules (HEOS answers, counted per reason)

- `CriticalBand`: `p_s ≤ p ≤ p_c2` and `h_bl < h < h_bh`; saturation inputs
  (PQ, QT) above `p_s`.
- `OutOfRange`: outside the strips, below `T_lower(p)` or above `T_max`
  (HEOS's flashes extrapolate to 1.5·T_max); PT below the triple pressure
  (HEOS's PT flash refuses those for fluids whose melting line starts at the
  triple point, and the table must not answer where HEOS raises);
  `(0.9999·p_t, p_t)` and 2e-9-wide gaps at melting-line breaks.
- `InvalidCell`: a node HEOS could not compute (e.g. the degenerate liquid
  column at the triple point), or a cell rejected by the **cell-center
  check**: when a tile is built each cell's interpolant is compared with a
  HEOS flash at its center; T, ρ, cp deviating by more than 5e-7 reject the
  cell, μ / k by more than 1e-6 drop them from the cell (evaluated directly
  instead).  This catches model discontinuities and cusps the data cannot
  represent (HEOS's helium viscosity switches formula at 100 K; the
  Olchowy–Sengers enhancement switches off with a cusp).
- `PhaseBoundary`: PT within 4e-6 (in ln p) of the saturation curve (HEOS
  decides, and rejects states on it); pseudo-pure (p, h)/(p, u) within 1 %
  of a latent heat of either line (HEOS classifies pseudo-pure states with
  its h ancillaries first; measured disagreement 9e-4 for Air).
- `UnsupportedInput`: input pairs other than HmassP, HmolarP, PT, PQ, QT,
  PUmass, PUmolar.

Each fallback uses a fresh `HeosState` (results independent of history; see
findings).

### Lazy, deterministic, thread-safe

Nothing is embedded in the binary.  `TabularFluid::new` computes only the
strip geometry and the band (a few dozen saturation states, ~1 ms); tables
are built in tiles of 16 × 16 cells (curves: 32 knots) behind `OnceLock`s on
first touch.  Every node is computed on fresh HEOS states from its grid
indices alone, and difference formulas depend only on global indices and
node validity, so values are bit-identical regardless of build order or
thread (tested).  Transcendentals go through `openflume_heos::math`
(bit-identical across platforms).  `TabularFluid: Send + Sync`; `TabularState` is per
thread, like `HeosState`.

## Measurements (Apple M-series, native release build, commit 5fe8cfa)

Accuracy, `tests/tabular_accuracy.rs` (`--features scientific`), relative errors vs HEOS on ~1400 stratified single-phase states per fluid (plus
near-dome, band-edge, PQ/QT, PT/PU samples).  sat/2ph: saturation T, p, ρ,
h, s and in-dome T, q, v/(v_v − v_l).  d/self: partials vs central
differences of the interpolant; d/HEOS: partials vs HEOS partials (both in
log-sensitivity units ∂X/∂p·p/X, ∂X/∂h·cp·T/X).  Fallback: share of the
sampled in-domain single-phase states answered by HEOS.

| fluid | T max / p99 | ρ max / p99 | cp max / p99 | μ max / p99 | k max / p99 | sat/2ph max | d/self max | d/HEOS p99 | PT/PU h max | fallback |
|---|---|---|---|---|---|---|---|---|---|---|
| Nitrogen | 7.6e-09 / 4.7e-09 | 6.4e-09 / 2.5e-09 | 1.9e-07 / 4.5e-08 | 1.7e-08 / 9.5e-09 | 1.1e-06 / 7.9e-08 | 1.6e-10 | 2.5e-08 | 1.3e-05 | 6.9e-09 | 0.6 % |
| Water | 8.7e-08 / 7.9e-09 | 2.0e-07 / 5.8e-09 | 5.2e-07 / 1.0e-07 | 3.3e-07 / 3.6e-08 | 9.5e-07 / 1.1e-07 | 6.3e-12 | 3.5e-08 | 1.6e-05 | 1.4e-08 | 2.7 % |
| ParaHydrogen | 8.4e-09 / 4.7e-09 | 8.2e-09 / 3.1e-09 | 2.0e-07 / 3.1e-08 | 2.8e-08 / 1.0e-08 | 8.9e-07 / 1.6e-08 | 1.1e-10 | 3.9e-08 | 1.3e-05 | 6.1e-09 | 0.0 % |
| Hydrogen | 1.8e-08 / 4.8e-09 | 4.8e-09 / 2.3e-09 | 8.1e-08 / 3.2e-08 | 3.4e-08 / 9.9e-09 | 2.4e-07 / 2.1e-08 | 2.0e-10 | 4.7e-08 | 8.1e-06 | 8.8e-09 | 0.2 % |
| NitrousOxide | 5.0e-09 / 3.5e-09 | 7.3e-09 / 5.7e-09 | 5.8e-07 / 5.8e-08 | 2.5e-08 / 1.3e-08 | 4.2e-07 / 4.1e-08 | 4.6e-11 | 3.0e-08 | 2.4e-05 | 5.0e-09 | 0.3 % |
| CarbonDioxide | 2.1e-08 / 5.1e-09 | 2.2e-08 / 6.6e-09 | 3.3e-07 / 1.2e-07 | 2.6e-08 / 1.3e-08 | 9.9e-07 / 7.9e-08 | 1.2e-10 | 2.3e-08 | 2.7e-05 | 9.2e-09 | 1.8 % |
| Oxygen | 1.0e-08 / 7.0e-09 | 1.1e-08 / 3.5e-09 | 2.3e-07 / 4.1e-08 | 3.3e-08 / 2.1e-08 | 8.2e-07 / 3.9e-08 | 1.0e-10 | 2.6e-08 | 7.0e-06 | 1.0e-08 | 2.0 % |
| Helium | 5.9e-08 / 2.0e-08 | 5.2e-09 / 2.7e-09 | 5.6e-07 / 2.8e-07 | 2.8e-07 / 1.6e-08 | 5.4e-07 / 3.5e-08 | 9.2e-10 | 4.2e-08 | 3.8e-05 | 4.7e-08 | 0.9 % |
| Methane | 2.1e-08 / 5.7e-09 | 2.2e-08 / 5.0e-09 | 4.4e-07 / 6.7e-08 | 7.4e-08 / 1.0e-08 | 1.1e-06 / 2.2e-07 | 7.2e-11 | 2.9e-08 | 8.6e-06 | 7.7e-09 | 2.1 % |
| R21 | 2.1e-08 / 1.3e-08 | 1.2e-08 / 4.5e-09 | 4.1e-07 / 1.9e-07 | no model | no model | 1.1e-11 | 2.9e-08 | 4.3e-05 | 1.4e-08 | 2.7 % |
| Ammonia | 6.7e-09 / 5.0e-09 | 1.0e-08 / 3.0e-09 | 5.6e-07 / 4.3e-08 | 1.9e-08 / 1.1e-08 | 3.1e-07 / 4.8e-08 | 2.9e-11 | 5.1e-08 | 4.2e-06 | 6.7e-09 | 2.8 % |
| Air | 8.2e-09 / 5.7e-09 | 6.7e-09 / 2.7e-09 | 3.9e-07 / 3.2e-08 | 2.3e-08 / 1.8e-08 | 5.7e-07 / 4.0e-08 | 1.8e-10 | 2.3e-08 | 1.0e-05 | 6.5e-09 | 2.2 % |

NitrousOxide's μ and k are the NISTIR 8209 models `openflume-heos` adds.
796 of its cells drop μ and k at the cell-center check: the cells that
straddle the critical density or 8.41 MPa, where the model switches its
conformal state.

Phase verdicts agreed with HEOS on every near-dome sample (states
1e-12…1e-1 latent heats from the bubble/dew lines; measured band 0, bound
asserted 1e-8; Air: HEOS decides within 1 %).  PT/PU → h: |Δh|/(cp·T).
Results bit-identical across build order and threads for all fluids.

Cost, `cargo run --release -p openflume-heos --example tabular_bench --
--build-all` (2000 states spread over the whole domain, 20 % two-phase;
per state: HmassP update + T, ρ, cp, u, μ, k + six (p, h) partials):

| fluid | HEOS µs | tabular warm µs | speedup | tabular cold µs (first pass, builds 260–460 tiles) | full table set: build s / MB |
|---|---|---|---|---|---|
| Nitrogen | 13.6 | 0.56 | 24× | 1950 | 13.0 / 43 |
| Water | 23.7 | 1.11 | 21× | 5530 | 24.5 / 41 |
| ParaHydrogen | 7.1 | 0.36 | 20× | 1080 | 7.3 / 49 |
| Hydrogen | 7.0 | 0.35 | 20× | 1000 | 6.8 / 50 |
| NitrousOxide | 8.8 | 0.81 | 11× | 2200 | 9.6 / 26 |
| CarbonDioxide | 25.3 | 0.71 | 35× | 2900 | 15.6 / 29 |
| Oxygen | 10.0 | 0.43 | 23× | 2180 | 10.5 / 48 |
| Helium | 9.1 | 0.36 | 25× | 1220 | 10.0 / 68 |
| Methane | 12.7 | 0.42 | 30× | 2020 | 9.2 / 35 |
| R21 | 9.0 | 0.39 | 23× | 1070 | 5.4 / 36 |
| Ammonia | 13.7 | 0.38 | 37× | 2310 | 10.9 / 36 |
| Air | 10.0 | 0.51 | 20× | 1430 | 8.3 / 46 |

Fallbacks in the bench: 0–0.9 % of calls (InvalidCell; Air: PhaseBoundary).
NitrousOxide's row includes its NISTIR 8209 transport: an ECS evaluation
solves the conformal state of nitrogen, and the cells that drop μ and k
evaluate it at every call.

A tile (≈ 46 kB) costs 5–25 ms to build (≈ 360 node flashes with
derivatives and transport differences, plus 256 cell-center checks).  A
solve touches the tiles around its operating states only — typically tens,
i.e. 0.1–1 s and 1–3 MB per fluid natively.  wasm32 estimate: memory
identical (f64 data), build time ~1.5–2.5× native (scalar float code in a
wasm JIT), so 0.2–2.5 s per fluid for a typical solve and 5–60 s for a
complete table set (never needed in normal use).

## Known limitations

- Accuracy is stated outside the critical band and away from HEOS model
  singularities.  Conductivity: HEOS's k has cusps and singular lines the
  C1 interpolant cannot follow — Olchowy–Sengers enhancement switch-off,
  Ammonia's hardcoded critical term singular on the whole isotherm T =
  405.4 K (|T − Tc|^−ν at any pressure).  The cell-center check removes most
  affected cells; residual k errors up to ~4e-4 were seen on dedicated
  sweeps in cells where the cusp lies near an edge (≤ 0.1 % of states,
  asserted).
- The interpolant is C1 within a region; across region and strip
  boundaries (and at the HEOS fallback band) it is continuous only to the
  interpolation error (≤ 1e-6), not C1.  Exactly at the dome the
  derivatives jump, as in HEOS.
- Two-phase states are not tabulated beyond the saturation curve: cp, cv,
  μ, k inside the dome are HEOS's bulk-(T, ρ) values (direct EOS evaluation,
  ~1–5 µs); core uses its own mixture rules there.
- `second_partial_deriv` and partials other than ∂/∂p|h, ∂/∂h|p of T, ρ, cp,
  u are HEOS's analytic values at the table's (T, ρ), not derivatives of the
  table.
- PT inputs are solved by Newton through the (p, h) table (1–3 cells per
  call; slower than PH but far below a flash).
- Pseudo-pure fluids (Air) leave 1 % of a latent heat around the dome to
  HEOS.
- Table limits: `p_t·10⁻³ … p_max`, `T_lower(p) … T_max` (the EOS's stated
  range).  HEOS answers outside.

## Solved networks (core, `crates/core/tests/tabular_vs_heos.rs`)

Every shipped example and golden builder that uses a real fluid is solved on
both backends and compared field by field; per-case bounds and their basis are
in that file.  Summary:

- 13 of 18 cases agree to ≤ 1.4e-6 relative on every field, with identical
  iteration counts (one case −2 Newton iterations of 924).
- `lh2-tank-no-vent-fill`: 7.7e-5 in ParaHydrogen's liquid k near 23.47 K,
  2.52 bar, a conductivity cusp HEOS and CoolProp 7.2.0 share (critical
  enhancement switching off) that lies near a cell edge, so the cell-center
  check keeps the cell.  States agree to 1e-10.
- `nitrous-oxide-cavitating-venturi`: 2e-5 in a quality of 8.8e-5 (2e-9
  absolute; enthalpies agree to 7e-9).
- The three subcooled-LN2 chilldown builders bifurcate at a dome-edge step
  (the non-smooth fixed point of docs/solver-convergence.md §2, the
  mechanism of finding 1 in the verification record); before it
  they agree to ≤ 8.2e-7.  Newton totals +2.6 %, +6.5 %, +11.5 %.
- Fallbacks: ≤ 0.4 % of backend updates per case.

Finding: the vapor cells of the first column of the saturation strip
(p_t ≤ p ≲ 1.04 p_t; Nitrogen: 12519.8–13000 Pa, every vapor enthalpy) fail
the cell-center check, so HEOS answers all of them (`InvalidCell`).  Values
are correct (HEOS's), only slower; the likely cause is the one-sided
cross-partial at the strip's lower edge (no saturation curve below p_t for
the halo).  The subcooled-LN2 builders vent to exactly that pressure.

## Findings (HEOS) and how they are handled

- A reused `HeosState` can be poisoned: an Air HmassP flash at
  p_c < p < p_sat,max (e.g. p = 3.7878 MPa, h = 86.8 kJ/kg) fails with
  "unable to solve 1phase PY flash … p is not a valid number" and leaves the
  imposed phase set; every later PT update on that state fails.  `TabularState`
  uses a fresh `HeosState` per fallback.  **Handled in core:** the
  `EosState` impls replace the state after any failed `update`, so a pooled
  state never carries a failure into a later call (test
  `failed_update_does_not_poison_pooled_state`: `state_ph` at that point,
  then `state_pt` at 1 bar / 300 K).
- HEOS's PT flash refuses every input below the triple pressure for fluids
  whose melting line starts there (Nitrogen: "unable to calculate melting
  line T(p) … bounds are 12523, …"), although its HmassP flash solves the
  same states.  **Checked, kept:** this is CoolProp `a3c74302`, the revision
  `openflume-heos` follows and the one 0.4.1's coolprop-wasm ran: it added
  melting-line checks to `p_phase_determination` (superancillary liquid and
  supercritical-pressure branches) and to `T_phase_determination`, and the
  melting curve throws below its p_min.  The CoolProp 7.2.0 release wheel,
  which predates those checks, solves the same states (Nitrogen 10 kPa,
  300 K: ρ = 0.11231 kg/m³, h = 311395.2 J/kg).  `openflume-heos` keeps
  a3c74302's behavior, as 0.4.1 did; the tables do not answer PT there either
  (`OutOfRange`, so HEOS raises) and serve those states through (P, h).
- HEOS returns k = NaN (no error) for Helium in part of the dense gas
  (e.g. 344 kPa, 5.78 K).  **Checked:** CoolProp 7.2.0 does the same
  (`AbstractState("HEOS","Helium")`, PT at that state: `conductivity()` =
  nan; `PropsSI("L", …)` fails "ungracefully"), so it is the model.
  **Handled in core:** the `EosState` impls turn a non-finite
  viscosity or conductivity into `HeosError::OutOfRange`; every adapter site
  then reports "no value" (`None` / 0 / `Err`), and no NaN leaves the fluid
  model (test `helium_nan_conductivity_is_a_typed_failure_not_a_value`).
