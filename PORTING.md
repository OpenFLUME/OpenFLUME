# TypeScript → Rust port

Tracking document for the port of OpenFLUME from TypeScript to Rust. It is
deleted when the port is complete and the TypeScript tree is removed.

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
2. Goldens: before the TypeScript tree is removed, `scripts/rust-port/` dumps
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
- **Generated CEA tables**: `scripts/build-cea-tables.py` now emits
  `crates/core/src/combustion/cea_tables.rs` (it needs the `cea` package only to generate;
  `--check` byte-compares the committed file). The committed file was produced from the TS
  tables by `scripts/rust-port/cea_tables_from_ts.py` through the generator's emitter, and
  verified bit-identical (all 6600 numbers). The file is `#[rustfmt::skip]`.
- **Fluids and components** (`fluids`, `components`): `Arc<dyn FluidModel>` (`components::SharedFluid`),
  real-fluid-only API via `fluid.as_real() -> Option<&dyn RealFluidApi>` (no downcasting); fallible
  property methods return `FluidResult`. Components implement `BranchComponent`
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
  in TypeScript. Beyond the trait: `RealFluid::cache_sizes()` (`getFluidCacheSizes`), and the
  `RealFluidApi::{props_si_ph, props_si_pq, fresh_state_ph}` hooks the `solver::safe_props` cascade uses.
  `getFluidLimits(name)` / `clampToValidPH(name, …)` / `getSatProps(name, …)` become methods on the fluid
  (`as_real().limits()`, `clamp_to_valid_ph`, `saturation_properties`). The TS fresh-`AbstractState` retries on
  "abort / out of bounds" errors are kept (an abort-class error replaces the pooled state and re-flashes) but no
  `openflume-heos` error carries those words. Cross-check: `tests/real_fluid_golden.rs`
  (`golden/real_fluid_cases.json`, `gen_real_fluid_cases.ts`): agreement with the TS `RealFluid` ~1e-12 relative
  (bars 1e-9 / derivatives 1e-8 / near-critical 1e-7). Throughput: `cargo run --release -p openflume-core
  --example bench_real_fluid` vs `npx tsx scripts/rust-port/bench-real-fluid-state-ph.ts`.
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

Ported tests that are ignored until a dependency lands (remove the line when
re-enabled):

- `tests/closure_params.rs` — 4 Swamee–Jain plumbing cases (pending `components`: `darcy_friction_factor`, `Pipe`, `Bend`);
  4 end-to-end cases (pending `transient`, `solver::build_solver_context`; `solid_properties` is ported).
  `structural_exclusion…` now asserts smuggled keys are rejected at decode (the persisted `schema::ClosureParams` is
  `deny_unknown_fields`; the TypeScript resolver dropped them silently).
  (The 4 convection plumbing cases run against recorded real-fluid properties, with `*_live` twins
  `#[ignore = "pending: heos adapter"]`; the `H_RELAX`/`FALLBACK_H_FLOOR` assertions are in the
  structural-exclusion case.)
- `tests/outer_cycle.rs` — `fires_on_a_periodic_outer_orbit_and_leaves_the_result_bit_identical`: pending `transient`.
- `tests/diagnostics.rs` — slow chilldown baseline (pending `transient`; stays `#[ignore = "slow: …"]`).
  (`h_floor_clamp_counter_fires_when_the_clamp_binds…` runs on recorded properties + a `_live` twin.)
- The `defineComponent compiler` block of `usercode.test.ts` is ported (rewritten for Rhai) in
  `tests/usercode_sandbox.rs`.

- `tests/param_bindings.rs` — solver/transient: 4 cases of `solver_equivalence`.
- `tests/solid_property_time_varying.rs` — 13 stubs: solver (`probe_thermal_subsystem`/`solve_steady` time-table defence,
  expression k in steady solves, thermal-subsystem Jacobian vs FD) and transient (expression cp enthalpy telescoping,
  time-table cp/k cadence, adaptive time-table landing / rejected trials). The validate cases are live.
- `tests/split_pipe.rs` — 3 solver stubs (10-way physics equivalence, elevation split mdot, heatedPipe outlet
  temperature). Its `validate_network(got) == []` assertions (and those of `repeat.rs`, geometry, advisor) are live.
