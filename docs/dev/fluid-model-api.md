# Fluid-model API (`openflume_core::fluids::FluidModel`)

Design record for the state-based fluid API that replaced the 40-method
`FluidModel` + `RealFluidApi` pair and its `as_real()` downcasts. `as_real()`
and `RealFluidApi` no longer exist: section 1 inventories the OLD methods, and
the current design is the trait of section 2 (every query a method on
`FluidModel`, gated by its `FluidCapabilities` flags) and the single `as_any()`
downcast of section 5. Results are
bit-identical to the previous API: every old entry point maps onto one new call
that does the same EOS work in the same order, and the `(P, h)` / saturation /
surface-tension caches in `real_fluid/cache.rs` are untouched.

## 1. What the callers needed (inventory before the change)

| Need | Old methods | Callers |
| --- | --- | --- |
| Hot path: P–h state and partials | `state_ph`, `derivatives_ph`, `supports_derivatives_ph`, `state_ph_dual`, `internal_energy_ph` | kernel residual/Jacobian, segregated energy update, correlations |
| P–T evaluation | `density`, `viscosity`, `cp`, `cv`, `enthalpy`, `internal_energy`, `enthalpy_pt` (7 copies of one `getProps` bundle), `density_dual`, `viscosity_dual`, `supports_dual_pt` | analytic (frozen-T) nodes, initialisation, PT fallbacks of the correlations |
| Inversions | `temperature_from_enthalpy`, `temperature_from_internal_energy`, `enthalpy_from_internal_energy`, `enthalpy_pq` | segregated T update, initial conditions |
| Saturation | `saturation_temperature`, `h_sat_*`, `rho_sat_*` (5 views of one bundle), `saturation_properties`¹, `saturation_pressure`¹, `surface_tension`¹ | dome logic, boiling correlations, cavitation |
| Transport | `transport_props_pt`¹ | Darr–Hartwig / TT-WF vapour lookup |
| Limits / clamping | `limits`¹, `clamp_to_valid_ph`¹, `clamp_to_valid_pt`¹ | every P–h entry of the solver |
| Recovery | `fresh_state_ph`¹, `props_si_ph`¹, `props_si_pq`¹ | `safe_state_ph` cascade |
| Reporting | `entropy`, `speed_of_sound`, `thermal_conductivity`, `reporting_properties_ph`¹ | derived properties, orifice Mach number, CLI/Python |
| Metadata / capabilities | `capabilities`, `critical_pressure`, `critical_temperature`, `gas_constant`, `gamma`, `fluid_name`¹, `as_real`, `as_any` | solver decisions, compressible closures, messages |

¹ `RealFluidApi`, reached through `as_real()`. The 28 `as_real()` sites asked
one of four questions: *does this fluid carry h* (initialisation, refresh,
segregated update: 9 sites), *does it have a validity envelope* (clamps, safe
cascade: 4), *does it have a saturation curve* (dome exit, FD step, cavitation,
Miropolskii, Darr–Hartwig, TT-WF: 9), or *give me the EOS-only method*
(the rest). The capability flags below answer the first three; the fourth no
longer needs a downcast because the methods are on the trait.

## 2. The API

One object-safe `Send + Sync` trait. Required methods are the ones every
backend has to answer. Everything else has a default that reports
`FluidError::Unsupported` (or passes through), and a matching capability flag
tells the solver whether to call it.

