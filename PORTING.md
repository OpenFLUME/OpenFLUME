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

- `tests/topology.rs` — 2 cases (`topology_consistency_with_validate_network`): pending `validate` port.
- `tests/closure_params.rs` — `validate_network_surfaces_closure_params_errors` (pending `validate`);
  4 Swamee–Jain plumbing cases (pending `components`: `darcy_friction_factor`, `Pipe`, `Bend`);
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

- `tests/param_bindings.rs` — pending: `validate` (3 cases of `validate_network_with_bindings`, plus the
  `validate_network == []` after the conduction-k case) and solver/transient (4 cases of `solver_equivalence`).
- `tests/geometry.rs` — 2 cases pending `validate` (`validateNetwork` filters of `axialPosition` errors).
- `tests/solid_properties.rs` — `validate_network_integration` pending `validate`.
- `tests/solid_property_time_varying.rs` — 16 stubs: validate (transient accepts / steady rejects time tables, the
  decoded-variants validate case), solver (`probe_thermal_subsystem`/`solve_steady` time-table defence, expression k in
  steady solves, thermal-subsystem Jacobian vs FD) and transient (expression cp enthalpy telescoping, time-table cp/k
  cadence, adaptive time-table landing / rejected trials).
- `tests/split_pipe.rs` — 3 solver stubs (10-way physics equivalence, elevation split mdot, heatedPipe outlet
  temperature). Every `validateNetwork(got) == []` assertion in `split_pipe.rs`, `repeat.rs` and the geometry/advisor
  tests already calls `validate::validate_network`, which is the stub: those become live when `validate` lands.
- `tests/result_findings.rs` — `shipped_examples_stay_quiet` pending the steady solver.
- `tests/fluid_assignment.rs` — `solver_context_cases` pending `solver::build_solver_context` (the `ctx.fluidAssignment`
  cases of `coreCleanup.test.ts` / `multiFluid.test.ts`).
- App port: `src/ui/tests/repeatGuardParity.test.ts` has a UI half (`analyzeRepeatSelection`,
  `analyzeSplitSelection`, `src/ui/repeatSelection.ts`): the rows are kept in `tests/repeat_guard_parity.rs` (execution
  half, with the UI input of each row in comments); port the UI half alongside `repeatSelection` with the same rows.

- `crates/core/tests/config.rs` — pending: `validate` port (`validate_network` is a
  stub returning no issues, `crates/core/src/validate/mod.rs`; replace it and
  re-enable):
  - `decode_and_validate_returns_semantic_validation_errors_for_well_formed_but_invalid_configs`
  - `rejects_prototype_keys_as_library_entries`
  - `accepts_a_library_entry_that_genuinely_owns_the_key_to_string`
- `crates/core/tests/text_projection.rs` — pending: `validate` port (`param_bindings` is ported;
  the first one only needs `validate` wired to call `resolve_network_parameters`):
  - `formula_bindings::surfaces_formula_resolution_errors_as_parse_errors_validation_phase`
  - `error_cases::full_validator_reports_a_dangling_endpoint_on_the_branch_line`
  - `error_cases::hands_out_a_work_in_progress_document_that_fails_solver_validation`
  - `error_cases::leaves_line_undefined_for_whole_document_semantic_errors`
  - `elevation::full_validator_reports_the_dangling_ref_under_a_derived_marker`
  The active tests next to them run the same scenarios against
  `parse_text_with_validator(…, &validate_references)` or an injected stand-in
  validator. Until `validate_network` is wired, `text::parse_text` and
  `config::decode_and_validate_network` hand out configs that have only passed
  decoding.

