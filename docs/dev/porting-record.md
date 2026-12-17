# TypeScript → Rust port

Tracking document for the port of OpenFLUME from TypeScript to Rust. It is
deleted when the port is complete and the TypeScript tree is removed.

**Cutover done** (branch `port/cutover`): the TypeScript/Node tree is deleted;
its last commit is tagged `last-typescript`. The golden/reference generators
that only run against it are kept as provenance in
`tools/typescript-reference/` (README there); `tools/build-cea-tables.py` and
`tools/reference/` are the surviving Python tools. In the text below,
`scripts/…`/`src/…` paths name files of the `last-typescript` tag, except the
generators, which are quoted with their `tools/typescript-reference/overlay/`
path.

## Decisions

- **UI**: egui/eframe (`crates/app`), one code base for a native desktop app
  and a wasm32 web build that still runs entirely in the browser.
- **Real fluids**: pure-Rust Helmholtz-energy EOS (`crates/heos`) that loads
  CoolProp's MIT-licensed fluid JSON (CoolProp 7.2.x, the version that
  `coolprop-wasm` 6.6.0 ships). Verified against reference tables generated
  from `coolprop-wasm` before the TypeScript tree is removed.
- **User components**: Rhai scripts in a sandboxed engine replace trusted
  JavaScript `defineComponent` files. Declarative components and the formula
  expression language are ported as-is.
- **Python**: PyO3 extension built with maturin replaces the bundled Node.js
  bridge. The Python API surface (`openflume.load`, `Network`, results,
  sweeps, CLI) is preserved.
- **Docs**: markdown docs stay; the VitePress site stays as a docs-only build.
  The TypeScript app, scripts and Node tooling are removed at the end.
- **No backwards compatibility** is required, but the `.fn` format and JSON
  field names are kept unless a change is clearly better, so existing models
  and examples keep loading.
- **Numerics**: a faithful port. Algorithms, constants, tolerances, iteration
  orders and fallbacks are preserved so the verification record carries over.
  Structural debt recorded in `docs/architecture.md` (scalar/dual residual
  mirror, per-type component tables) is fixed during the port where it is
  safe to do so.

## Verification strategy

1. Every TypeScript test file is ported to a Rust test target with the same
   cases and tolerances (`crates/*/tests/`).
2. Goldens: before the TypeScript tree is removed, `tools/typescript-reference/overlay/scripts/rust-port/` dumps
   reference results from the TypeScript solver (every example, steady and
   transient) into `crates/core/tests/golden/`. The Rust suite compares against
   them.
3. HEOS reference tables from CoolProp (`crates/heos/tests/reference/`).
4. All validation report generators are ported and their reports regenerated;
   diffs against the committed TypeScript-generated reports are reviewed.

## Instructions for porting work

Read `AGENTS.md` first. Then:

- Work only in the git worktree and branch you were given. Commit there in
  small, buildable steps with conventional-commit messages
  (`feat(core): port …`, `test(core): port …`). Do not merge into other
  branches; the maintainer merges.
- Touch only the modules you were assigned. In shared files (`lib.rs`,
  `Cargo.toml`, this file) make minimal, additive edits so merges stay trivial.
- The TypeScript tree is the specification. Read the TS module and its tests
  fully before writing Rust. Port doc comments that carry rationale.
- Keep numerics identical: same formulas, constants, operation order where it
  matters, tolerances, iteration caps, fallbacks and error conditions. Where a
  TS idiom has no direct equivalent (`undefined` vs `null`, `NaN`
  propagation, exceptions used as control flow), choose the Rust form that
  preserves behaviour and note it in a comment if it is not obvious.
- Rust API naming: idiomatic snake_case modules and functions; keep the TS
  concept names (`validate_network`, `solve_steady`, `apply_variant` …).
- Port the module's tests into `crates/<crate>/tests/<ts_test_name_snake>.rs`
  (or unit tests in the module when they test private items). Keep every case
  and tolerance. Scientific-tier files (listed in `vitest.fast.config.ts`)
  become test targets with `required-features = ["scientific"]`.
- If a test depends on a module not yet ported, port the test anyway and mark
  it `#[ignore = "pending: <module> port"]`, and list it under "Pending
  tests" below so it is re-enabled later.
- Before finishing: `cargo fmt --all`, `cargo clippy -p <crate> --all-targets
  -- -D warnings`, `cargo test -p <crate>` all clean. Update the module's
  status in the table below.
- To run TypeScript for reference values: `npx tsx <script>` or
  `npx vitest run <file>` (node_modules is symlinked into each worktree).

## Conventions established by the leaf modules

- **JS numeric semantics** live in `openflume_core::js_compat` (`js_max`, `js_min`,
  `js_clamp`, `js_round`, `js_pow`, `js_sign`, `js_number_to_string`). Port every
  `Math.max`/`Math.min`/`Math.round`/`Math.pow`/`String(n)` through them: `f64::max`/`min`
  ignore NaN, `f64::clamp` panics, `f64::round` rounds half away from zero. The module
  doc has the full table.
- **Residuals are written once, generic over `Scalar`** (`f64` or `Dual`): see the
  `scalar` module doc (no `f64 op S` in generic code, branch on `.value()`, use the
  `js_*` methods, domain-edge behaviour differs between `f64` and `Dual` exactly as in TS).
- **Opt-in instrumentation** (`diagnostics`, `perf`, the outer-cycle test hook) is
  thread-local: record, snapshot and reset on the thread that runs the solve.
- **Generated CEA tables**: `tools/build-cea-tables.py` now emits
  `crates/core/src/combustion/cea_tables.rs` (it needs the `cea` package only to generate;
  `--check` byte-compares the committed file). The committed file was produced from the TS
  tables by `tools/typescript-reference/overlay/scripts/rust-port/cea_tables_from_ts.py` through the generator's emitter, and
  verified bit-identical (all 6600 numbers). The file is `#[rustfmt::skip]`.
- **Fluids and components** (`fluids`, `components`): `Arc<dyn FluidModel>` (`components::SharedFluid`),
  every query a method of the trait, gated by the model's declared `FluidCapabilities` flags (an
  unsupported query returns `FluidError::Unsupported`; the clamps pass through; no downcasting for
  properties; see `docs/dev/fluid-model-api.md`); fallible property methods return `FluidResult`. Components implement `BranchComponent`
  (`pressure_drop`/`pressure_drop_dual` taking a `DropContext`; one generic `drop_generic<S: Scalar>`
  per component; `supports_dual()` false ⇒ FD column). Solver special cases downcast with
  `as_any()`, `as_pipe()` covers Pipe + HeatedPipe (`instanceof Pipe`). Stateful components use
  `advance_state`/`snapshot_state`/`restore_state`.