```rust
pub trait FluidModel: Send + Sync + Debug {
    fn metadata(&self) -> FluidMetadata<'_>;           // name, backend, critical point, ideal-gas constants
    fn capabilities(&self) -> FluidCapabilities;
    fn limits(&self) -> Option<FluidLimits>;           // None = defined everywhere
    fn clamp_to_valid_ph(&self, p, h) -> (f64, f64);   // default: pass through
    fn clamp_to_valid_pt(&self, p, t) -> (f64, f64);
    fn state_pt(&self, p, t) -> FluidResult<PTState>;  // ρ h u cp cv μ  (required)
    fn state_pt_dual(&self, p: Dual, t) -> FluidResult<PTStateDual>;   // caps.dual_pt
    fn transport_pt(&self, p, t) -> FluidResult<TransportProps>;       // superheated vapour
    fn reporting_pt(&self, p, t, ReportingProperty) -> FluidResult<f64>;
    fn state_ph(&self, p, h) -> FluidResult<PHState>;  // hot path (required)
    fn internal_energy_ph(&self, p, h) -> FluidResult<f64>;            // (required)
    fn derivatives_ph(&self, p, h) -> FluidResult<PHDerivatives>;      // caps.derivatives_ph
    fn state_ph_dual(&self, p: Dual, h: Dual) -> FluidResult<PHStateDual>; // provided
    fn reporting_ph(&self, p, h) -> ReportingPropertiesPH;
    fn temperature_from_enthalpy / temperature_from_internal_energy /
       enthalpy_from_internal_energy (required), enthalpy_pq;
    fn saturation(&self, p) -> FluidResult<SatProps>;                  // caps.saturation
    fn saturation_property(&self, p, SatProperty) -> FluidResult<f64>; // provided
    fn saturation_pressure(&self, t) -> FluidResult<f64>;
    fn surface_tension(&self, p) -> FluidResult<f64>;
    fn fresh_state_ph(&self, p, h) -> FluidResult<PHState>;            // recovery rungs
    fn direct_state_ph(&self, p, h) -> Option<PHState>;
    fn as_any(&self) -> &dyn Any;
}
```

`FluidCapabilities` gains `saturation`, `bounded`, `derivatives_ph` and
`dual_pt` next to `two_phase` and `enthalpy_state`. `bounded` means "finite
validity box: `limits()` is `Some`, the clamps are active, `state_ph` and
`internal_energy_ph` run through the `safe_props` cascade".