- Physics models (`dar_hartwig`, `tt_wf`, `fluid_front`, `combustion`, `chemistry`) — the pure
  correlations are tested now (`tests/dar_hartwig.rs`, `tt_wf.rs`, `fluid_front.rs`,
  `combustion.rs`, `reacting_flow.rs`, plus the TS cross-check `tests/physics_golden.rs`).
  The para-hydrogen inputs that the TS tests take from `RealFluid` are recorded in
  `tests/golden/lh2_properties.json` (`gen_lh2_properties.ts`; vapor lookup tabulated and
  linearly interpolated, `tests/support/lh2.rs`). Once real fluids land, the
  `evaluate_*` tests could switch to live properties; the recorded numbers stay valid as
  goldens. Still ignored:
  - `tests/dar_hartwig.rs` — the 2 `bit_identity_of_existing_models`
    cases (pending `solver` / `transient`); the LH2 chilldown smoke (pending `transient`). (The latch
    state machine and the 3 `conductor_plumbing` cases run on recorded LH2 properties.)
  - `tests/tt_wf.rs` — 5 `tt_wf_schema_validation` cases (pending `validate`). (The 2
    `evaluate_convection_h` cases run on recorded LH2 properties.)
  - `tests/fluid_front.rs` — 4 placeholder blocks: fixed-step, adaptive, reversal network runs
    (pending `transient`), schema validation (pending `validate`). (The 6 local heat-gate cases run on
    recorded LH2 properties.)
  - `tests/combustion.rs` — junction validation (pending `validate`), thruster / transient junction
    (pending `solver`, `transient`).
  - `tests/reacting_flow.rs`, `species_transport.rs`, `chemistry_sub_step_failure.rs` (pending
    `transient`/`solver`), `species_validation.rs`, `validate_reactions.rs` (pending `validate`):
    the TS cases are solver/validator-level; the chemistry model-level equivalents run in `reacting_flow.rs`.

### Pending: fluids / components / user components (this port)

Network-level cases stay as `#[ignore]` stubs naming the TS case; port their bodies when the
dependency lands.

- `tests/fluid_catalogue.rs` — `validate_network_with_the_full_catalogue` (5): pending `validate`.
- `tests/fluid_capabilities.rs` — `the_coolprop_backed_model_declares_…`: pending heos adapter (`RealFluid`).
- `tests/clamp_to_valid_ph.rs` (3) and `tests/mixed_eos.rs` (4): pending heos adapter (+ `validate`,
  solver, transient). The clamp algorithm itself is covered by the unit tests in `fluids::clamp`.
- `tests/components.rs::pending` (13): `components.test.ts`/`components2.test.ts` network cases
  (Bend/AreaChange/FlowSource/Regulator/gas-orifice/HeatedPipe networks): pending `solver`/`transient`.
  Their single-branch analogues are active, solved by bisection on the component's own momentum
  balance.
- `tests/dynamic_check_valve.rs` (2): transient network cases — pending `transient`.
- `tests/area_change_reversal.rs` (2), `tests/orifice_reverse_flow.rs` (5): pending `solver`/
  `transient` (+ heos adapter for the `realFluid` variants).
- `tests/rect_channel.rs` (5): Wheatstone bridge, single-channel results (`velocity`/`reynolds`),
  turbulent solve, zero-flow-secant bypass — `solver`; formula-bound geometry — `param_bindings`;
  geometry validation — `validate`.
- `tests/capillary_channel.rs` (18): all dynamic cases (`capillary::CapillaryNetwork`, `transient`),
  steady/Jacobian probes (`solver`), validation + text format (`validate`).
- `tests/cavitating_venturi.rs` (scientific; 6): validation (`validate`), N₂O network/transition cases
  (heos adapter). The component cases run against an analytic stand-in `RealFluidApi`.
- `tests/declarative_components.rs::pending` (5): `usercodeIntegration` solver cases and the
  `validation of declarative/user components` block.
- `HeatedPipe` seam: `components::heated_pipe::MiropolskiiPipeH`; `ConstructEnv::new` now passes
  `correlations::miropolskii_pipe_h` (the failing `miropolskii_pipe_h_stub` remains for component
  tests that must not need a fluid). `heated_pipe_miropolskii_branch_honours_…` is enabled in
  `tests/closure_params.rs`.
