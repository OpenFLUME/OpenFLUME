# Fluid-model API (`openflume_core::fluids::FluidModel`)

Every fluid query is a method of `FluidModel`, gated by the model's
`FluidCapabilities` flags. The solver dispatches on capabilities, never on
type; one `as_any()` downcast remains (section 4).

## 1. The API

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

`FluidCapabilities` has `two_phase`, `enthalpy_state`, `saturation`,
`bounded`, `derivatives_ph` and `dual_pt`. `bounded` means "finite
validity box: `limits()` is `Some`, the clamps are active, `state_ph` and
`internal_energy_ph` run through the `safe_props` cascade".

`state_ph_dual` is a provided method built from `state_ph` and
`derivatives_ph` with the chain rule and frozen μ. Its doc comment states the
assumption. `saturation_property` is the keyed scalar view of `saturation`
(CoolProp's `keyed_output`). It is overridable because the analytic models answer
`rhoSatLiquid` with their liquid density, and `RealFluid` labels
its errors per operation (`saturationTemperature`, `hSatLiquid`, …).
`reporting_pt` is keyed for the same reason: each property used its own guarded
flash and its own error text, and goldens compare that text. It must stay one
flash per property.

`FluidModelExt` (blanket impl for every `FluidModel`) keeps the scalar names
(`density`, `cp`, `enthalpy_pt`, `saturation_temperature`, `critical_pressure`,
`gamma`, `speed_of_sound`, …) as one-line views of the calls above. Backends
never implement them. They exist for the name-based surfaces (CLI `fluids
props`, Python `Fluid`, Rhai `args.fluid`) and for tests.

There is no `saturation_t(T)` bundle: its callers need only `P_sat(T)`, and
a full bundle costs two extra saturation solves per call.

## 2. Backends

| Backend | `PropertyBackend` | Implementation |
| --- | --- | --- |
| Analytic (`IncompressibleLiquid`, `IdealGas`, `ExpandableLiquid`) | `Analytic` | closed forms; `bounded = saturation = false`, `dual_pt = derivatives_ph = true` |
| HEOS real fluid (`RealFluid`) | `Heos` | `real_fluid/mod.rs`: `EosFluid<S: EosState>` with `S = HeosState`; caches, pool, dome HEM algebra, clamp probes |
| Tabular (P,h) bicubic (`TabularRealFluid`) | `Tabular` (default) | `EosState` + `EosSource` for `openflume_heos::{TabularState, TabularFluid}` (`real_fluid/eos_state.rs`, one-to-one forwarding), so the model is `EosFluid<TabularState>` and every cache and fallback is shared; each update is counted in `diagnostics::SolverDiagnostics::tabular` |
| CoolProp INCOMP coolants (`model: "incompCoolant"`) | `Incomp` | `fluids/incompressible.rs`: `IncompCoolant` implements `FluidModel` directly over `openflume_heos::IncompFluid`: `two_phase = saturation = false`, `enthalpy_state = bounded = true` (T box in `limits()`, p-dependent h bounds and a `p ≥ p_sat` lift in the clamp), `state_ph` from the library's `T(p, h)`, `derivatives_ph` by the chain rule on the exact h and ρ partials (cp frozen), exact zero frozen-T duals (`dual_pt = true`). Selected by the model kind, not by `params.backend` |

| Thermally perfect gas (`model: "thermallyPerfectGas"`) | `Analytic` | `fluids/thermally_perfect.rs`: `ThermallyPerfectGas` mixes the NASA Glenn species fits of `fluids/nasa_species.rs` (generated by `tools/build-nasa-species.py`): `enthalpy_state = bounded = true` (200–6000 K box), `dual_pt = derivatives_ph = true`, `metadata().ideal_gas = None` so the constant-γ closures stay out; `state_ps` and the generic `isentropic_dh` are closed form with safeguarded-Newton inversions, and the turbomachines read the latter in the evaluation scalar |
| Real-fluid mixture at frozen composition (`MixtureAtComposition`) | `Heos` | `fluids/real_mixture.rs`: `DaltonMixture` is Dalton's law at partial density, `a = Σ Y_k a_k(T, Y_k ρ)`, over one `HeosState` pool per component, always HEOS (the tabular backend answers `(P, h)` only, and the mixture needs `(ρ_k, T)`); flashes from `(P, h)`, `(P, u)`, `(P, s)` and `(P, T)` by Newton in `(ln ρ, T)` from a fixed seed, so results do not depend on call history; `∂(ρ, T)/∂(P, h, Y)` from the implicit-function theorem. The adapter declares `enthalpy_state = derivatives_ph = true` and `two_phase = saturation = bounded = dual_pt = false`, `metadata().name = None` and `ideal_gas = None`; c_p and μ are frozen in `state_ph_dual`. A component inside its dome is fog inside the mixture state, reported as vapor |

## 3. Backend selection

`params.backend` on a `realFluid` spec (`"tabular"` or `"heos"`) is parsed
by `PropertyBackend::from_params`. When it is absent,
`DEFAULT_REAL_FLUID_BACKEND` applies (`Tabular`).
`fluid_assignment::set_real_fluid_backend` rewrites every real-fluid spec of
a config to one backend (CLI `solve --backend`; the golden suites pin `Heos` with it, because
their goldens are CoolProp results). `create_fluid_model` → `create_real_fluid(name, backend)` is the single
dispatch point. An unknown value fails construction with
`FluidError::UnknownBackend`, and `validate::fluid_spec` reports it as
`params.backend`. To plug in
a new backend:

1. Add the variant to `PropertyBackend` (`fluids/mod.rs`), with `as_str`,
   `parse` and `REAL_FLUID_BACKENDS`.
2. Add its arm in `create_real_fluid` (`fluids/config.rs`).
3. Either implement `EosState` (with `const BACKEND`) and `EosSource` for the
   new state and data types and construct `EosFluid::<S>::new(name)`
   (tabular), or implement `FluidModel` directly (INCOMP, which also needs a
   concentration parameter read from `params`), and declare honest
   `capabilities()`. The solver dispatches on capabilities, never on type.
4. Run the property suites (`real_fluid*`, `two_phase_props`,
   `property_derivatives`, `clamp_to_valid_ph`) parameterized over the backend.

## 4. Downcasts

One `as_any()` downcast is in production code (`solver/step/outer_coupling.rs`, the junction product-gas
parameter check), and it is not a property query. It compares the current
`IdealGas`'s `R`, `γ`, `μ` and `cp` against the next combustion-gas state in
order to rebuild the analytic model, which is an operation on the concrete
closure. Tests also use `as_any()` to inspect concrete models. The orifice's
"is this a gas" test reads `metadata().ideal_gas`.