- **`RealFluid`** (`fluids::real_fluid`, built by `create_fluid_model` / `RealFluid::new(name)`; `Send + Sync`):
  caches (`(P, h)` fused entry, saturation bundle, saturation slopes, surface tension) are per instance, bounded
  and sharded; every operation checks a `HeosState` out of a pool (a state carries nothing from one `update` to
  the next, verified bitwise), so flashes never run under a lock and threads sharing one instance scale. Every
  `PropsSI`-style site of `realFluid.ts` maps a failed flash to `+∞` (coolprop-wasm's `PropsSI` never throws),
  so the `isFinite` fallback chains (limits, compressed-liquid floor, inverses, `getSurfaceTension`) behave as
  in TypeScript. Beyond the core queries: `RealFluid::cache_sizes()` (`getFluidCacheSizes`), and the
  `FluidModel::{fresh_state_ph, direct_state_ph}` hooks the `solver::safe_props` cascade uses.
  `getFluidLimits(name)` / `clampToValidPH(name, …)` / `getSatProps(name, …)` become methods on the fluid
  (`FluidModel::limits`, `clamp_to_valid_ph`, `saturation`). The TS fresh-`AbstractState` retries on
  "abort / out of bounds" errors (a WASM `abort()` symptom) were dropped from the adapter: no `openflume-heos`
  error carries those words, and a failed `update` already resets the pooled state. The saturation / two-phase
  rejection of a PT flash, which `realFluid.ts` found by substring, is the typed `HeosError::Saturation`. Cross-check: `tests/real_fluid_golden.rs`
  (`golden/real_fluid_cases.json`, `gen_real_fluid_cases.ts`): agreement with the TS `RealFluid` ~1e-12 relative
  (bars 1e-9 / derivatives 1e-8 / near-critical 1e-7). Throughput: `cargo run --release -p openflume-core
  --example bench_real_fluid` vs `npx tsx tools/typescript-reference/overlay/scripts/rust-port/bench-real-fluid-state-ph.ts`.
- Golden cross-checks against the TypeScript implementation for the leaves live in
  `crates/core/tests/golden/` (`gen_*.ts` regenerate them with `npx tsx`).

- **Static views and failing getters**: `usercode::expression::ExprObject` has an additive
  `try_get(&self, name) -> Result<Option<Value>, ExpressionError>` (default: `Ok(self.get(name))`) that the evaluator
  uses for property reads, so a scope object can fail like a throwing JS getter (`param_bindings` static views).
- **Reference identity → `Cow`/equality**: TypeScript returns the same config reference when nothing changed
  (`withDerivedGeometry`, the formula-free path of `resolveNetworkParameters`). Rust returns `Cow::Borrowed`
  (geometry) or an equal owned `ResolvedNetworkConfig` (bindings; check `resolved.is_empty()`).
- **Dynamic field walks over typed entities** (repeat's Rule 1/2) run on the entity's persisted JSON form with the
  `formula_fields` allowlists and decode back; no second per-component field table.
- **JS number formatting** in messages goes through `js_number_to_string`; the one `toExponential`/`toPrecision`
  consumer (`result_findings::fmt`) implements the JS "ties round to the larger n" rule privately.
- **TS goldens for model-level utilities** (`gen_param_binding_cases.ts`, `gen_solid_property_cases.ts`,
  `gen_model_advisor_cases.ts`, `gen_result_findings_cases.ts`): exact error strings, tables and findings.
  Table values agree knot-for-knot; values to 1e-9 relative (libm `pow`/`log10` vs V8, amplified by the 8th-order
  log-log polynomials).

## Pending tests

Status after the solver / transient / capillary / controller-runtime / continuation port: every
solver-dependent case that was an ignored stub is now a live test. What is still not ported or not
live is listed here; remove a line when it lands.

Not yet ported:

- `src/ui/tests/*` solver-driven suites (`chilldown*`, `examples`, `sanity-examples`, `gfssp-benchmarks`, `leeMartin`,
  `nureth`, `cavitatingVenturi`): the shipped examples are covered by `tests/examples_golden.rs` (every example,
  steady and transient, against TS results).
- Report generators of `openflume-validation` (phase 2).

Still ignored on purpose:

- `tests/examples_golden.rs` — one `slow:` case (`cryogenic-line-cooldown` 2.7 s release; passes with
  `--include-ignored`); `lox-rp-1-thruster-transient-startup` (8 s) runs in the scientific tier.

Notes on the re-enabled cases:

- The `*_live` real-fluid twins (`tests/correlations.rs`, `closure_params.rs`, `diagnostics.rs`) run on the live
  `openflume-heos` model; the recorded-fluid goldens stay valid as TS goldens.
- `tests/dar_hartwig.rs::miropolskii_two_phase_transient_reproduces_exact_pre_change_digits`: the water/wall traces
  keep the TS 16-ulp bar; the heat-transfer / pressure / quality traces use 1e-12 relative because CoolProp's exact
  floating-point path is not bit-reproducible by `openflume-heos` (measured worst 3.4e-14 relative).
- `tests/diagnostics.rs` baseline chilldown (TS `RUN_SLOW`, ~125 s) is a normal-tier test here (< 1 s).
- `tests/core_cleanup.rs`: the closure-isolation case of `coreCleanup.test.ts` relies on JS closures over a mutable
  `let`; Rhai functions cannot capture mutable state, so it holds by construction and is not ported. The
  fluid-stub boundary-update cases use real EOS states (a two-phase-dome failure for the atomicity case).
- `tests/property_fallback_certification.rs` replaces the TS `vi.mock` of `safeStatePH` with the thread-local hook
  `solver::props::set_fabricate_next_last_resort`; `chemistry_sub_step_failure.rs` uses
  `solver::step::set_force_chemistry_failure` the same way.
- `tests/derived_properties.rs`: the TS "no flow area" case drops `area` from a `resistance`; the typed schema requires
  it, so an inline user component stands in.
- Not ported (unrepresentable): TS "throws on an unknown component type" — the typed schema rejects `type: "banana"`
  at decode time.
- Validation crate: `tests/support/mod.rs` now points the solver seam at `openflume_core::solver::solve_steady` /
  `transient::solve_transient`; all 34 formerly ignored V&V solve cases pass unchanged.
- `HeatedPipe` seam: `components::heated_pipe::MiropolskiiPipeH`; `ConstructEnv::new` passes
  `correlations::miropolskii_pipe_h` (the failing `miropolskii_pipe_h_stub` remains for component tests that must
  not need a fluid).

### Solver port (`solver`, `transient`, `capillary`, `controller_runtime`, `continuation`)

**API.** `solver::{solve_steady(&NetworkConfig, SteadyOptions) -> SolverResult<SteadyResult>, solve_state_step,
SolveStepOptions, SolveStepResult, CancelToken, build_solver_context, create_initial_state, build_logic_scope,
probe_jacobians, probe_thermal_subsystem, component_pressure_drop}`;
`transient::{solve_transient(&cfg, TransientOptions { on_progress, progress_interval, should_abort, cancel }),
apply_boundary_conditions, advance/snapshot/restore_stateful_components}`;
`continuation::{solve_with_continuation, seed_config_from_result}`;
`controller_runtime::{ControllerRuntime, create_controller_runtime, controller_result_fields}`;
`capillary::CapillaryNetwork`. Cancellation is cooperative: the cancel token is checked per Newton iteration and per
time step; progress callbacks carry the partial trajectory. `StepState` is index-based (node index = `config.nodes`
order); the residual is written once, generic over `Scalar` (`f64` / `Dual`), with the few genuine scalar/dual
differences preserved (`Scalar::HAS_DERIVATIVE`); instanceof cases are `MomentumClosure` classifications made once at
context build.

**Golden comparison** (`tests/examples_golden.rs`, per-array scale floor `scale·1e-6`; steady/real-fluid noise-branch
and residual fields are reported, not asserted; iteration counts are asserted for every case, with the exemptions below;
non-finite values must match by class — the TS dumper spells `"NaN"`, `"Infinity"`, `"-Infinity"` and keeps `null` for
`undefined`, and `tests/support/js_value.rs` encodes the Rust result the same way). 52 cases run in the fast tier,
`cryogenic-line-cooldown` is `slow:`-ignored (passes with `--include-ignored`) and `lox-rp-1-thruster-transient-startup`
runs in the scientific tier. "asserted" is the per-case bar; max rel err / at / counts are measured on macOS arm64 (test
profile, after the three port fixes listed below); Rust/TS ms are from the original release-build, one-core measurement:

| example | asserted | max rel err | at | iteration counts | Rust ms | TS ms |
|---|---|---|---|---|---|---|
| `capillary-circuit-stop-plus-trigger-valve` | 5e-11 | 1.042e-14 | .branches.B1.dP[205] | match | 14.0 | 80.5 |
| `chilldown-default` | 5e-9 | 1.099e-9 | .conductors.cond12.heatRate[37] | match | 456.9 | 2354.0 |
| `chilldown-n10-adaptive-end200` | 5e-9 | 9.351e-10 | .conductors.conv6.heatFlux[32] | match | 192.4 | 960.3 |
| `chilldown-n10-fixed-dt1-end200` | 5e-9 | 0.000e0 | — | match | 143.5 | 735.7 |
| `chilldown-n15-dt1-end300` | 5e-9 | 0.000e0 | — | match | 334.9 | 1564.8 |
| `chilldown-n15-p3e6-dt2-end200` | 5e-9 | 2.017e-9 | .conductors.conv5.heatFlux[91] | match | 441.9 | 2555.1 |
| `chilldown2p-default` | 2e-11 | 1.024e-12 | .conductors.conv2.heatRate[179] | match | 201.5 | 436.0 |
| `chilldown2p-n2-l6-ttwf-dt2.5-end5` | 2e-11 | 8.634e-12 | .conductors.cond1.heatRate[1] | match | 19.0 | 34.3 |
| `chilldown2p-n2-l6-ttwf-fluidfront-dt2.5-end5` | 2e-11 | 3.684e-14 | .nodes.f1.quality[1] | match | 10.8 | 17.6 |
| `chilldown2p-n3-l60.96-p0.4257e6-dt10-end300` | 2e-11 | 2.084e-13 | .nodes.f1.quality[21] | match | 350.2 | 581.8 |
| `chilldown2p-n3-lh2-darr-hartwig-p74.97psia-dt5-end150` | 1e-7 | 3.450e-8 | .conductors.cond2.heatRate[21] | match | 273.9 | 1789.2 |
| `chilldown2p-n3-subcooled-76K-p86.73psia-dt10-end200` | 2e-7 | 5.737e-8 | .conductors.cond2.heatFlux[17] | match | 118.7 | 291.8 |
| `chilldown2p-n4-l60.96-p0.5169e6-dt15-end300` | 2e-11 | 4.058e-12 | .conductors.cond1.heatRate[8] | match | 367.4 | 661.5 |
| `chilldown2p-nbs-satLN2-P86.73-flow-n3-end60` | 2e-11 | 1.515e-13 | .conductors.cond2.heatFlux[7] | match | 191.7 | 577.5 |
| `chilldown2p-nbs-satLN2-P86.73-noinertia-n3-end60` | 2e-11 | 5.451e-13 | .nodes.f1.enthalpy[7] | match | 196.1 | 539.0 |
| `chilldown2p-nbs-subLN2-P61.74-flow-n3-end60` | 2e-11 | 1.069e-12 | .conductors.cond2.heatFlux[6] | match | 407.4 | 977.8 |
| `chilldown2p-nbs-subLN2-P74.97-flow-n3-end100` | 2e-7 | 6.616e-8 | .nodes.f2.enthalpy[15] | 1 differ (allowed) | 605.9 | 1332.4 |
| `cryogenic-line-chilldown-two-phase` | 2e-11 | 1.024e-12 | .conductors.conv2.heatRate[179] | match | 167.8 | 451.1 |
| `cryogenic-line-cooldown` | 5e-10 | 1.179e-10 | .conductors.conv16.heatFlux[9] | match | 2675.6 | 16680.0 |
| `entrapped-air-line` | 5e-11 | 0.000e0 | — | match | 91.3 | 635.0 |
| `extension-cryo-tank-vent-control-transient` | 1e-10 | 4.494e-11 | .branches.vent.dynamicPressure[75] | 6 differ by ±1 (exempted) | 28.2 | 69.2 |
| `gfr-steady-default` | 5e-11 | 0.000e0 | — | match | 2.9 | 10.0 |
| `gfr-steady-helium` | 5e-11 | 0.000e0 | — | match | 2.5 | 6.6 |
| `gfr-steady-p1.05e4-d0.05-segregated` | 5e-11 | 0.000e0 | — | match | 0.7 | 1.6 |
| `gfr-steady-p1.5e5-d0.05` | 5e-11 | 0.000e0 | — | match | 0.9 | 2.3 |
| `gfr-steady-p2.1e4-d0.05-segregated` | 5e-11 | 0.000e0 | — | match | 0.6 | 1.6 |
| `gfr-steady-p3e5-d0.05` | 5e-11 | 2.087e-16 | .nodes.CORE.density | match | 0.9 | 4.9 |
| `gfr-transient-default` | 5e-11 | 9.156e-15 | .branches.conn_left.dynamicPressure[131] | match | 80.0 | 553.5 |
| `gfssp-ex13-conduction-rod` | 5e-11 | 0.000e0 | — | match | 6.6 | 12.4 |
| `gfssp-ex5-water-water-hx` | 5e-11 | 0.000e0 | — | match | 3.4 | 8.6 |
| `gfssp-n2-n2-counterflow-hx` | 5e-11 | 0.000e0 | — | match | 8.8 | 32.7 |
| `heated-pipe-with-radiating-wall-conjugate-ht` | 5e-11 | 0.000e0 | — | match | 0.4 | 1.3 |
| `lee-martin-alpha0.55-dt0.01-end4` | 5e-11 | 0.000e0 | — | match | 81.9 | 567.1 |
| `lee-martin-default` | 5e-11 | 0.000e0 | — | match | 86.0 | 595.2 |
| `lee-martin-dt0.003-end4` | 5e-11 | 1.747e-11 | .branches.p1.dP[1313] | match | 263.5 | 1929.2 |
| `lee-martin-dt0.01-end4` | 5e-11 | 0.000e0 | — | match | 91.0 | 568.2 |
| `lee-martin-pr3.5-dt0.01-end4` | 5e-11 | 8.074e-15 | .branches.valve.massFlux[145] | match | 97.8 | 576.4 |
| `lh2-tank-no-vent-fill` | 2e-7 (wallCond2 q: floor φ = 1e-4) | 4.880e-8 | .conductors.ihxAxial3.heatFlux[87] | match | 229.0 | 500.7 |
| `lox-rp-1-thruster-combustor` | 5e-11 | 0.000e0 | — | match | 653.7 | 4767.7 |
| `lox-rp-1-thruster-transient-startup` | 5e-11 | 0.000e0 | — | match | 7917.3 | 64137.5 |
| `nitrous-oxide-cavitating-venturi-steady` | 2e-11 | 0.000e0 | — | match | 0.2 | 2.3 |
| `nitrous-oxide-cavitating-venturi` | 2e-11 | 6.777e-12 | .nodes.c3.quality[1] | match | 10.2 | 31.8 |
| `pump-startup` | 5e-11 | 0.000e0 | — | match | 9.7 | 38.3 |
| `sanity-conduction-ladder-cooldown` | 5e-11 | 0.000e0 | — | match | 4.1 | 10.4 |
| `sanity-equal-t-mixing` | 5e-11 | 0.000e0 | — | match | 0.1 | 0.2 |
| `sanity-flow-split` | 5e-11 | 0.000e0 | — | match | 0.1 | 0.4 |
| `sanity-hydrostatic-column` | 5e-11 | 0.000e0 | — | match | 0.1 | 0.4 |
| `sanity-orifice-hand-calc` | 5e-11 | 0.000e0 | — | match | 0.1 | 3.5 |
| `sanity-tank-equalization` | 5e-11 | 4.025e-15 | .branches.o.dynamicPressure[252] | match | 18.3 | 76.3 |
| `spacecraft-radiator-panel-ammonia-loop-heat-pipe` | 2e-9 | 1.089e-9 | .conductors.ax4.heatFlux | match | 9.4 | 1023.0 |
| `tank-blowdown` | 5e-11 | 0.000e0 | — | match | 15.0 | 56.2 |
| `three-pipe-junction` | 5e-11 | 0.000e0 | — | match | 0.2 | 1.6 |
| `water-distribution-network` | 5e-11 | 0.000e0 | — | match | 1.6 | 7.0 |
| `water-water-counterflow-heat-exchanger` | 5e-11 | 0.000e0 | — | match | 3.6 | 8.7 |

Tolerances (re-measured after the switch to deterministic math, see "Deterministic libm" below; the values hold on
every platform): analytic cases 5e-11 relative (most are now bit identical to TypeScript; the maximum, 1.75e-11 in
`lee-martin-dt0.003-end4`, comes from `Math.pow`, whose portable stand-in rounds ~0.2 % of arguments one ulp from the
Apple `pow` behind the goldens). Real-fluid cases (CoolProp vs `openflume-heos` ulp differences amplified by the Newton
solves) are asserted per case at about 2× the measured maximum, rounded up to 1/2/5 × 10ⁿ and never looser than before,
never below `REAL_TOL_FLOOR` = 2e-11 (2× the largest floor case, 8.6e-12): 2e-7 for the subcooled and NBS-74.97
chilldowns (5.7e-8, 6.6e-8), 1e-7 LH₂ Darr–Hartwig (3.5e-8), 2e-9 spacecraft radiator (1.1e-9; 2× would loosen it),
5e-10 `cryogenic-line-cooldown` (1.2e-10), 1e-10 vent control (4.5e-11), 2e-7 `lh2-tank-no-vent-fill` (4.9e-8 on
every field but wallCond2's heat rate/flux, which use a series floor; finding below). Documented exceptions (each
lives next to its assertion):

- `chilldown-*` analytic-correlation cases use 5e-9 (the one-ulp `pow` differences grow over hundreds of steps; measured
  2.0e-9, three of the five cases bit identical).
- `lox-rp-1-thruster-transient-startup` is held to the analytic bar and is bit identical to TS (it measured 8.6e-13 in
  `seg1.dP` with the platform libm; every count matches). It was held to 1e-3 (measured 2.6e-4) until a Newton-iterate-by-iterate
  comparison with the TS run found three port differences, all fixed: `Pipe::drop_generic` used the scalar association
  on the dual path (TS `pressureDropDual` associates Re, friction and elevation products differently; 2 entries of the
  first Jacobian were 1 ulp off), the CEA lookup took `ln(Pc)` from the platform libm (one ulp from V8's fdlibm `Math.log`
  at a near-tie; now `js_compat::js_log`), and the kernel memoized `u_prev` across the reacting junction's product-gas swap
  (TS re-evaluates it from the live fluid; up to 6 % in the gas-node energy residuals after the first outer). All 230
  Newton iterates of step 1 now match TS bit for bit.
- `chilldown2p-n3-lh2-darr-hartwig…` allows extra f0 `cp/k/a/mach` (finding below).
- `chilldown2p-nbs-subLN2-P74.97…` compares only the first 16 samples: a dome-edge bifurcation at t = 75→80 s
  (finding: the two EOS implementations take different branches at a saturation-edge state). Inside the prefix one count
  differs and is exempted alone: the hard t = 70→75 s step takes 387 Newton iterations in Rust vs 448 in TS (24 outers in
  both; bound: the measured 61). After the prefix the Rust trajectory is checked on its own (`assert_physical_trajectory`): converged,
  P/T/ρ finite and positive, 0 ≤ quality ≤ 1, global mass balance per step to 1e-8 of the boundary flow (measured
  1.1e-10). Energy is not asserted (the reported wall heat rates lag the certified energy rows by one outer iterate).
- `extension-cryo-tank-vent-control-transient`: 6 per-step Newton counts differ by ±1 (real fluid, relief valve near its
  switching point; steps 4, 13, 14, 24, 58, 87); exempted for `stepNewtonIterations` only, ±1, at most 6 steps.
- Non-finite values: TS `undefined` in a node quality series (golden `null`) is accepted against the Rust NaN sentinel
  of the `Vec<f64>` series — the only cross-class pair in all 54 cases (3210 entries); NaN, ±∞ and `null` elsewhere must
  match exactly.

Golden findings (differences kept, not fixed):

- **Saturation-line phase classification (1 ulp).** `chilldown2p-n3-lh2-darr-hartwig…`: the inlet boundary sits at
  quality 0 exactly; `enthalpy_pq(P, 0)` lands 1 ulp above CoolProp (90821.36816701712 vs …709), so the reporting bundle
  classifies the state as single-phase liquid and publishes cp / k / sound speed / Mach where TS, 1 ulp inside the dome,
  omits them. Every solved value agrees (3.5e-8).
- **Dome-edge bifurcation** in `chilldown2p-nbs-subLN2-P74.97…` (above).
- **Near-zero heat rate in `lh2-tank-no-vent-fill`.** Measured 7.17e-7 at `.conductors.wallCond2.heatRate[8]`
  against the sample itself (Linux CI measured the same value with glibc). HEOS and CoolProp differ by ~1e-15 relative from t = 0, which
  leaves the wall temperatures 1–2 ulp apart; wallCond2's heat rate, a difference of two ~20 K temperatures, is
  ~1e-8 W at sample 8 while the series peaks at 6.2e-4 W, so a constant 7.4e-15 W offset (1.2e-11 of the series
  magnitude) reads as 7e-7 against the comparator's 1e-6·max floor. The previous macOS figure, 9.6e-8, was the same
  7.4e-15 W offset appearing two samples later. Decision: the case bar stays 2e-7; only wallCond2's `heatRate` and
  `heatFlux` (the only fields above 2e-7; next worst 4.9e-8) are compared as |rust − ts| ≤ 2e-7 · max(|ts_i|, φ · max_j
  |ts_j|) with φ = 1e-4, i.e. differences below 2e-11 of the series' peak count as unresolved. φ = 1e-4 is the smallest
  decade covering the 1.2e-11 offset (φ ≥ 5.9e-5); the comparator's default 1e-6 does not. Measured: 7.2e-7 without
  the floor, 1.2e-7 with it. As in the heos comparator, the scale floor is used only where a quantity starts at or
  crosses zero.

**Deviations from the TypeScript** (all deliberate): errors are typed (`SolverError`), not thrown strings (messages
verbatim where tests match them); test hooks replace `vi.mock` (`solver::step::set_force_chemistry_failure`,
`solver::props::set_fabricate_next_last_resort`); `FN_DEBUG_OUTER` env var mirrors the TS debug print; additive schema
fields (`NodeStateProperties.cv`, `TransientNodeResult.phase`) and `fluid_assignment::{named, set_named}`.

**Steady soft-convergence exit gated on energy closure** (deliberate deviation, 0.5.0;
`solver::energy_closure`, docs/solver-convergence.md §3.4). The TS steady outer loop accepted a real-fluid iterate
(dome-capable fluid, no node in the dome, outer ≥ 5) once the inner residual was < 10·tol and the per-outer Δh <
10⁴·fluid_tol. That bounds the per-outer change, not the remaining error of the geometrically converging energy
sweep (≈ Δh/(1 − ρ)), so a closed loop could be certified with ~1 % energy imbalance. The Rust solver accepts that exit
only when the candidate closes its steady energy rows, global and every node, within 1e-4 of the network's energy
throughput S (Σ ṁ|h_up − h| over node inflows + Σ |heat rates|; offset-free, floor 1 W); otherwise it iterates on to
the strict bar or the cap. Transient steps keep the TS rule. Every steady result reports `energyClosure`, and a
converged result above the bound (any exit) gets a `warnings` entry. Measured before → after (HEOS; tabular identical
to 1e-7):

| case | soft exit before | closure (worst of global / node) before → after | outers before → after | result change |
| ---- | ---------------- | ----------------------------------------------- | --------------------- | ------------- |
| `spacecraft-radiator-panel-ammonia-loop-heat-pipe` (example, TS golden) | yes, outer 6 | 1.63e-5 → 1.63e-5 | 6 → 6 | none (bit identical) |
| every other shipped steady example and steady golden builder (17) | no | ≤ 2.0e-6 (strict bar) | unchanged | none |
| glycol loop with HEOS water (test `steady_energy_closure.rs`) | yes, outer 13 | 2.2e-3 (43.8 W at the suction) → 8.8e-5 (1.76 W) | 13 → 33 | loop T +0.114 K (TS state 0.119 K below the settled one; now 4.8 mK) |
| R21 wall-heated tube, N = 100 (`external_transport_validation.rs`) | yes, outer 9 | 2.2e-4 → 4.8e-5 | 10 → 11 | within the test's tolerance |

No TypeScript golden changes, so no golden exemption was needed: the only golden case that takes the soft exit already
closes 6× inside the bound. Across the whole core test suite (scientific tier) the 190 steady solves certified by the
strict bar close to at most 2.0e-6 of S (GFSSP benchmark C, analytic; real-fluid ≤ 6.5e-7), which is what places the
bound: 50× above every strict-bar closure, 20× below the loop defect. The strict bar on the water loop would take 70
outers to close to 2.3e-7.

**Performance** (table above, wall time of the solve): the Rust solvers are 1.6×–109× faster than the TS
`wallTimeMs` (median ≈ 3.9×; e.g. `lox-rp-1-thruster-combustor` 651 ms vs 4768 ms, `cryogenic-line-cooldown`
2.7 s vs 16.7 s, `lox-rp-1-thruster-transient-startup` 7.9 s vs 64.1 s).

### Validation port (`validate`, `logic_runtime`)

`validate::validate_network` is the full semantic validator (resolve formula bindings first, then 15 sections in the
TS order); `config::decode_and_validate_network` and `text::parse_text` call it. Messages, ordering and paths are
byte-identical to TypeScript — verified by `tests/validate_golden.rs`, which replays ≈950 cases from
`tests/golden/validate_cases.json` (`gen_validate_cases.ts`: every shipped model as is, 9 seeded random mutations of
each, ≈290 targeted per-rule cases) against the TS `validateNetwork`.

Deviations (all consequences of the typed schema / Rhai):
- Checks that guard values outside the declared types (`typeof x !== "number"`, unknown `model` / `kind` / component
  `type` tags, hook event / controller trigger / sense quantity outside their unions, `inertia` on a non-pipe,
  `initiallyWet` non-boolean, non-string `expression`, `stop`/`reason` types) are decode errors, not validation
  messages. The Rust decoder also rejects some mutations the TS decoder accepts (missing required fields, unknown
  fields); ≈9 % of the random golden mutations therefore never reach the validator on the Rust side (the test caps this
  at 10 % and requires every targeted/unmutated case to decode).
- Component-library `code` is Rhai: `component_library` compiles it with `check_user_code_syntax`, so syntax-error
  message text differs from the JS one (the golden only exercises "code must be a non-empty string").
- JS object key ordering of integer-like keys (species / mass fractions named `"1"`) and prototype-key lookups on
  `fluids` (`config.fluids["toString"]` is truthy in TS) are not reproduced.
- `capillary_channel_param_errors` uses a private `js_to_fixed` (JS `toFixed` rounds ties up; Rust formats half to even).
- `junction_validation`'s "unknown propellants" is a decode error naming the allowed values.
- `tests/external_transport_validation.rs` holds the validation half of `externalTransport.test.ts`
  (`external_transport.rs` is the correlation-level half). Validation blocks embedded in solver-level TS files
  (`solver.test.ts`, `transient.test.ts`, `realFluid.test.ts`, `twoPhaseFlow.test.ts`, `closureFluidState.test.ts`) are in
  `tests/validate_network.rs`; `thermal.test.ts`'s in `tests/thermal_validation.rs`; `controllers.test.ts` →
  `tests/controllers.rs` (actuation solves pending); `multiFluid.test.ts` → `tests/multi_fluid.rs`.
- The `defineComponent` fixtures of the text-projection tests were rewritten from JS to Rhai
  (`const metadata = #{…}; fn pressure_drop(args) { … }`, with the quoted key `"default"`: it is a reserved word in Rhai —
  the module doc of `usercode::sandbox` shows it unquoted).

`logic_runtime`: `LogicRuntime::new(registers, logic) -> Result`, `fire(event, &Arc<dyn LogicStateScope>, LogicEventInfo)`,
`snapshot`/`restore`/`final_registers`/`register_value`, `create_logic_runtime(&NetworkConfig)`, `logic_result_fields`.
The solver implements `LogicStateScope` (`node`/`branch`/`solid` → `IndexMap<String, f64>`, failing with an `evaluate`
`ExpressionError` on an unknown id). The solver-driven lifecycle cases (steady/transient/adaptive `usercodeIntegration` blocks) are in
`tests/declarative_components.rs::logic_runtime_lifecycle`; the runtime semantics are also covered directly by
`tests/logic_runtime.rs`.

### Pending: correlations (this port)

The convection-correlation layer is verified without the Rust real-fluid adapter by **recorded
fluids**: `tests/golden/gen_correlation_cases.ts` runs the TypeScript layer with a `RealFluid`
subclass that logs every property call (`statePH`, `viscosity`, `cp`, `density`, `enthalpyPT`,
`saturationProperties`, `surfaceTension`, `transportPropsPT`, `saturationTemperature`, plus
`clampToValidPH` for each state handed in) and stores the TS results of every scenario in
`golden/correlation_cases.json`. `tests/support/recorded.rs` is a test-only `RealFluidApi` replaying
those calls (exact-argument lookup; a ≤1e-9-relative neighbour is accepted for arguments recomputed
inside the layer; anything unrecorded is an error — never an invented value). `tests/correlations_golden.rs`
reproduces every TS number at 1e-12 relative (Water DB / custom-vs-DB / h-floor / scope table,
N₂ Miropolskii two-phase + single-phase + closure reach + `miropolskii_pipe_h`, LH2 Darr–Hartwig
plumbing + latch machine, TT-WF plumbing + accepted-step lifecycle + counters, fluid-front gate sweep,
R21 external-transport custom h).

- The live twins (`support::corr::live`) and the solver / transient cases of `tests/correlations.rs`,
  `custom_correlation.rs`, `external_transport_validation.rs` (R21 wall-heated tube) and
  `chilldown_local_tsat.rs` all run.
- Seams for the solver port: `correlations::NodeFluidLookup` (per-node fluid; implement it for
  `fluid_assignment::FluidAssignment<SharedFluid>` as `self.node(id).ok()`), `CorrelationCtx`
  (owned by the solver context; `update_darr_hartwig_latches` / `update_tt_wf_states` take
  `&mut CorrelationCtx`, `evaluate_convection_h` takes `&`), `CustomExpressionCache` (shared `Arc`,
  filled by `build_solver_context`), `ConvectionCorrelation::from_resolved` /
  `CorrelationConductor::from_resolved` (from a `ResolvedNetworkConfig` conductor).

### Validation port, phase 1 (`openflume-validation`)

All 18 modules of `src/validation/` are ported (`a1_engine`, `cavitation_hord`, `chilldown_metric`, `choked_flow`,
`microfluidics`, `mrs_data`, `mrs_radiator`, `nbs_chilldown`, `nbs_initial_temperature`, `nbs_trace_corpus`, `schumann`,
`schumann_conjugate`, `station_interp`, `tank_self_pressurization`, `trace_baseline`, `trace_objectives`,
`ttwf_fluid_front_trace_evaluation`, `ttwf_trace_evaluation`) with the 17 test files of `src/validation/__tests__/`
(`tests/<name>.rs`; `cavitation_hord`, `choked_flow`, `microfluidics`, `tank_self_pressurization` are
`required-features = ["scientific"]`, as in `vitest.fast.config.ts`). Report generators (`scripts/*-report.ts`) are phase 2.

- **Data strategy**: no generated code. `validation/data/digitized/**` CSVs are embedded with `include_str!` and parsed
  lazily by `data::experimental` (`scripts/build-experimental-data.ts`: 9 tables, cells `Num`/`Str`/`Null`, provenance
  lines verbatim) and `data::nbs_trace` (`scripts/build-nbs-trace-corpus.ts`: the 11 NBS-9264 figure CSVs + metadata, with
  the generator's header regexes and integrity checks as hand-written scanners). The SHA-256 source hash is computed from
  the embedded bytes (`sha2`); a failing `--check` mode has no counterpart because there is nothing to drift.
  `tests/experimental_data.rs` / `tests/nbs_trace_corpus.rs` pin hash, every transcribed cell, every raw sample and the
  curated `TraceRun`s against the TypeScript generator output (`tests/golden/experimental_data.json`, `nbs_data.json`).
- **Goldens** (`crates/validation/tests/golden/`): `gen_validation_cases.test.ts` is a vitest file (run:
  `npx vitest run --config crates/validation/tests/golden/vitest.config.ts`) because it `vi.mock`s `solveSteady` /
  `solveTransient` to capture the networks the TS cases build (the microfluidics, choked-flow, Hord and Hasan builders do
  not export them). It writes `experimental_data.json`, `nbs_data.json`, `pure_cases.json` (features of all 44 corpus
  traces, `compareRunTraces` of all 11 runs, chilldown-metric sweep, Anzelius–Schumann J/lnΓ/temperatures, MRS
  readers/metrics, choked-flow transcription QC of all 556 rows, Hord/Hasan reference quantities, TT-WF plumbing) and
  `builder_configs.json` (the `NetworkConfig` of every builder: Schumann, MRS, A-1, microfluidics ×6, choked flow ×6,
  Hord, Hasan; plus the TS solve results for the solver-port comparison). Agreement: data, QC decisions and trace
  objectives bit-identical (`assert_json_close(…, 0.0)`); libm-dependent values 1e-12…1e-13 relative (`exp`/`ln`/`pow`
  in `schumann_j`, cos of degrees); EOS-derived values (Hord, Hasan, choked flow) 1e-9 relative.
- **API shape**: pure modules return `Result<_, openflume_validation::Error>` where TS throws (`Error::{Data, Invalid,
  Range, Network, Fluid}`; messages verbatim — tests match them). Stations are `nbs_chilldown::Station` (serialises as 1–4);
  `Feature<T>` is `Available(T) | Unavailable(reason)`; TS `undefined` is `Option`. Configs are built as JSON literals and
  decoded through `config::decode_network_config_owned` (`network::decode_config`), so every builder is checked against the
  schema (builder output is compared with the TS JSON, key order aside).
- **Solver seam**: cases that solve take the solver as a closure — `SteadySolver<'_>` / `TransientSolver<'_>`
  (`&dyn Fn(&NetworkConfig) -> Result<SteadyResult | TransientResult>`) — and are split into `*_config` (builder),
  `*_from_result` (post-processing; `schumann_run_from_result`, `a1_metrics`, `mrs_panel_run_from_result`,
  `lee_2012_from_result`, `hasan_result_from_result`, `predict_from_result`, …) and the combined function
  (`run_schumann_case`, `solve_a1`, `balance_a1`, `solve_mrs_panel`/`solve_mrs_leg_chained`, `vasilakis_2019`,
  `lee_2012`, `solve_hasan`, `evaluate_hord`, `predict`). To enable the pending tests, point `tests/support/mod.rs`
  `solve_steady` / `solve_transient` at `openflume_core::solver` / `transient` (done).
- **Deviations from TS** (all intentional): `NBS_TRACE_DATASET.generator` names the Rust loader; `read_registry` rejects a
  `set` outside primary/secondary/excluded (TS casts the string); `interpolate_trace_to_station` errors on a trace shorter
  than the first (TS reads `undefined`); `Feature`/`onsetThresholdK` is always present; `observed_orders` takes
  `(h, error)` tuples; the `MRS_VARIANTS` record is `mrs_variants()` (ordered `Vec`); the HEM reference scans use
  `openflume-heos` directly (`getCoolProp()` equivalents). Clippy: the crate allows `neg_cmp_op_on_partial_ord`
  (`!(x > y)` is the NaN-aware JS form) and the two doc-list lints (module docs are the TS headers carried over).
- **Extra live cases** (not in TS; they evaluate the independent references the solver cases compare with, so the
  references are covered before the solver exists): Guermonprez nodal reference vs the paper's statements + symmetry; Reis
  Hagen–Poiseuille brackets the measurement; Hasan analytic vs paper within 7.5 % (follows from the TS 0.5 % + 7 % bands);
  Lee time-grid collapse identity; artifact (`ttwf-trace-case@1`, `ttwf-fluid-front-trace-case@1`) JSON round trips.

All 34 solver / transient cases formerly ignored there are enabled and pass against the Rust solvers.

## CLI and Python notes

Decisions and deviations of `openflume-cli` / `openflume-python`:

- **One library layer.** `openflume_cli` (the lib target of `crates/cli`) holds model loading,
  `--set` path assignments, validate-then-solve, sweeps, property evaluation by name, the example
  registry and the HTTP server. The binary is a clap front end; `crates/python` depends on the same
  library, so the CLI and Python cannot drift. Dependency direction stays `core` ← `cli` ← `python`.
- **`serve` is not on `tiny_http`.** The old Node server bounded slow clients (header, whole-request
  and body-read deadlines, 408 on a stalled body). `tiny_http` exposes the request body as a blocking
  reader with no timeout, so a stalled upload would pin a worker thread. `serve` is ~600 lines on
  `std::net` + `httparse` (thread per connection, one request each, `Connection: close`). All of
  `scripts/__tests__/serve.test.ts` is ported (`crates/cli/tests/serve.rs`); the library files are
  `*.component.rhai` now. Chunked request bodies are refused with 411.
- **`--set` / sweep paths** address the persisted JSON config (`branches[o].component.cd`), then go
  through the structural decoder, so a mistyped field is an error with its path. The Rust decoder
  is typed: an unknown enum value (`closureFluidState: "sometimes"`) is now a `ConfigDecodeError`
  at decode time instead of a `validate()` message (one Python test adapted).
- **Non-finite floats** cross natively in results (`pythonize`); a non-finite float in a *model* is
  a `ConfigDecodeError` with its path (the decoder rejects `null`, and JSON cannot carry it). CLI
  JSON output writes non-finite numbers as `null`, CSV as `nan`.
- **Exit codes**: 0 ok, 1 not converged / solver failure, 2 invalid input (including failed
  validation, unlike the old Python CLI where validation failure was 1), 130 interrupted.
- **Python surface changes** forced by dropping Node: `Session`, `default_session`, `shutdown`,
  `find_node`, `BridgeError`, the `session=` keywords and `CoreError.js_type/js_stack` are gone
  (`CoreError.kind` replaces `js_type`); `of.sweep` / `Network.sweep` / `Network.assign` are new.
  `Network.example`/`of.example` also accept the example slug.
- **Interrupts**: a solve runs on a worker thread; the calling thread releases the GIL, polls every
  50 ms (`check_signals`) and delivers progress callbacks. Ctrl-C triggers the core `CancelToken`.
- **No sdist.** The wheel build embeds `examples/` (outside `python/`) with `include_str!`; maturin's
  sdist cannot carry files outside the project root. Wheels are built per platform (CI + publish
  workflow); source builds need a checkout. Revisit if the examples move under `crates/`.
- **Version**: the wheel version is the Cargo workspace version (`dynamic = ["version"]`); the
  `package.json` equality check of the old publish workflow is dropped.

### Validation port, phase 2 (`openflume_validation::reports`)

The report generators of `scripts/*-report.ts` are Rust modules (`crates/validation/src/reports/`) that re-solve their
cases with the Rust solvers and write `docs/validation/<report>.md` and the SVG figures. Library API:
`reports::{list, run, check_report}`; binary `openflume-report` (`list | run [--out DIR] [--quick] [NAME…] |
check [--docs DIR] [--tol REL] [--quick] [NAME…]`). Reports: `benchmarks`, `choked-flow`, `combustion`, `compressible`,
`engine-balance`, `fluid-transient`, `hydraulics`, `microfluidics`, `mrs`, `tank-pressurization`, `tank-transient`,
`thermal` (+ `chilldown`, see below).

- **Prose is carried over, not retyped.** `tools/typescript-reference/overlay/scripts/rust-port/extract-report-templates.mjs` (TypeScript compiler API)
  extracts every multi-line template literal of a script into `reports/templates/<script>/tN.tmpl` with `${expr}` →
  `{{k}}` (identical expressions share a slot), plus `slots.txt` (the TS expression of each slot) and `code.ts.txt` (the
  script with the templates and the chart renderers cut out). A Rust module computes the same quantities as the script and
  fills the slots (`reports::render`). The reference, tolerance, units and trust-level text of every report is therefore
  the TypeScript text.
- **JS number formatting**: `reports::jsfmt` (`toFixed`, `toExponential`, `toPrecision`, `String(number)`; Rust rounds exact
  decimal ties to even, JS up — ties are detected on the exact expansion and rounded up).
- **Charts**: `reports::charts` is `scripts/lib/report-charts.ts` plus the older per-report copies (`ChartStyle::{Shared,
  Local, LocalStripTags}`: legend width rounded up or not, tags stripped in the legend width, bar legend side). Coordinates
  are printed with JS `String(number)`, so a figure regenerated from the same data is byte-identical.
- **Models**: `reports::models` loads the example / builder configurations the scripts import from `src/ui/examples.ts`
  from `examples/*.fn` and `crates/core/tests/golden/builders/*.fn` (the TS builders' option sets used by the reports).
- **Comparison with the TypeScript output** (`tools/typescript-reference/overlay/scripts/rust-port/diff-report.sh`, `svg-diff.mjs`; fresh TS run vs Rust run,
  same machine). **Twelve of the thirteen reports are byte-identical markdown** except for (a) residuals at the solver's
  round-off floor printed in scientific notation (`4.7e-14 %` vs `5.9e-14 %`, `2.51e-13` vs `1.29e-13`, `1.8e-14 %` vs
  `3.6e-14 %`: different last-digit rounding of an iterative solve; the gates they belong to are 1e-6…1e-3) and (b)
  wall-clock statements (thermal sweep "about 26 s" → "5 s"; MRS solve-time column and "187.5 s of solver time" → 52.6 s).
  No gate flipped, no number outside its stated tolerance. Figures: markup identical, coordinates within 7e-11 px (worst
  2.3e-5 px). **Chilldown** (baseline: the published v0.4.1 report; every changed cell is listed in
  `docs/validation/chilldown-port-changes.md`): the saturated-LN₂ and saturated-LH₂ rows agree to the printed digit; the earlier
  subcooled-LH₂ differences (K = 5: −16.8 % → −19.4 %, Fig. 5 RMSE 63.1 → 63.8 K) came from three TS-parity bugs, now fixed
  (stale `u_prev` cache across a reacting junction's product-gas swap, dual pipe-drop operation order, CEA ln(Pc) via fdlibm
  `log`). One subcooled-LH₂ cell still differs: 86.73 psia, N = 6, 51.6 s → 50.5 s. It is a branch draw: 44 perturbed solves
  (ε = 10⁻¹⁵…10⁻⁵) give 50.5–53.7 s, and 51.6 s is the most frequent branch (19 of 44). The
  results are in `chill-sensitivity-results/subLH2-P86.73-N{6,3}.rust.json`. Two more subcooled-LH₂
  units are branch-sensitive (found in 0.5.0, when the tabular backend put them on another branch than HEOS): the 300 K
  start of 111.72 psia, N = 3 (HEOS 40.42 s, tabular 41.17 s; each backend reaches the other's value at ε = ∓1e-10), and the
  Fig. 5 trace run, N = 6 (station 4: HEOS 52.09 s, tabular 51.84 s; HEOS gives 51.84 s at ε = ±3e-15). 27 perturbed solves
  per backend in `chill-sensitivity-results/subLH2-P111.72-N3-T300.json` and `nbs9264-fig05-N6.json`. The Fig. 5 values
  the tabular backend lands on (RMSE 63.8 K, station 4 153.4 K) are the ones the earlier regeneration showed, so that part of the
  "three TS-parity bugs" attribution is a branch draw as much as a bug; the check now treats these units as chaotic
  (`reports::chilldown_check`), like the 86.73 psia N = 6 subset row. The
  **subcooled-LN₂ rows differ** (FINDING 1 below), which also changes a few summary sentences (mean absolute error of the
  N = 30 subset 25.5 % → 25.1 % against v0.4.1; the 22.9 % figure is from an unarchived fresh TS run and is not reproducible
  from the repo; the v0.4.1 "timed out" solve now finishes, different stalled-step counts, "the converged solves" list). The
  solver-driven test cases of the validation crate pass (the shelf rows are report content, not a CI gate).
- **FINDING 1 — subcooled-LN₂ chilldown is a bifurcation, not a port bug (evidence, not proof).** For `subLN2-P61.74`, N = 3,
  Δt = 5 s the TypeScript solver and the Rust solver, given the *identical* configuration (config JSON dumped from the TS
  builder; also verified equal to the Rust builder's output), agree to 1e-14…1e-12 relative in every node/branch/solid field,
  with identical Newton and outer-iteration counts, until t ≈ 150–180 s; there the outlet node crosses the two-phase/liquid
  handoff on the film-boiling shelf, a 1e-12 difference is amplified to O(1) (pressure 113 198 vs 101 618 Pa at step 43) and the
  trajectories continue on different branches (knee 192.06 s TS vs 192.40 s Rust; the knee moves by 7.6 s when the initial wall
  temperature changes by 0.025 K). The report's own text already states that these rows sit on the shelf and depend on
  unpublished inputs. Reproduce with `examples/transient_perf` (`--out`) on the TS-dumped config and `examples/compare_transient`
  (`--steps N` locates the divergence). Not fixed: the differing last digits come from libm/CoolProp-vs-heos rounding, which the
  reports' stated tolerances (≥ 1e-6) are far above; making the shelf robust would be a solver change (out of scope).
- **FINDING 1, follow-up — the sensitivity is in the TypeScript solver itself (proof by TS-only perturbation ladder).**
  Reproduce: `cargo build -p openflume-validation --release --example chill_sensitivity`, then
  `python3 tools/typescript-reference/overlay/scripts/rust-port/chill_sensitivity.py --row subLN2-P61.74 --out <dir>` (TS half
  `tools/typescript-reference/overlay/scripts/rust-port/chill-sensitivity.ts`, Rust half `examples/chill_sensitivity.rs`; identical protocol: the report's "P"
  configuration, every solid node's initial temperature T0·(1 + ε), fluid untouched, fixed Δt = 5 s, N = 3, the report's knee
  definition). Raw results: `tools/typescript-reference/overlay/scripts/rust-port/chill-sensitivity-results/`. The ladder is ε = 0, the four requested values
  1e-15, 1e-13, 1e-11, 1e-9, plus seeded random ε (random sign, mantissa in [1, 10)) in every decade 1e-15 … 1e-4 (12 per decade for
  61.74 psia, 6 per decade for the other rows); 1e-15 relative is ≈ 5 ulp of 290.7 K (3e-13 K).
  1. **TS alone** (`subLN2-P61.74`, station-4 knee [s]; 12 values per decade; unperturbed TS 192.06, Rust 192.40, Δ = 0.34 s):

     | \|ε\| decade | TS mean ± sd [min, max] | Rust mean ± sd [min, max] |
     | --- | --- | --- | 
     | 1e-15 | 192.44 ± 0.37 [191.48, 192.83] | 192.38 ± 0.29 [192.01, 192.79] |
     | 1e-14 | 193.44 ± 3.35 [191.66, 204.47] | 192.63 ± 4.73 [179.74, 200.03] |
     | 1e-13 | 198.27 ± 11.91 [178.00, 215.68] | 197.86 ± 11.41 [178.03, 215.68] |
     | 1e-12 | 181.41 ± 12.80 [144.60, 203.93] | 184.34 ± 15.82 [144.60, 208.54] |
     | 1e-11 | 192.37 ± 10.00 [178.04, 212.11] | 189.62 ± 6.31 [182.64, 201.49] |
     | 1e-10 | 190.50 ± 11.04 [178.28, 207.22] | 193.67 ± 11.63 [179.12, 208.86] |
     | 1e-9 | 181.81 ± 16.15 [150.45, 207.17] | 183.67 ± 14.66 [157.14, 211.72] |
     | 1e-8 | 186.57 ± 7.44 [178.76, 199.87] | 185.74 ± 7.89 [177.99, 200.07] |
     | 1e-7 | 192.73 ± 8.72 [183.29, 206.32] | 188.06 ± 7.51 [179.19, 200.82] |
     | 1e-6 | 183.13 ± 10.90 [164.13, 201.00] | 187.80 ± 10.54 [172.78, 206.40] |
     | 1e-5 | 189.38 ± 15.09 [174.75, 213.58] | 184.54 ± 11.28 [174.75, 214.20] |

     The sensitivity is established **without any Rust**: |ε| ≤ 1e-14 already moves the TS knee by up to 0.8 s (one ε at 1e-14
     by 12 s), |ε| ≥ 1e-13 by a median 9–11 s (p90 14–19 s, max 47 s), and the response then **saturates** (no further growth from
     1e-13 to 1e-5): the knee is a draw from a fixed multimodal distribution (clusters near 178–180, 184.5, 192–193, 195, 200–201,
     207 s; extremes 144.6 and 215.68 s). The explicitly requested ladder values: TS 192.363 (1e-15), 192.786 (1e-13), 184.800 (1e-11);
     Rust 192.136, 192.585, 184.800 (the 1e-11 pair agrees to 1e-13 s: same branch).
  2. **Rust vs TS**: pooled over |ε| ≥ 1e-13 (111 solves each) TS 188.52 ± 13.08 s [144.60, 215.68], Rust 188.42 ± 12.08 s
     [144.60, 215.68], quantiles (0/10/25/50/75/90/100 %) TS 144.6/178.0/179.3/184.7/200.0/206.3/215.7, Rust
     144.6/178.3/179.4/184.7/195.3/206.4/215.7; two-sample Kolmogorov–Smirnov D = 0.063 (n = 111 + 111; the 5 % critical value is
     0.18): no detectable difference (KS cannot detect D below about 0.18–0.25 at these n; a paired TOST at ±0.8 s does not
     show equivalence, see `crates/validation/tests/chill_sensitivity_ensemble.rs`). At **equal** ε the two solvers agree to < 0.01 s in only 0–50 % of the cases per decade (they
     agree to 1e-10 s when both stay on a branch, e.g. ε = 1e-11), and differ by up to 30 s otherwise. The unperturbed TS−Rust
     difference of 0.34 s is inside the ±0.8 s spread that a 1e-15 perturbation causes in TS alone. Rust: one of the 137
     perturbed solves accepted a stalled step (TS: none); no solve failed to find a knee.
  3. **Mechanism** (all references to `src/core/solver/step.ts`, same structure in `crates/core/src/solver/step/`; found with
     a temporary trace patch, saved as `tools/typescript-reference/overlay/scripts/rust-port/chill-instrumentation.patch`, *not* applied to the tree):
     - *Closure* (`correlations/miropolskii.ts`): the outlet convection coefficient is a **hard step in (P, h)** at the saturated-liquid
       edge of the dome: `tools/typescript-reference/overlay/scripts/rust-port/chill-closure-probe.ts` gives, at 244 kPa, ṁ = 0.5 kg/s, h_conv = 6420.5 W/m²K at
       h_f − 1 J/kg (liquid, Dittus–Boelter) and 72.09 W/m²K at h_f (two-phase, Miropolskii with the quality clamped at 0.01, flat
       to x = 0.01): a factor 89, no smoothing, no latch, no hysteresis (the closure is a pure function of the iterate; the
       Darr–Hartwig latch is not used by these runs). In `subLN2-P61.74` the wall node s2 drops to the saturation temperature at
       t ≈ 145–150 s, conv2's h jumps 70 → 6313 W/m²K and f3 turns liquid (the two-phase/liquid handoff; f4 turns liquid
       later); the node pressures also oscillate (f3: 302, 243, 299, 251, 244 kPa at 130…150 s).
     - *Step controller*: from t = 40–50 s on, tier 0 of the retry cascade fails (`conv: false`, scaled residual 0.2 at t = 50) and
       every later step is accepted from **tier 1 (undamped line search), whose outer budget is capped at 6 outers** and which
       is tried first through `ctx.lastGoodCascadeTier` (a latch carried across steps). The 6 outer Picard iterates never settle
       (hRelax = 0.1 while a node is two-phase; at t = 160 the f3 pressure moves 0.4 % per outer, 242 965 → 232 720 Pa), so the
       attempt ends at the cap and **restores `bestOuterState`: the outer iterate with the smallest scaled certifying
       residual** (strict `<`), certified if that residual is under the bar. All six are at 1e-12…1e-10 (scaled), far under the
       bar, and the ordering among them is decided by round-off: at t = 160, TS ε = 0 has residuals … 1.18e-12 (outer 4),
       1.29e-12 (outer 5) and returns outer 4 (P_f3 = 233 620 Pa); ε = 1e-15 has 1.56e-12 and 6.81e-13 and returns outer 5
       (232 720 Pa, which is also what Rust returns at ε = 0). A relative difference of ≤ 1e-9 in the state thus becomes a 0.4 %
       jump (f1 pressure 1e-4) in one step: that is the first O(1) divergence in every pair (TS ε = 0 vs 1e-15, 1e-13; TS vs Rust).
       Before that the difference grows smoothly 1e-12 (t = 40–95) → 1e-9 (t = 155).
     - Hard discontinuity, not stiff-but-smooth: argmin over six iterates and the pass/fail of the certification bar (which picks the tier)
       are piecewise-constant selectors; the only memory is `lastGoodCascadeTier`.
     - *Counterfactuals* (TS, temporary patches in the same patch file; ε ladder as above, one run per ε): (a) restore the **last**
       outer instead of the best (no argmin): the knee is a smooth function of ε inside a branch (178.788476 at ε = 0, 1e-15,
       1e-13 to 1.6e-8 s and 2.3e-6 s) but jumps between branches (178.79, 186.97, 191.09, 194.25 s, …) already at ε = −1.2e-15:
       there the tier-1 attempt at t = 100 s is rejected (last-outer residual above the bar), tier 0 takes over and stays the
       first tier; per-decade sd 3.7–9.7 s. (b) raise the retry tier's outer budget to 30 or 100 (the Picard iteration then
       settles): ε = 0, 1e-15, 1e-13 agree to ≤ 3e-11 s (183.84263 / 184.60961 s), then branch at 1e-11 (179.58 / 178.52 s)
       and 1e-9 (182.25, 179.39 s). So the argmin-of-round-off selector is the amplifier that turns 1e-15 into seconds in the
       as-shipped solver; removing it moves the onset of branching up by 2 decades, but the problem keeps genuine
       discrete branches (a latched tier order, the certification pass/fail, the discontinuous closure) – it is a bifurcation of the
       discretised problem, not of the experiment.
  4. **All five subcooled-LN₂ rows** (N = 3, Δt = 5 s, 6 random ε per decade 1e-15…1e-4 + the 4 ladder values; 57 solves per solver
     per row, 111 for 61.74; unperturbed knees; pooled over |ε| ≥ 1e-13):

     | Row (psia) | exp [s] | TS ε = 0 | Rust ε = 0 | \|TS−Rust\| | TS spread sd / Rust sd | ensemble knee p10 / median / p90 [s] (TS+Rust) | error range over all perturbed solves | KS D |
     | --- | --- | --- | --- | --- | --- | --- | --- | --- |
     | 36.75 | 222 | 320.473 | 320.473 | 1e-12 | 18.9 / 21.6 | 320.4 / 320.5 / 353.6 | +20 … +69 % | 0.09 |
     | 49.97 | 170 | 220.040 | 220.040 | 6e-9 | 14.2 / 15.1 | 219.2 / 220.2 / 252.7 | +26 … +53 % | 0.11 |
     | 61.74 | 129 | 192.059 | 192.402 | 0.343 | 13.1 / 12.1 | 178.0 / 184.7 / 206.4 | +12 … +67 % | 0.06 |
     | 74.97 | 100 | 149.434 | 149.599 | 0.165 | 10.9 / 8.4 | 148.5 / 149.1 / 171.3 | +45 … +88 % | 0.09 |
     | 86.73 | 85 | 133.215 | 133.249 | 0.034 | 6.2 / 9.5 | 131.1 / 133.3 / 134.3 | +38 … +109 % | 0.09 |

     (the 5 % critical KS value is 0.25 at n = 57.) Onset of sensitivity differs: 36.75 psia is unchanged (≤ 0.001 s) up to
     ε = 1e-10 in both solvers and then splits at 1e-9 (sd 25 s); the 49.97 row moves by 32 s already at ε = 1e-15 (its ε = 0 solve sits on an
     isolated 220.04 s branch; most perturbed solves land on 252.7 s); 74.97 and 86.73 psia behave like 61.74 (a ≈ ±1 s noise plateau, then
     branches; 86.73 mostly stays within ±1 s of 133.2 s with occasional excursions to 165–177 s). In **every** row the TS−Rust
     difference at ε = 0 (≤ 0.34 s) lies inside the TS-only spread caused by a 1e-15 perturbation, the two ensembles
     show no detectable difference (KS D = 0.06–0.11, p ≥ 0.89; equivalence at ±0.8 s not shown, would need ±1.5–3.7 s), and the **sign** of the error is robust (all perturbed solves late). Not covered:
     the N = 30 and Δt-halved rows of the report's refinement tables (a TS N = 30 solve takes several minutes; they share the
     same mechanism, and the report already flags their stalled steps).
  5. **Proposed report wording / statistics.** Conclusion: PROOF that the TypeScript solver alone is that sensitive (item 1:
     relative 1e-15 → ±0.8 s, ≥ 1e-13 → median 9–11 s, saturating; item 3 identifies the selector), and that the Rust-vs-TS
     differences are inside its noise floor (items 2, 4). Numerical reproducibility band for a subcooled-LN₂ N = 3 row:
     ≈ ±1 s (1e-15 perturbation noise) at best and a spread of sd 6–19 s (p10–p90 ≈ −6 … +25 s about the median; full range up to
     ±45 s) once the perturbation exceeds ~1e-13 relative. The sign of the error (late by 12–109 %) is reproducible, the size of an
     individual row is not. Recommended statistics: keep the subcooled-LN₂ rows in the table but quote the "except subcooled LN₂"
     lines (already in the report: 10.2 % over 13 rows) as the accuracy figure; quote subcooled LN₂ as a band (ensemble medians
     +44 %, +30 %, +43 %, +49 %, +57 %, MAE of the medians 44.6 % vs 45.9 % for the unperturbed values) with the note that
     differences below that band between builds are not meaningful. The "mean absolute error 20.1 % over the eighteen rows"
     headline is therefore ± several points on this basis alone (the five rows contribute 45.9 · 5/18 = 12.8 points). The
     paragraph proposed below was added (wording only, no number changed) to the chilldown report template
     (`templates/chilldown-validation-report/t1.tmpl`, section "Outlet pressure and the exit restriction", plus one
     cross-reference sentence in the abstract) and to `docs/validation/chilldown-report.md` at the same place; the chilldown
     regeneration test (`cargo test -p openflume-validation --release --features scientific --test reports chilldown -- --include-ignored`,
     281 s) passes with it, i.e. the regenerated report equals the committed one. The numbers in the paragraph are static text
     from this study (they do not regenerate).
- **FINDING 2 — none for the other twelve reports.** No Rust port bug or heos/EOS difference surfaced (real-fluid cases —
  choked-flow, Hord, LH₂ tank, MRS R21 — agree to every printed digit).
- **`--check` mode** (`reports::check`): regenerate to a scratch directory and compare with the committed report. Everything
  that is not a number (prose, verdicts, table structure) must be identical; numbers compare within
  `max(rel·|x|, one unit of the last printed digit)` (`rel` = 1e-6 by default), and scientific-notation numbers below 1e-6
  agree when within one decade (round-off-floor residuals); lines that state a wall-clock time are skipped.
  `.github/workflows/validation-reports.yml`: `check --quick` on PRs touching the validation/core/heos crates, the full
  `check` + the ignored slow tests weekly. Tests: `tests/reports.rs` (scientific tier; `combustion`, `mrs` `#[ignore]`d).
- **Runtimes** (release, one machine; TS in parentheses): benchmarks 0.6 s (5), choked-flow 2.3 s (8), compressible 0.3 s (2),
  engine-balance 6.4 s (79), fluid-transient 0.2 s (1), hydraulics <0.1 s (0), microfluidics 0.2 s (1), tank-pressurization
  <0.1 s (2), tank-transient <0.1 s (1), thermal 5 s (32), combustion 47 s (456), MRS 486 s (1257; 3 threads), chilldown ≈ 6 min on
  8 threads (1771).
- **Chilldown**: `chilldown_two_phase` is the port of `buildChilldownTwoPhase` (tested against the TS builder's output for every
  option set of `crates/core/tests/golden/builders/chilldown2p-*.fn`); `reports::chilldown_solves` is `scripts/lib/chilldown-solves.ts`
  (thread pool instead of child processes: the wall-time limit stops a solve cooperatively and returns its partial histories; a
  solver error or panic is a `failed` row). `CHILLDOWN_CACHE` is not ported. Example `chilldown_baseline` is
  `scripts/chilldown-baseline.ts` (without the solver-diagnostic counter columns).
- **Other ported tools**: `compare_transient::compare_transient_results` (+ tests, example `compare_transient`),
  example `transient_perf` (`scripts/transient-perf-harness.ts` with the `openflume_core::perf` counters).
- Not ported: `scripts/real-fluid-performance.ts` (it regenerates `docs/real-fluid-performance.md`, a WASM-vs-native /
  hybrid-vs-FD Jacobian study of the TypeScript architecture; `transient_perf` gives the per-step attribution for any model).

## Deterministic libm

Rust's `f64::exp`/`ln`/`powf`/`sin`/… lower to the platform C library (Apple libm, glibc, MSVC UCRT; the `libm` crate
on wasm32). They are not correctly rounded, so each rounds a different set of arguments one ulp apart, and the Newton
solves amplify those ulps: the first ubuntu CI run failed `lh2-tank-no-vent-fill` (7.17e-7 vs a 2e-7 bar set from
macOS) and `extension-cryo-tank-vent-control-transient` (8 Newton counts vs 6 allowed), and the chaotic chilldown rows
moved by OS. All transcendental calls in production code of `openflume-heos`, `openflume-core` and
`openflume-validation` (tests included, and the CLI sweep spacing) now go through `openflume_heos::math`, which uses
only IEEE-exact operations; `clippy.toml` bans the std methods (`crates/app` opts out with its own `clippy.toml`: it
uses them for drawing only). The `libm` crate is pinned (`=0.2.16`).

Inventory before the change (call sites incl. `#[cfg(test)]` modules in `src`, from clippy `disallowed_methods`):
heos 225, core 56 + 153 in tests, validation 89 + 27 in tests, cli 4 (app 26, left on std). By function: `powf` 207,
`exp` 131, `powi` 78, `ln` 58, `log10` 26, `cos` 25, `sin` 12, `tanh` 10, `tan` 7, `atan` 5, `hypot` 5, `atan2` 3,
`acos`/`acosh`/`ln_1p`/`sin_cos` 2 each, `cosh`/`sinh`/`asinh`/`log2`/`cbrt` 1 each. `sqrt` (correctly rounded) and
`mul_add` (fused, correctly rounded) are exact and stay; `f64::powi` is replaced by an explicit binary powering
(`math::powi`, compiler-rt's `__powidf2` algorithm) because std documents its precision as unspecified. The Rhai
sandbox overrides `BasicMathPackage`'s functions with the deterministic ones; Rhai's `**` operator stays on std (it is
evaluated inline unless fast operators are disabled engine-wide).

**Two families**, because the two halves of the port are verified against different references:

- *C family* (`openflume_heos::math`, used by HEOS and the incompressible backend): `coolprop-wasm` runs emscripten's
  musl. `exp`, `log`, `pow` are musl's Arm optimized-routines, ported on their non-FMA paths (what wasm32 executes;
  bit-identical to the C compiled with `-ffp-contract=off -U__FP_FAST_FMA` on 1.9·10⁷ arguments, including random bit
  patterns and all special classes). The other functions are the `libm` crate (a musl port).
- *JavaScript family* (`openflume_heos::math::js`, re-exported as `openflume_core::math`): V8 14.6 (Node 26) implements
  `Math.*` with its own fdlibm copy (`src/base/ieee754.cc`); Node on macOS arm64 compiles it with clang's default
  `-ffp-contract=on`, so every `a*b + c` inside one C expression is a fused multiply-add. Compiling `ieee754.cc` with and
  without contraction and comparing with Node over 2·10⁶ arguments per function: with contraction 0 mismatches for all
  18 functions, without 0.01–1.3 %. The Rust port writes each contracted operation as `libm::fma` (exactly rounded,
  hardware where available) and is bit-identical to Node on 3·10⁶ arguments per function (2·10⁶ in physical ranges
  incl. ±8-ulp neighbourhoods, 10⁶ random bit patterns, large trig arguments and specials): `exp`, `log`, `log10`,
  `log2`, `log1p`, `expm1`, `sin`, `cos`, `tan`, `atan`, `atan2`, `tanh`, `cbrt`. `Math.hypot` is V8's Torque algorithm
  (scaled Kahan sum; 0 mismatches). `Math.pow` is the platform `pow` in V8 (`--use-std-math-pow`, with `y = 2 → x*x`
  and `y = 0.5 → sqrt(x+0)` inline); Apple's cannot be reproduced portably, so `js::pow` is those V8 cases plus musl
  `pow` (0.17 % one-ulp mismatches vs Node; the fdlibm `pow` of the `libm` crate: 8.7 %; Apple's `pow(x, 2)` itself
  differs from `x*x` on 69 of ~6·10⁵ arguments).

Agreement with Node's `Math.*` (2·10⁶ arguments each; mismatching results, max ulp):

| function | `libm` crate | macOS std | ported family |
|---|---|---|---|
| exp | 921 (1) | 193926 (1) | js 0 |
| log | 21221 (1) | 43796 (1) | js 0 |
| log10 | 52839 (2) | 52966 (2) | js 0 |
| log2 | 0 | 1257 (1) | js 0 |
| log1p | 5198 (1) | 91060 (1) | js 0 |
| expm1 | 2422 (1) | 145582 (1) | js 0 |
| pow | 174739 (1) | 69 (1) | js 3270 (musl pow) |
| sin / cos / tan | 27763 / 27126 / 19481 (1) | 87444 / 92822 / 776110 (≤3) | js 0 |
| asin / acos | 26626 / 11276 (1) | 172813 / 345955 (1) | (libm; unused by TS-derived code) |
| atan / atan2 | 1935 / 3218 (1) | 71731 / 359092 (1) | js 0 |
| sinh / cosh | 1404 (2) / 4878 (1) | 511916 / 496971 | (libm; unused) |
| tanh | 117229 (3) | 171723 (2) | js 0 |
| cbrt | 166514 (1) | 226328 (1) | js 0 |
| hypot | 746341 (2) | 756751 (2) | V8 algorithm 0 |

Measured consequences (macOS arm64; full numbers in the golden table above):

| configuration | analytic TS goldens | real-fluid TS goldens | HEOS vs CoolProp reference suite |
|---|---|---|---|
| platform libm (before) | ≤ 3.3e-9, lox counts match only via `js_log` | lh2 9.6e-8 (Linux 7.2e-7) | pass; geomean of per-fluid worst 4.8e-11 |
| `libm` crate everywhere | up to 1.6e-6, 13–33 count mismatches | lh2 7.2e-7 | 28 rows fail (solver success/failure flips, R22 critical edge) |
| V8 family everywhere (Apple pow) | all 0 | sub74 3.1e-7 | 21 rows fail |
| **C family in HEOS, JS family in core** | 27 of 36 bit identical, max 1.75e-11 (5 amplified chilldowns ≤ 2.0e-9) | max 6.6e-8 (lh2 7.2e-7) | pass; geomean 4.5e-11, worst 9.24e-9 (was 9.31e-9) |

Performance (release CLI, best of 5, interleaved): `lh2-tank-no-vent-fill` 0.16 → 0.17 s, `cryogenic-line-cooldown`
2.34 → 2.64 s (+13 %), `lox-rp-1-thruster-transient-startup` 6.50 → 6.44 s. musl `exp`/`log` are faster than Apple's,
musl `pow` ~25 % slower, and the V8 ports 1.5–2.4× slower than Apple's (`log` 4.7 vs 3.1, `log10` 8.5 vs 3.5 ns/call
in a throughput loop); the cooldown case spends its extra time in `pow` (HEOS residual terms) and `js::ln` (Darcy
friction on the dual path). Accepted: the tabular backend, the next default, takes most HEOS `pow` off the hot path.

## Shared schema types

`crates/core/src/schema/` owns every persisted type. Modules that port a
TypeScript counterpart should reuse these instead of redefining them:

- `schema::ClosureParams` (+ `*Overrides`) is the config-facing `closureParams`;
  `closure_params` owns defaults and the resolved form.
- `schema::UserComponentMetadata` / `UserComponentParamSpec` is the persisted
  component descriptor; `usercode::sandbox` owns the runtime side.
- `schema::CombustionGasState` and `schema::CombustionPropellants` are the
  reporting/persisted forms; `combustion` owns the models and tables.
- Bindable fields are `schema::Param`; `NetworkConfig::visit_params_mut` walks
  every bindable site (the resolver in `param_bindings` builds on it) and
  `ResolvedNetworkConfig::new` proves none remain.

## Module map

Status: `todo` · `wip` · `done` (ported + tests ported and passing).

### crates/heos

| Rust                       | Source                                   | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `openflume-heos`           | CoolProp HEOS (C++), via coolprop-wasm   | done   |

`openflume-heos` ports CoolProp `a3c74302` (7.2.1dev; pure and pseudo-pure fluids, PT,
HmassP, PSmass, PUmass, DmassT, DmassUmass, PQ, QT inputs, transport,
surface tension, melting lines). Fluid data: `crates/heos/data/fluids.bin`, CoolProp's `dev/fluids` at
`a3c74302` (`tools/typescript-reference/overlay/scripts/rust-port/heos-pack-fluids.mjs`; format and provenance in
`crates/heos/data/README.md`; CoolProp's MIT notice in `crates/heos/LICENSE-CoolProp`). Reference tables:
`tools/typescript-reference/overlay/scripts/rust-port/heos-reference.mjs` with coolprop-wasm 6.6.0 →
`crates/heos/tests/reference/`. The tables' header records `7.2.1dev 45cb09d9`: that is coolprop-wasm's self-reported
revision (its npm `gitHead`), which is not in CoolProp's public history. `a3c74302` was CoolProp `master`'s head
when coolprop-wasm 6.6.0 was published, and the native spot checks below were built from it. Key
fluids in the fast tier (`tests/reference_key.rs`), all fluids under
`--features scientific` (`tests/reference_all.rs`). Accepted deviations from
coolprop-wasm are listed with their evidence in
`crates/heos/tests/common/mod.rs` (`exception`, `WASM_ONLY_FAILURES`).
MethylOleate is excluded from the coolprop-wasm reference tables: wasm hangs
(one `update` spins forever), runs out of memory or aborts on it, so the
generator never finishes. It is verified against native CoolProp a3c74302
spot checks (`tools/typescript-reference/overlay/scripts/rust-port/heos-native-spot.sh` →
`crates/heos/tests/reference_native/MethylOleate.json.gz`, ~8k cells, same
tables, comparison code and tolerances; `tests/reference_native.rs`).
Near-critical flashes (PT and HmassP at p/pc 0.99–1.01 × T/Tc 0.99–1.01 off the exact p = pc line, 14 fluids) are
checked against the native CoolProp Python wheel 7.2.0 (`98b3523d`, five commits behind `a3c74302`; the one source
change in between is a melting-line check that cannot fire there):
`tools/typescript-reference/overlay/scripts/rust-port/heos-near-critical.py` →
`crates/heos/tests/reference_near_critical/`, `tests/reference_near_critical.rs` (fast tier). 16,329 cells, 16,073
compared, 0 failures, worst 4.5e-10 (Ammonia flash (∂cp/∂h)_p). **Finding:** CoolProp refuses 20 of the 919 rows
(Oxygen 1, R21 10, Air 9) and the port refuses the same rows with the same messages. They are counted as "both threw"
and carry no numeric evidence; the module docs list them.

HEOS numbers (`cargo test -p openflume-heos --features scientific --test reference_all -- --nocapture`, 2026-12-14;
the test prints this summary):

| | cells |
| --- | --- |
| reference cells, 123 fluids (coolprop-wasm tables) | 1,046,093 |
| no transport model (`NoModel`): taken from the TS catalogue flag; CoolProp was never queried, so these are not CoolProp numbers | 53,630 |
| both sides threw, error kinds not compared (property getter 5,271; state update 706; melting line 500) | 6,477 |
| coolprop-wasm aborted (skipped) | 196 |
| **compared numerically** (headline count) | **985,790** |
| … of which floor-dominated (denominator 1e-6·max\|column\| > \|ref\|; only h, s, u, Q, αr and its derivatives, α⁰, and derivative columns whose reference values change sign) | 58,123 |
| … of which pass only because of the floor (all `flash.Q` with ref exactly 0) | 298 |
| … of which under a documented exception (`exception` in `tests/common/mod.rs`) | 53,644 |

The worst deviation over regular cells is 9.31e-9 (R124 flash conductivity; tolerance 1e-8). Including exempt cells it
is 0.999 (SES36 PQ saturation derivatives at 0.999·pc, 15 cells accepted without a bound because both phases' density
solves land on the same root, ρV = ρL, so the derivatives are rounding noise in either CoolProp build). Per
exception, as cells / cells above the nominal tolerance / worst scaled error:

- stale-iterate pressure (P after PT and (H|S|U, p) flashes): 42,244 / 173 / 2.8e-2;
- DmassUmass pressure (Halley T tolerance): 7,380 / 7 / 1.6e-6;
- PQ saturation derivatives near pc at 1e-6: 3,645 / 1 / 1.0e-7;
- ECS viscosity at δ < 1e-4, at 1e-5: 359 / 14 / 2.0e-6;
- SES36 PQ saturation derivatives near pc: 15 / 15 / 0.999;
- native-CoolProp value substituted (`WASM_ONLY_FAILURES`): 1 / 0 / 4.1e-11.

Before 2026-12-14 the floor applied to every column starting with `d` and to the whole Helmholtz table, so
always-positive columns such as (∂T/∂p)_sat, (∂p/∂T)_sat, δ, and pt (∂ρ/∂p)_h were also checked on the column's
scale (61,324 floor-dominated cells). Narrowing the floor to the columns listed above changed no outcome.

Deliberate deviation: a pressure bit-equal to `p_critical()` takes the
supercritical branch of the (H|S|U, p) flashes (CoolProp decides it from a
rounding-dependent 0/0 quality); checked by `tests/critical_edge.rs`
(`tools/typescript-reference/overlay/scripts/rust-port/heos-critical-edge.mjs`).
Throughput: `cargo run --release -p openflume-heos --example bench_flash`.

### crates/core

| Rust module                | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `schema`                   | `schema.ts`                              | done   |
| `config`                   | `config.ts`                              | done   |
| `text`                     | `substrate/textProjection.ts`            | done   |
| `variants`                 | `variants.ts`                            | done   |
| `validate::references`     | `validate/references.ts`                 | done   |
| `scalar`, `dual`           | `dual.ts`                                | done   |
| `usercode::expression`     | `usercode/expression.ts`                 | done   |
| `usercode::formula_tokens` | `usercode/formulaTokens.ts`              | done   |
| `usercode::rewrite_ids`    | `usercode/rewriteIds.ts`                 | done   |
| `usercode::sandbox`        | `usercode/sandbox.ts` (JS → Rhai)        | done   |
| `closure_params`           | `closureParams.ts`                       | done   |
| `stiff_ode`                | `stiffOde.ts`                            | done   |
| `graph`, `topology`        | `graph.ts`, `topology.ts`                | done   |
| `diagnostics`, `perf`      | `diagnostics.ts`, `perf.ts`              | done   |
| `solver::linalg`           | `solver/linalg.ts`                       | done   |
| `solver::safe_props`       | `solver/safeProps.ts`                    | done   |
| `solver::outer_cycle`      | `solver/outerCycle.ts`                   | done   |
| `js_compat` (new)          | JS `Math.*`/`%`/`String(n)` semantics    | done   |
| `fluids`                   | `fluids/*` (analytic models, mixtures, catalogue, clamps, `RealFluid` on `openflume-heos`) | done   |
| `components`               | `components/*`, `componentFactory.ts`    | done (HeatedPipe boiling via seam, see below) |
| `correlations`             | `correlations/*`, `correlations.ts`      | done   |
| `dar_hartwig`, `tt_wf`, `fluid_front` | same names                    | done   |
| `combustion`, `chemistry`, `constants` | `combustion/*`, `chemistry.ts`, `constants.ts` | done   |
| `solid_properties`         | `solidProperties.ts`                     | done   |
| `fluid_assignment`         | `fluidAssignment.ts` (generic over the model type) | done   |
| `param_bindings`, `formula_fields`, `geometry` | same names       | done   |
| `repeat`                   | `repeat.ts`                              | done   |
| `validate`                 | `validate.ts`, `validate/*`              | done   |
| `capillary`                | `capillary.ts`                           | done (`CapillaryNetwork` + `initial_node_wetness`) |
| `logic_runtime`            | `logicRuntime.ts`                        | done   |
| `controller_runtime`       | `controllerRuntime.ts`                   | done   |
| `solver`                   | `solver.ts`, `solver/*`                  | done (see "Solver port") |
| `transient`                | `transient.ts`, `transient/*`            | done (see "Solver port") |
| `continuation`             | `continuation.ts`                        | done   |
| `model_advisor`, `result_findings` | same names                       | done   |

### Other crates

| Rust                       | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `examples/*.fn`            | `src/ui/examples.ts` + builders          | exported (+ TS goldens in `crates/core/tests/golden/`) |
| `openflume-validation`     | `src/validation/*`, `scripts/*-report.ts`| wip — phase 1 done (all modules, tests, goldens) and solver-dependent tests live; phase 2: report generators |
| `openflume-cli`            | `python/bridge`, `scripts/serve.ts`, tools | done — `solve`, `validate`, `convert`, `examples`, `fluids`, `sweep`, `serve` (docs/cli.md); library layer shared with `openflume-python`. TODO: an `openflume report` subcommand over the `openflume-validation` report generators once their library API lands |
| `openflume-python`         | `python/`                                | done — PyO3 extension `openflume._openflume` (maturin, abi3), Python API kept, native sweeps; `bridge/`, `_bridge.py`, `hatch_build.py` and the Node dependency removed (docs/python.md). No sdist (see below) |
| `openflume-app`            | `src/ui`, `src/App.tsx`                  | done: phases A–D (state, platform, model editor, Setup, text/table views, native + web builds; component library + trust + authoring, 3D view, formula parity, provenance hash; running solves on a thread / web worker, results, charts, run history, solver diary, colour-by-result, time scrubber, inspect, `.runs.json`; parameter sweeps over the shared solver with promote and CSV / JSON export; the reacting-junction editor). Intentional non-ports (PNG chart export, the unused channel-context graph) are listed in `crates/app/README.md` |

### Deliberate deviations of `openflume-app`

The editor's user-facing differences are listed in `crates/app/README.md`
("Other deliberate differences from the TypeScript app"). Two are fixes of
bugs the TypeScript app had, found when the editor's ids were typed
(2026-12-16):

- **Paste rewrites formula references per namespace.** The TypeScript paste
  (and the first Rust port) merged the node, branch and conductor id maps
  into one map for `rewriteExpressionIds`, which matches ids whatever the
  accessor. Node and branch ids are separate namespaces, so when a pasted
  node and a pasted branch shared an id, `node('x')` was repointed at the
  branch's copy. The clipboard now looks each reference up in the map of
  its accessor's namespace (`state::store::clipboard`, test
  `a_pasted_formula_follows_each_reference_to_the_copy_of_its_own_kind`).
  Core's `rewrite_expression_ids` is unchanged (its callers pass a disjoint
  map).
- **Inspecting a canvas selection lists only its nodes.**
  `selectionInspect.ts` matched each canvas-selection id against branches
  and conductors too; the canvas selection holds node ids, so a branch or
  conductor sharing a selected node's id had its values listed as well
  (test `an_inferred_canvas_node_does_not_pull_in_a_same_id_branch`).