- `tests/result_findings.rs` — `shipped_examples_stay_quiet` pending the steady solver.
- `tests/fluid_assignment.rs` — `solver_context_cases` pending `solver::build_solver_context` (the `ctx.fluidAssignment`
  cases of `coreCleanup.test.ts` / `multiFluid.test.ts`).
- App port: `src/ui/tests/repeatGuardParity.test.ts` has a UI half (`analyzeRepeatSelection`,
  `analyzeSplitSelection`, `src/ui/repeatSelection.ts`): the rows are kept in `tests/repeat_guard_parity.rs` (execution
  half, with the UI input of each row in comments); port the UI half alongside `repeatSelection` with the same rows.

- Physics models (`dar_hartwig`, `tt_wf`, `fluid_front`, `combustion`, `chemistry`) — the pure
  correlations are tested now (`tests/dar_hartwig.rs`, `tt_wf.rs`, `fluid_front.rs`,
  `combustion.rs`, `reacting_flow.rs`, plus the TS cross-check `tests/physics_golden.rs`).
  The para-hydrogen inputs that the TS tests take from `RealFluid` are recorded in
  `tests/golden/lh2_properties.json` (`gen_lh2_properties.ts`; vapor lookup tabulated and
  linearly interpolated, `tests/support/lh2.rs`). `RealFluid` has landed, so the
  `evaluate_*` tests could switch to live properties; the recorded numbers stay valid as
  goldens. Still ignored:
  - `tests/dar_hartwig.rs` — the 2 `bit_identity_of_existing_models`
    cases (pending `solver` / `transient`); the LH2 chilldown smoke (pending `transient`). (The latch
    state machine and the 3 `conductor_plumbing` cases run on recorded LH2 properties.)
  - `tests/tt_wf.rs` — none (schema validation is live; the 2 `evaluate_convection_h` cases run on recorded LH2
    properties).
  - `tests/fluid_front.rs` — 4 placeholder blocks: fixed-step, adaptive, reversal network runs and the
    no-`fluidFront`-field backward-compatibility solve (pending `transient`); schema validation is live. (The 6 local heat-gate cases run on
    recorded LH2 properties.)
  - `tests/combustion.rs` — thruster / transient junction (pending `solver`, `transient`); junction
    validation is live.
  - `tests/reacting_flow.rs`, `species_transport.rs`, `chemistry_sub_step_failure.rs` (pending
    `transient`/`solver`): the TS cases are solver-level; the chemistry model-level equivalents run in
    `reacting_flow.rs`. `species_validation.rs` and `validate_reactions.rs` are live.

### Pending: real fluids (`RealFluid` port)

- `tests/real_fluid.rs` (scientific) — 5 network cases (water pipe network, N₂ orifice ×2, N₂ tank blowdown vs RK4,
  CO₂ energy mixing: `solver`/`transient`), the two-phase error through solver init (`solver`), 3 `validate` cases.
- `tests/real_fluid_kinetic_energy.rs` (3) and `tests/real_fluid_transonic.rs` (4): whole-network solves — `validate`,
  `solver`, `transient`. `tests/property_fallback_certification.rs` (3): `solveStateStep` certification — `solver`
  (the cascade itself is `tests/safe_props.rs`).
- `tests/real_fluid_golden.rs::exactly_at_the_critical_pressure_agrees_with_typescript` (ignored, a finding in
  `crates/heos`): at a pressure bit-equal to `p_critical()` the HmassP flash refuses (Nitrogen, ParaHydrogen, Methane …)
  or silently returns `T = Tc` for a hotter state (Water); one ulp above it is exact again. Re-enable when heos
  handles `p == p_critical` (the adapter routes `P >= Pc` to the same flash the TypeScript used).
- The `evaluate_*` cases of `dar_hartwig.rs` / `tt_wf.rs` could now switch from the recorded LH2 tables to live
  `RealFluid("ParaHydrogen")` properties (the tables stay valid as goldens); `closure_params.rs`'s HeatedPipe case still
  waits for `correlations`.

### Pending: fluids / components / user components (this port)