- Not ported (unrepresentable): TS "throws on an unknown component type" — the typed schema rejects
  `type: "banana"` at decode time.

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
- `tests/custom_correlation.rs` — pending `validate`: 6 validation cases; pending `solver`: literal-h
  equivalence, generic-scope solve, unknown-identifier solve, failing-expression solve,
  `build_solver_context` compile-once ×2 (use `Arc::ptr_eq` on `CustomExpressionCache` entries);
  pending `transient`: `t`-tracking transient. The compile-cache memoisation itself is tested directly.
- `tests/external_transport.rs` — pending `validate`: 9 validation cases; pending `solver` + heos adapter:
  the R21 wall-heated-tube solve. (The correlation-level promise runs on recorded R21.)
- `tests/chilldown_local_tsat.rs` (scientific) — 3 cases pending `transient` + heos adapter.
- Seams for the solver port: `correlations::NodeFluidLookup` (per-node fluid; implement it for
  `fluid_assignment::FluidAssignment<SharedFluid>` as `self.node(id).ok()`), `CorrelationCtx`
  (owned by the solver context; `update_darr_hartwig_latches` / `update_tt_wf_states` take
  `&mut CorrelationCtx`, `evaluate_convection_h` takes `&`), `CustomExpressionCache` (shared `Arc`,
  filled by `build_solver_context`), `ConvectionCorrelation::from_resolved` /
  `CorrelationConductor::from_resolved` (from a `ResolvedNetworkConfig` conductor).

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
| `solver::outer_cycle`      | `solver/outerCycle.ts`                   | done   |
| `js_compat` (new)          | JS `Math.*`/`%`/`String(n)` semantics    | done   |
| `fluids`                   | `fluids/*` (analytic models, mixtures, catalogue, clamps; `RealFluid` waits for `openflume-heos`) | done (except `RealFluid`) |
| `components`               | `components/*`, `componentFactory.ts`    | done (HeatedPipe boiling via seam, see below) |
| `correlations`             | `correlations/*`, `correlations.ts`      | done (solver/validate/transient-level tests pending, see below) |
| `dar_hartwig`, `tt_wf`, `fluid_front` | same names                    | done (model); correlation-wrapper/solver-level tests pending |
| `combustion`, `chemistry`, `constants` | `combustion/*`, `chemistry.ts`, `constants.ts` | done (model); junction/solver-level tests pending |
| `solid_properties`         | `solidProperties.ts`                     | done (solver-dependent tests pending) |
| `fluid_assignment`         | `fluidAssignment.ts` (generic over the model type) | done   |
| `param_bindings`, `formula_fields`, `geometry` | same names       | done (solver/validate tests pending) |
| `repeat`                   | `repeat.ts`                              | done (solver/validate tests pending) |
| `validate`                 | `validate.ts`, `validate/*`              | todo   |
| `capillary`                | `capillary.ts`                           | todo   |
| `logic_runtime`, `controller_runtime` | same names                    | todo   |
| `solver`                   | `solver.ts`, `solver/*`                  | todo   |
| `transient`                | `transient.ts`, `transient/*`            | todo   |
| `continuation`             | `continuation.ts`                        | todo   |
| `model_advisor`, `result_findings` | same names                       | done (solver example tests pending) |

### Other crates

| Rust                       | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `examples/*.fn`            | `src/ui/examples.ts` + builders          | exported (+ TS goldens in `crates/core/tests/golden/`) |
| `openflume-validation`     | `src/validation/*`, `scripts/*-report.ts`| todo   |
| `openflume-cli`            | `python/bridge`, `scripts/serve.ts`, tools | todo |
| `openflume-python`         | `python/`                                | todo   |
| `openflume-app`            | `src/ui`, `src/App.tsx`                  | todo   |