`state_ph_dual` is still a provided method built from `state_ph` and
`derivatives_ph` with the chain rule and frozen μ. Its doc comment states the
assumption. `saturation_property` is the keyed scalar view of `saturation`
(CoolProp's `keyed_output`). It is overridable because the TypeScript analytic
models answer `rhoSatLiquid` with their liquid density, and `RealFluid` labels
its errors per operation (`saturationTemperature`, `hSatLiquid`, …).
`reporting_pt` is keyed for the same reason: each property used its own guarded
flash and its own error text, and goldens compare that text. It must stay one
flash per property.

`FluidModelExt` (blanket impl for every `FluidModel`) keeps the scalar names
(`density`, `cp`, `enthalpy_pt`, `saturation_temperature`, `critical_pressure`,
`gamma`, `speed_of_sound`, …) as one-line views of the calls above. Backends
never implement them. They exist for the name-based surfaces (CLI `fluids
props`, Python `Fluid`, Rhai `args.fluid`) and for tests.

`saturation_t(T)` returning a full bundle was considered and rejected. Its only
callers need `P_sat(T)`, and a full bundle costs two extra saturation solves
per call, so the method is `saturation_pressure(T)`.

## 3. Backends

| Backend | `PropertyBackend` | Implementation |
| --- | --- | --- |
| Analytic (`IncompressibleLiquid`, `IdealGas`, `ExpandableLiquid`) | `Analytic` | closed forms; `bounded = saturation = false`, `dual_pt = derivatives_ph = true` |
| HEOS real fluid (`RealFluid`) | `Heos` | `real_fluid/mod.rs`: `EosFluid<S: EosState>` with `S = HeosState`; caches, pool, dome HEM algebra, clamp probes |
| Tabular (P,h) bicubic (`TabularRealFluid`) | `Tabular` (default since 0.5.0) | `EosState` + `EosSource` for `openflume_heos::{TabularState, TabularFluid}` (`real_fluid/eos_state.rs`, one-to-one forwarding), so the model is `EosFluid<TabularState>` and every cache and fallback is shared; each update is counted in `diagnostics::SolverDiagnostics::tabular` |
| CoolProp INCOMP coolants (`model: "incompCoolant"`) | `Incomp` | `fluids/incompressible.rs`: `IncompCoolant` implements `FluidModel` directly over `openflume_heos::IncompFluid`: `two_phase = saturation = false`, `enthalpy_state = bounded = true` (T box in `limits()`, p-dependent h bounds and a `p ≥ p_sat` lift in the clamp), `state_ph` from the library's `T(p, h)`, `derivatives_ph` by the chain rule on the exact h and ρ partials (cp frozen), exact zero frozen-T duals (`dual_pt = true`). Selected by the model kind, not by `params.backend` |

## 4. Backend selection

`params.backend` on a `realFluid` spec (`"tabular"` or `"heos"`) is parsed
by `PropertyBackend::from_params`. When it is absent,
`DEFAULT_REAL_FLUID_BACKEND` applies (`Tabular` since 0.5.0).
`fluid_assignment::set_real_fluid_backend` rewrites every real-fluid spec of
a config to one backend (CLI `solve --backend`; the TypeScript-parity test
suites pin `Heos` with it, because their goldens are HEOS/CoolProp results). `create_fluid_model` → `create_real_fluid(name, backend)` is the single
dispatch point. An unknown value fails construction with
`FluidError::UnknownBackend`, and `validate::fluid_spec` reports it as
`params.backend`. To plug in
a new backend:

1. Add the variant to `PropertyBackend` (`fluids/mod.rs`), with `as_str`,
   `parse` and `REAL_FLUID_BACKENDS`.
2. Add its arm in `create_real_fluid` (`fluids/mod.rs`).
3. Either implement `EosState` (with `const BACKEND`) and `EosSource` for the
   new state and data types and construct `EosFluid::<S>::new(name)`
   (tabular), or implement `FluidModel` directly (INCOMP, which also needs a
   concentration parameter read from `params`), and declare honest
   `capabilities()`. The solver dispatches on capabilities, never on type.
4. Run the property suites (`real_fluid*`, `two_phase_props`,
   `property_derivatives`, `clamp_to_valid_ph`) parameterised over the backend.

## 5. Remaining downcasts

No `as_real()` remains, in production code or in tests. One `as_any()`
downcast stays in production (`solver/step/outer_coupling.rs`, the junction product-gas
parameter check), and it is not a property query. It compares the current
`IdealGas`'s `R`, `γ`, `μ` and `cp` against the next combustion-gas state in
order to rebuild the analytic model, which is an operation on the concrete
closure. Tests also use `as_any()` to inspect concrete models. The orifice
"is this a gas" test used to be `is::<IdealGas>()`. It now reads
`metadata().ideal_gas`.

## 6. Migration

The change landed in three commits, each green on every test tier. (1) The
trait swap: the new API, every call site in core, cli, python, app and
validation, and the test doubles (`RecordedFluid`, `FaultyFluid`, `ToyLiquid`,
`SlowFluid`). `RealFluidApi`, `as_real`, the per-property PT and saturation
methods, `supports_*` and the public `props_si_*` plumbing went in the same
commit. The `propsSI` rung became `RealFluid::direct_state_ph`, with the same
query order. (2) The HEOS adapter became generic over `EosState`. (3)
`params.backend` validation and docs. No assertion, tolerance or golden
changed. The test doubles declare the capabilities they actually implement:
`derivatives_ph` is `false` wherever the old `supports_derivatives_ph` was
`false`.

Call-site consolidation that does not change any value: where a site read
several members of one `(P, T)` state (`density` + `viscosity`, or Dittus–
Boelter's `μ`, `cp` and `h`), it now makes one `state_pt` call. Before, it
re-ran the same deterministic, uncached `getProps` flash once per member. The
`(P, h)`, saturation and surface-tension caches, their keys and their eviction
are unchanged.