Network-level cases stay as `#[ignore]` stubs naming the TS case; port their bodies when the
dependency lands.

- `tests/mixed_eos.rs` (3 solves): pending `solver`, `transient`; the unlike-EOS validation cases are live.
  (`clamp_to_valid_ph.rs` and `fluid_capabilities.rs` are live on `RealFluid`.)
- `tests/components.rs::pending` (13): `components.test.ts`/`components2.test.ts` network cases
  (Bend/AreaChange/FlowSource/Regulator/gas-orifice/HeatedPipe networks): pending `solver`/`transient`.
  Their single-branch analogues are active, solved by bisection on the component's own momentum
  balance.
- `tests/dynamic_check_valve.rs` (2): transient network cases — pending `transient`.
- `tests/area_change_reversal.rs` (2), `tests/orifice_reverse_flow.rs` (5): pending `solver`/
  `transient` (the `realFluid` variants need `RealFluid`, now available).
- `tests/rect_channel.rs` (4): Wheatstone bridge, single-channel results (`velocity`/`reynolds`),
  zero-flow-secant bypass, the formula-bound-geometry solve — `solver`.
- `tests/capillary_channel.rs` (16): all dynamic cases (`capillary::CapillaryNetwork`, `transient`),
  steady/Jacobian probes (`solver`). Validation and text format are live. `capillary.rs` holds only
  `initial_node_wetness` so far (needed by validation); the dynamic `CapillaryNetwork` (meniscus events,
  fill-state advance, `commit`/`onNodeWetted`) lands with the solver/transient port.
- `tests/cavitating_venturi.rs` (scientific; 4): the three N₂O network cases (`solver`); validation
  is live; the N₂O transition-smoothness case runs on `RealFluid`. The component cases run against an analytic stand-in `RealFluidApi`.
- `tests/declarative_components.rs::pending` (4): `usercodeIntegration` solver cases (the validation block,
  and `logic validation additions`, are live).
- `HeatedPipe` seam: `components::heated_pipe::MiropolskiiPipeH`; `ConstructEnv::new` now passes
  `correlations::miropolskii_pipe_h` (the failing `miropolskii_pipe_h_stub` remains for component
  tests that must not need a fluid). `heated_pipe_miropolskii_branch_honours_…` is enabled in
  `tests/closure_params.rs`.
- Not ported (unrepresentable): TS "throws on an unknown component type" — the typed schema rejects
  `type: "banana"` at decode time.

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
`ExpressionError` on an unknown id). Solver-driven lifecycle cases (steady/transient/adaptive `usercodeIntegration`
blocks) are pending; the runtime semantics are covered directly by `tests/logic_runtime.rs`.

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

- Live twins, all `#[ignore = "pending: heos adapter"]` (use `support::corr::live`, i.e.
  `create_fluid_model(RealFluid, …)`; they run unchanged once the adapter is wired into
  `fluids::create_real_fluid`): `tests/correlations.rs` (k spot checks ×2, DB hand calc, custom≡DB,
  Miropolskii hand calc ×2, single-phase fallback), `tests/closure_params.rs` (`*_live` ×4),
  `tests/diagnostics.rs` (`h_floor_…_live`). When the adapter lands, also regenerate nothing: the
  recordings stay valid as TS goldens.
- `tests/correlations.rs` (scientific) — pending `solver`: DB steady solve, custom≡DB solve, two-phase
  Miropolskii solve, liquid-phase Miropolskii solve, constant-h series solve; pending `transient`:
  mini chilldown.
- `tests/custom_correlation.rs` — validation cases are live; pending `solver`: literal-h
  equivalence, generic-scope solve, unknown-identifier solve, failing-expression solve,
  `build_solver_context` compile-once ×2 (use `Arc::ptr_eq` on `CustomExpressionCache` entries);
  pending `transient`: `t`-tracking transient. The compile-cache memoisation itself is tested directly.
- `tests/external_transport.rs` — pending `solver` + heos adapter: the R21 wall-heated-tube solve (the 9
  validation cases are live in `tests/external_transport_validation.rs`). (The correlation-level promise runs on recorded R21.)
- `tests/chilldown_local_tsat.rs` (scientific) — 3 cases pending `transient` + heos adapter.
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
  `solve_steady` / `solve_transient` (currently `Err("pending: solver port")`) at `openflume_core::solver` /
  `transient`; then remove the `#[ignore]`s.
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

Pending (ignored `pending: solver port` / `pending: transient port`; 34 cases, bodies complete):

- `tests/a1_engine.rs` — 2: baseline + balanced engine (`solve_a1`, `balance_a1`).
- `tests/mrs_radiator.rs` — 3: panel/leg solves (heat/mass closure, hand-calc agreement, tolerance ladder, TP1A chain).
- `tests/schumann_conjugate.rs` — 4 (transient): fast configuration, first-order convergence ×2, N ≥ 60 round-off-floor exit.
- `tests/cavitation_hord.rs` (scientific) — 3: closure solves (+ a comparison with the TS solve in the golden).
- `tests/choked_flow.rs` (scientific) — 7: nozzle regimes ×5, orifice ×2 (`predict`).
- `tests/microfluidics.rs` (scientific) — 10: Vasilakis ×2, Tan–Takeuchi, Guermonprez, Reis ×3 (steady); Lee ×3 (transient).
- `tests/tank_self_pressurization.rs` (scientific) — 5 (transient; one compares with the TS solve in the golden).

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

`openflume-heos` ports CoolProp `a3c74302` (pure and pseudo-pure fluids, PT,
HmassP, PSmass, PUmass, DmassT, DmassUmass, PQ, QT inputs, transport,
surface tension, melting lines). Fluid data: `crates/heos/data/fluids.bin`
(`scripts/rust-port/heos-pack-fluids.mjs`). Reference tables:
`scripts/rust-port/heos-reference.mjs` → `crates/heos/tests/reference/`; key
fluids in the fast tier (`tests/reference_key.rs`), all fluids under
`--features scientific` (`tests/reference_all.rs`). Accepted deviations from
coolprop-wasm are listed with their evidence in
`crates/heos/tests/common/mod.rs` (`exception`, `WASM_ONLY_FAILURES`).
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
| `correlations`             | `correlations/*`, `correlations.ts`      | done (solver/validate/transient-level tests pending, see below) |
| `dar_hartwig`, `tt_wf`, `fluid_front` | same names                    | done (model); correlation-wrapper/solver-level tests pending |
| `combustion`, `chemistry`, `constants` | `combustion/*`, `chemistry.ts`, `constants.ts` | done (model); junction/solver-level tests pending |
| `solid_properties`         | `solidProperties.ts`                     | done (solver-dependent tests pending) |
| `fluid_assignment`         | `fluidAssignment.ts` (generic over the model type) | done   |
| `param_bindings`, `formula_fields`, `geometry` | same names       | done (solver tests pending) |
| `repeat`                   | `repeat.ts`                              | done (solver tests pending) |
| `validate`                 | `validate.ts`, `validate/*`              | done   |
| `capillary`                | `capillary.ts`                           | wip (`initial_node_wetness` only; `CapillaryNetwork` with solver/transient) |
| `logic_runtime`            | `logicRuntime.ts`                        | done (solver-driven lifecycle cases pending) |
| `controller_runtime`       | `controllerRuntime.ts`                   | todo   |
| `solver`                   | `solver.ts`, `solver/*`                  | todo   |
| `transient`                | `transient.ts`, `transient/*`            | todo   |
| `continuation`             | `continuation.ts`                        | todo   |
| `model_advisor`, `result_findings` | same names                       | done (solver example tests pending) |

### Other crates

| Rust                       | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `examples/*.fn`            | `src/ui/examples.ts` + builders          | exported (+ TS goldens in `crates/core/tests/golden/`) |
| `openflume-validation`     | `src/validation/*`, `scripts/*-report.ts`| wip — phase 1 done (all modules, solver-free logic, tests, goldens); phase 2: report generators + solver-dependent tests |
| `openflume-cli`            | `python/bridge`, `scripts/serve.ts`, tools | todo |
| `openflume-python`         | `python/`                                | todo   |
| `openflume-app`            | `src/ui`, `src/App.tsx`                  | todo   |
