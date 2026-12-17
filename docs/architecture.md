# Architecture

## Scope

OpenFLUME is a Rust workspace. The solver library is `openflume-core`; the same code is distributed as

- the **editor** (`openflume-app`, egui/eframe): a native desktop application and a WebAssembly web build that runs entirely in the browser;
- the **`openflume` command line** (`openflume-cli`, [cli.md](cli.md)), which also serves the web build and a component directory;
- the **`openflume` Python package** (`openflume-python`, [python.md](python.md)), a PyO3 extension over the same core.

None of the front ends contains solver physics: they decode a model, call the core, and present its results, so a model gives the same answer in all of them. Use the library from this repository (a path or git dependency on `crates/core`; see [user manual §5.5](user-manual.md#_5-5-using-the-core-as-a-library)).

The product is a solver library with an editor around it. Research validation material informs numerical confidence but is not a runtime dependency or a promise that every research configuration is a supported product workflow.

The physical scope is lumped-parameter network flow. Branch momentum is an
algebraic pressure-drop relation by default. With `settings.momentumFlux` and
`settings.kineticEnergy` enabled, the solver closes quasi-1-D compressible
duct flow (Fanno friction choking, Rayleigh thermal choking, seeded
converging–diverging nozzles) for any fluid model; sonic physics at
restrictions is also available as point closures (`orifice` with $Y(r,\kappa)$,
`cavitatingVenturi`). Supersonic shock capture, Rankine–Hugoniot jumps, and
distributed acoustic wave propagation (water hammer) are out of scope;
[user manual §1.7](user-manual.md) is the authoritative list. Features that
need a resolved compressible momentum equation or a shock-capturing
discretization are a solver-class change, not an incremental component.

## Development rules

### Dependency direction (the crate graph)

```
openflume-heos          pure-Rust Helmholtz EOS + transport (CoolProp HEOS-compatible), fluid data embedded
      ▲
openflume-core          schema, .fn text, fluids, components, correlations, solvers, validation of networks, user code, variants
      ▲
      ├── openflume-validation   digitized experimental data, comparison metrics, report generators (V&V)
      ├── openflume-cli          the `openflume` binary and its library layer (model loading, --set, sweeps, serve)
      │         ▲
      │         └── openflume-python   PyO3 extension for the `openflume` Python package (shares the CLI's library layer)
      └── openflume-app          egui/eframe editor (native + wasm32 web build)
```

Dependencies point inward:

1. `openflume-heos` depends on nothing in the workspace. It is also usable on its own (`HeosState`, `InputPair`).
2. `openflume-core` owns the schema, the `.fn` text projection, fluid and component models, correlations, the steady and transient solvers, network validation, the sandboxed user-code engine and variants. It must never depend on UI, CLI, Python or validation code.
3. `openflume-cli` is a thin front end over the core: its library layer (`openflume_cli`) holds model loading, `--set` path assignment, validate-then-solve, sweeps, property evaluation by name, the example registry and the HTTP server; the `openflume` binary is a clap front end. `openflume-python` depends on the same library layer, so the CLI and Python cannot drift.
4. `openflume-app` is split inside: `state` (everything the editor decides: what a click does to the model, what is undoable, what is dirty, what is valid; no egui imports, no I/O except through a `Storage` trait), `platform` (persistence, file dialogs, solver backends; one implementation per target), and `ui` (egui presentation). `ui` → `state`, `platform` → `state`, `state` → `openflume-core`. See [`crates/app/README.md`](../crates/app/README.md).
5. `openflume-validation` evaluates scientific claims; production code must never import fitted outcomes or test data from it. A core test that needs digitized experimental data is a validation-crate test.

Workspace-wide, `unsafe` is forbidden (`unsafe_code = "forbid"`), and `cargo clippy --workspace --all-targets -- -D warnings` must be clean. Errors are typed (`thiserror`), and library code does not panic on user input.

### Adding a branch component

`crates/core/src/components/registry.rs` constructs the runtime component for every member of the schema's `BranchComponent` enum in one `match` that is exhaustive: adding a variant to the enum without a registry arm (or an arm for a variant the enum lacks) is a compile error, and there is no runtime "unknown type" path that could silently substitute a resistance. An arm builds the component from its own, fully narrowed config and says whether the branch carries fluid inertia.

A component implements the `BranchComponent` trait. Its pressure drop is written once, generic over the `Scalar` trait (`f64` and the dual number), as `drop_generic<S: Scalar>`; `pressure_drop` and `pressure_drop_dual` both call it, and a component that cannot supply derivatives returns `false` from `supports_dual()`, which makes the solver use a finite-difference Jacobian column. Stateful components implement `advance_state`, `snapshot_state` and `restore_state`.

A new component also needs its schema name and formula-bindable fields (`ComponentKind` in `schema/branches.rs`: the `kind()`, `as_str()` and `bindable_fields()` matches are exhaustive, so the compiler asks for them), its stored numeric fields for `branch('id')` formulas (`BranchComponent::stored_fields`), and entries in the per-type chains that are still separate from the registry (see "Known structural debt"): semantic validation (`validate/branches.rs`) and the editor's inspector and palette.

### Public API and internal APIs

The supported source-level API of each crate is what its `lib.rs` exports and documents:

- `openflume-core`: `schema` (`NetworkConfig` and the result types, persisted with camelCase field names), `config` (`decode_network_config`, `decode_and_validate_network`), `text` (`parse_text`, `serialize_text`), `validate` (`validate_network`), `solver::solve_steady`, `transient::solve_transient`, `continuation`, `variants`, `fluids` (`FluidModel`, `create_fluid_model`, the catalog) and the component constructors. [User manual §5.5](user-manual.md#_5-5-using-the-core-as-a-library) shows the entry points in checked examples (`crates/core/examples/library_*.rs`).
- `openflume-heos`: `Fluid`, `HeosState`, `InputPair`, `Param`, `catalogue()`, with typed `HeosError`s.
- `openflume-cli` (`openflume_cli`): the shared model/solve/sweep layer the command line and the Python extension use.
- `openflume-validation`: the data sets, metrics and `reports::{list, run, check_report}`.

Diagnostics, closure internals, dual-number paths, the `perf` and `diagnostics` instrumentation (thread-local: record, snapshot and reset on the thread that runs the solve), low-level state steps and user-code compilation are advanced APIs that may evolve with the solver. Front ends that must stay responsive should run solves off their UI thread through the solver runner (see "Solver execution") rather than on it.

### Test tiers

[Test tiers](testing-slow.md) lists the fast, scientific and slow tiers, the
report check and what CI runs. Membership is by test target (and by
`#[ignore]` inside a target), not by test-name filters, so it is reviewable:
a new expensive file is declared with `required-features = ["scientific"]`
deliberately. A test name keeps the meaning of the case it checks, and a
numerical claim in a test states its reference, tolerance and units. A
tolerance is never widened to make a test pass; the cause is found, or the
disagreement is recorded as a finding.

`crates/*/tests/golden` holds results of the 0.4.1 solver. They are
regression evidence and are not regenerated; the
[verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md) lists
the bars and every exemption.

### Research and product boundary

Validation corpora, literature comparisons, calibration studies, and
high-cost parameter sweeps establish evidence and expose limitations. They
must not silently tune runtime defaults to a single experiment. Product
defaults require broad physical justification, regression coverage, and clear
failure behavior. Published-reference accuracy is scoped to the documented
configuration and assumptions, not a general certification claim.

### Multiple fluids

A network has one required default `fluid` plus optional named extras in
`fluids`. A node owns its fluid (`nodes[].fluid` names an extra, or omitted
means the default); a branch inherits from its endpoints and may connect two
nodes only when they resolve to the same named fluid. Unlike fluids do not mix
at a junction: the only coupling allowed is heat through solids. EOS classes
may differ between continua. Further multi-fluid work should keep fluid-property
access explicit in solver context, avoid hidden global fluid state, and move
user-component fluid access, conservation equations, solver-runner serialization,
validation, and result provenance together.

Fluids are `Arc<dyn FluidModel>` (`components::SharedFluid`, `Send + Sync`).
Every query is a method on the trait, including those only an equation of state
can answer (saturation bundles, the P–h envelope clamp, dual-number `statePH`,
reporting bundles); a model declares what it supports as `FluidCapabilities`
flags (`two_phase`, `enthalpy_state`, `saturation`, `bounded`, `derivatives_ph`,
`dual_pt`), answers an unsupported query with `FluidError::Unsupported` (the
clamps pass through), and the solver dispatches on the flags, never on the
concrete type. The one `as_any()` downcast left in production code rebuilds the
analytic `IdealGas` from a new combustion-gas state
(`solver/step/outer_coupling.rs`); it is
not a property query. A `RealFluid` keeps its caches (the fused
`(P, h)` entry, saturation bundle and slopes, surface tension) per instance,
bounded and sharded, and checks a `HeosState` out of a pool for every flash, so
flashes never run under a lock and threads sharing one instance scale.

## Configuration lifecycle

`NetworkConfig` (`openflume_core::schema`) is the persisted model contract.
Configurations are created by the editor (canvas, table, or the text
projection `openflume_core::text`) or loaded from a `.fn` text file or JSON,
decoded and validated before solving, and handed to the solver by reference
(or cloned into a worker). The solver builds runtime context and mutable solve
state without mutating the saved model. Results are separate objects; editing
invalidates stale results.

Every solve passes through the same pipeline, and there is no path that reaches
a solver without decoding and validation:

```
untrusted input (.fn text, JSON, Python dict)
  → config::decode_network_config          structural decode; version 2 only; unknown fields rejected
  → param_bindings::resolve_network_parameters   formula bindings resolved to numbers
  → validate::validate_resolved_network    semantic validation (fluid, nodes, solids, species, settings,
                                           branches, conductors, logic, controllers, library, closure params)
  → solver::solve_steady / transient::solve_transient
```

`text::parse_text`, `config::decode_and_validate_network` and the CLI's
validate-then-solve run the decode and validation stages for you; the solver
entry points also resolve bindings themselves as defense in depth.

`meta.version` is the schema version marker (2, the only accepted version,
`SUPPORTED_CONFIG_VERSION`). Changes to persisted fields must update
validation, examples, tests, and the schema documentation in
`docs/user-manual.md` §3, which is authoritative for field
names, types, and constraints. The persisted types serialize with camelCase
field names, which are the user-facing contract. A breaking persisted change
requires an explicit migration strategy before the version is advanced.

Because the model is typed, structure that the type cannot represent (an
unknown field, a missing required field, a wrongly typed leaf, an unknown
component `type`) is a decode error carrying its path rather than a validation
message; ranges, duplicate ids and cross-references remain `validate_network`'s
job.

## Simulation variants

`config.variants` holds named alternatives to the network in the file, each a
sparse patch rather than a copy, so base edits keep flowing into every variant
that does not override them. `openflume_core::variants` owns the pure functions,
which are exact inverses over the shapes the editor can produce:

- `apply_variant(base, spec)` / `resolve_variant` — removals, then field
  overrides, then additions; `variants` is stripped from the output, so a
  resolved config is an ordinary solvable model and the solver never learns
  variants exist. Patch targets the base no longer has are skipped and reported
  (`dangling_ids`), never an error: base edits and variant patches are authored
  independently, so dangling references are ordinary and must not prevent a
  model from opening.
- `diff_variant(base, resolved)` — the inverse, used to record edits made while
  a variant is active. Every top-level key the editor can change is
  representable: `settings` field-wise, `fluid` whole, the remaining document
  fields whole via `patch.fields`, and the four entity arrays per element.
  Deletions are recorded as `null` (JSON-safe; `null` is otherwise illegal in
  a config). `meta` is the one exception — it names the file, so it always
  edits the base.

The editor's `state::Store` keeps this split in one place. `base` is the file
(base network plus variant list) and is what the `.fn` text, Save, and the
autosave all describe; `config` is the resolved active variant and is what every
panel, the canvas, and the solver read. Every mutation goes through
`commit_config`, which routes an edit to the base or into the active variant's
patch depending on which is active, and while a variant is active it
re-derives `config` from the recorded patch rather than trusting the edited
object, so the invariant `config == apply_variant(base, active_variant)` holds
after every commit (`Store::check_invariants` asserts it, and the tests call it
after every action) and an unrepresentable edit can never be displayed as
though it were saved.

Variants are authorship, not numerics: they are excluded from the provenance
hash (like `notes`), so adding one cannot stale another's results. Entity
array ORDER is excluded from that hash for the same reason — two configs that
differ only in the order elements are listed describe the same network, so
reordering the project outline must not invalidate a pinned baseline.

Results are scoped to the model that produced them: each run record carries a
`variant_id`, the ring-buffer cap (10) applies per variant, and every wholesale
model replacement clears the history. Ownership is captured when a run STARTS
(`run_controller` snapshots the active variant and the store's document token
alongside the config), not when it completes: a solve is asynchronous and the
user may switch variants or load another model meanwhile. A completion whose
variant is no longer active is filed silently under its owner; one whose
document has been replaced is dropped rather than written into the new
document's history. Results are not written to the `.fn` file —
`state::runs_file` mirrors them into the platform storage and exports a
portable `<model>.runs.json` sidecar. The mirror is keyed on the document token
(a session identity minted on wholesale replacement and persisted beside the
autosave), not on the config hash: the hash moves on every edit while the
mirror is rewritten only when the history changes. Each record carries
its own hash, so restored runs show as stale exactly as they would when
selected live.

## Text projection (`openflume_core::text`)

`openflume_core::text` is the bidirectional text projection of the canonical
`NetworkConfig`: `serialize_text` renders a config as a line-oriented `.fn`
document and `parse_text` parses one back. It exists so a network is a
reviewable, diffable, hand-editable text artifact rather than an opaque JSON
blob.

- Layering: the projection lives in the core, depends on the schema and the `decode_network_config` / `validate_network` boundary pipeline (which it runs after structural assembly), and never on a front end. The editor (the `.fn` save/load path and the Text tab), the CLI and the Python package all consume it, so the format stays usable from any host.
- The `.fn` save format uses one record per line (`network`, `node`, `solid`, `branch`, `conductor`, `group`, `note`, plus singleton field lines — `settings`, `fluid`, `fluids`, `closureParams`, `species`, `registers`, `logic`, `controllers`, `junctions`, `componentLibrary`, `variants`), LF newlines, and strict JSON for all values and data payloads. The projection is lossless: parsing serialized output reproduces the config exactly, including canvas geometry, group membership, and the absent-vs-empty distinction for the optional entity arrays. Fluid and solid `@ (x, y)` coordinates are canvas pixels. Physical meters are `position {x,y,z}` inside the data payload (a third `@` coordinate is read as `position.z`). Parsing is strict and does not panic on malformed input: malformed input yields `ParseError` entries with line numbers and a `stage` (`Syntax` / `Decode` / `Validate`), and decode/validation failures are attributed to the offending line where possible. `serialize_text_with_line_map` also returns the line range of every record.
- Two boundaries come out of one parse. `ParseResult.document` is the EDITING boundary: present when the text decodes to a `NetworkConfig` whose ids are unique and whose element references resolve (`validate_references`), regardless of whether the solver would accept it — a saved model with no boundary node yet must reopen, because Save never refused to write it. `ParseResult.config` is the SOLVING boundary: present only when there are no errors at all. File load uses the former and the editor surfaces the remaining validation issues; the Text tab and every solve path use the latter.
- The text is SI-only; numbers are always written and read in raw SI units with no unit labels. The `preset` option exists for unit-preset compatibility but is accepted and ignored, so SI values round-trip bit-exactly regardless of the display preset.

## Solver execution

A solve is a blocking, synchronous call into the core; it cannot be suspended
halfway and resumed. Every front end therefore runs it where blocking is
acceptable and keeps the cancel and progress contract the same:

- **Cooperative cancellation.** `solver::CancelToken` is a shared flag. The
  solver checks it once per Newton iteration (and per outer iteration or time
  step); a canceled solve returns its partial trajectory with
  `aborted: true`. Progress callbacks (`SteadyOptions::on_progress`,
  `TransientOptions::on_progress`) carry the partial trajectory.
- **The editor's `SolverRunner`** (`crates/app/src/state/solver_runner.rs`) is
  the job queue every solve goes through. It owns the rules that do not depend
  on where a solve executes — one job at a time, job ids so a late event of a
  finished job can never be mistaken for the current one, and a uniform event
  vocabulary (`Progress`, `Done`, `Error`, `Cancelled`; exactly one terminal
  event per job) — and delegates execution to a `SolveBackend`:

  | backend | where the solve runs | cancel |
  | --- | --- | --- |
  | native `ThreadBackend` | one `std::thread` (64 MiB stack) per job; events through an `mpsc` channel | cooperative (`CancelToken`); a canceled transient returns its partial trajectory |
  | web `WorkerBackend` | a dedicated Web Worker running this crate's own wasm (`openflume-worker`); the config and messages are JSON strings | hard stop: the worker is terminated and respawned on the next run, because the solve loop cannot observe a posted message mid-iteration without `SharedArrayBuffer` (which would need cross-origin isolation headers) |
  | `InlineBackend` | the calling thread, to completion inside `spawn` | none; used by tests and the headless UI harness |

  Progress is throttled to 10 Hz in `execute_solve`. The worker is created
  lazily on the first Run (the first solve of a page pays the instantiation of
  the wasm module), and it is the only place a web solve happens. This boundary
  protects UI responsiveness, not security.
- **The command line and Python** call the core directly. The CLI cancels on
  Ctrl-C through the token; the Python extension runs each solve on a worker
  thread, releases the GIL, polls signals every 50 ms and trips the token on
  Ctrl-C.
- **Embedded components.** The whole config, including any `componentLibrary`
  source, reaches the solver. Validation only syntax-checks that source;
  referenced definitions actually run when the solver builds its context, in the
  sandboxed engine described under "Extension trust".

### Solver step structure

`solver::step` converges ONE state (a steady state, or one implicit transient
step) with a nested iteration: an outer Picard loop around an inner Newton
solve. Its module documentation (`crates/core/src/solver/step/mod.rs`) is the
top-to-bottom description of the algorithm: unknowns and residual rows per
unknown kind, the outer loop and its convergence test (with units), the Newton
iteration, the Jacobian, globalization, the exit conditions and what each
returns. The code is organized by algorithmic stage, one file each:

| file (`crates/core/src/solver/step/`) | stage |
| --- | --- |
| `retry_cascade.rs` | `solve_state_step`: the retry cascade and the property-failure guard |
| `attempt_setup.rs` | resolved settings, warm-start vector, flow-scaled mass rows |
| `outer_loop.rs` | one attempt: `OuterLoop`, its iteration and its exits |
| `inner_newton.rs` | the Newton iteration and its exits (`InnerExit`) |
| `newton_system.rs`, `globalization.rs` | the scaled linear system; trust region, line search, pseudo-transient continuation |
| `outer_coupling.rs`, `real_fluid_energy.rs`, `legacy_energy.rs`, `species.rs`, `node_properties.rs` | what the outer loop updates between inner solves |
| `convergence.rs`, `certification.rs`, `limit_cycle.rs` | certification, stall detection, soft convergence, limit-cycle short-circuit |
| `thresholds.rs`, `options.rs` | the calibrated thresholds; options and result types |

The residual R(x) and its two Jacobian builders are in `solver/kernel.rs`
(`mass_rows`, `momentum_rows`, `energy_rows`); transient time stepping is in
`transient/{mod,fixed,adaptive}.rs`.

## Exploration sweeps

Parameter sweeps exist in two places.

- **Command line and Python**: `openflume sweep` (`openflume_cli::sweep`) and
  `openflume.sweep` solve a model over parameter values, in parallel on native
  threads. A parameter is a path into the persisted JSON model
  (`branches[o].component.cd`); each case is the base model with that case's
  values applied, decoded, validated and solved independently, so an invalid or
  non-converged case is reported in its row and does not stop the others. See
  [cli.md](cli.md#sweep) and [python.md](python.md#parallel-sweeps).
- **The editor's Sweep tab** (`state::sweep`) keeps a session-only store of
  sweep jobs. A job's only read of the document is a config snapshot taken at
  creation, and its only write back is the explicit Promote action, which
  creates a saved variant carrying the swept field as its patch. Jobs run
  sequentially through the same `SolverRunner` queue as manual runs, so Run
  and a sweep never overlap, and pass the same preflight (embedded-component
  trust, then semantic validation): no path reaches embedded user code without
  that gate. A job whose frozen base fails preflight is marked failed before
  any solve starts.

## Convergence diaries

`state::convergence_diary` (in `openflume-app`) is a pure, store-free domain
core that turns the evidence already crossing the solver boundary (the
throttled progress reports plus the final `SteadyResult` / `TransientResult`)
into a bounded, deterministic, wall-clock-free run diary. It adds no solver
instrumentation: steady events are gated on residual-decade
crossings, transient events on end-time quartiles and observed dt changes, and
outcomes are derived strictly from result flags (`converged` / `aborted` /
`user_terminated`, end-time reached). As a result, the diary can explain but
never contradict the result.

- Retention is hard-capped (`DIARY_EVENT_CAP`, 200) with a tiered eviction policy (lifecycle anchors and warnings outlive routine info) and exact accounting: `emitted = retained + dropped + coalesced` always.
- One diary session exists per manual run (`state::run_diary_session`). First-finalize-wins across the done/error/rejection races, the cancel guard turns any post-cancel settle into a partial _cancelled_ diary, and preflight validation/trust failures happen before a session exists, so they produce no diary.
- The store holds the displayed result's diary next to the result and its config. Run push/selection attach the record's cloned diary, canceled/errored runs attach a partial diary with no fabricated run record, and model edits leave the stale result's diary untouched (following the same rule as the result itself).
- Presentation/export share one pure formatting core (`state::diary_presentation`). The Results tab's _Solver diary_ section and the run-history diary affordance render the same labels. JSON/text exports are sanitized, deterministically ordered, and carry config-hash provenance.

Deeper-instrumentation seam: when richer solver telemetry is justified, the seam is the collector's progress / finalize input contract: new event kinds can consume new fields on the progress and result events without touching retention, session lifecycle, or presentation.

## Extension trust

Declarative tables (`dpTable`, `customResistance`) and parsed expressions have
constrained contracts. Embedded or local **user components are
[Rhai](https://rhai.rs) scripts** (`usercode::sandbox`) run in a restricted
engine:

- the engine is built from the standard packages without the time package (no
  clock, so evaluation is deterministic), has no module resolver (`import`
  fails), has `eval` disabled, and discards `print`/`debug`;
- every call is bounded: 1,000,000 operations, call depth 32, expression depth
  64, strings up to 4 KiB, arrays up to 4,096 elements, maps up to 256 entries,
  source up to 256 KiB, so a runaway loop fails with an `evaluate`
  `UserCodeError` in milliseconds instead of hanging the solve (the operation
  count, unlike a wall-clock timeout, is reproducible);
- Rhai functions cannot see global variables, so a component cannot keep state
  between calls: the purity contract (same args in, same number out) is
  enforced by the language rather than by documentation;
- scripts have no file-system or network access at all; the only
  host-provided capability is a read-only, branch-scoped fluid-property
  accessor.

This is a resource and capability sandbox, not a proof that a component is
correct: a component still decides the numbers it returns, so it is code that
decides your physics. Consent in the editor is by SHA-256 of the exact source
bytes; hashes identify content and are not signatures. A component cannot
reach the host, but review and version it like any other model input. See
[Security](../SECURITY.md) and [usercode.md](usercode.md).

## Known structural debt

Each item names the seam that exists and the shape of the change; none is a
bug.

- **Component special cases in the momentum rows.** The kernel classifies each
  branch once at context build (`MomentumClosure`: `FlowSource`, `Orifice`,
  `CavitatingVenturi`, `Regulator`, otherwise generic pressure drop) and then
  recovers the concrete component through the typed accessors of
  `SolverBranch` (`flow_source()`, `orifice()`, …, `solver/types.rs`, the
  inverse of `MomentumClosure::classify`, so the kernel never repeats the
  downcast); pipe inertia goes through
  `as_pipe()`, and `admissibility.rs`, `derived_properties.rs`,
  `controller_runtime.rs` and `capillary.rs` test for `Pump`, `Valve`,
  `FlowSource` and `CapillaryChannel` the same way. Turning these into
  `BranchComponent` hooks would shrink the row assembly and remove the
  downcasts.
- **Per-type component chains.** Construction is table-driven through the
  exhaustive `components/registry.rs` match, and the type name and bindable
  fields live in `ComponentKind`; the other per-type concerns
  (`validate/branches.rs`, the editor's inspector and palette) are still
  separate chains that must be kept in step by hand. Each can move onto the
  registry one concern at a time.
- **Validation messages that are still strings.** `ValidationIssue` types the
  branch, conductor, controller, id and reference checks; the junction,
  species, capillary, `incompCoolant`, solid-property, logic and fluid-spec
  checks produce `ValidationIssue::Other` or a field-attributed message around
  their text (`ValidationIssue::Field`), and the editor's own diagnostics
  panel (`crates/app/src/state/validation.rs`) still groups by prefix.
  `parse_text_with_validator` takes string messages and therefore attributes
  no lines; `parse_text_with_issue_validator` is the attributing form.
- **Eager text serialization in the editor.** `Store::sync_text` re-serializes
  the whole file (`serialize_text_with_line_map`) on every commit; the Text tab
  could compute it lazily.

## Verification

The goldens in `crates/*/tests/golden` are the 0.4.1 solver's results for
every shipped example and test builder. The solver on HEOS is compared with
them field by field, with iteration counts: analytic cases to 5e-11, real-fluid
cases at about twice their measured deviation. `openflume-heos` is compared
with CoolProp reference tables cell by cell, the tabular backend with HEOS on
every real-fluid example, and the validation reports on both backends. Every
transcendental function goes through `openflume_heos::math`, so results are
bit-identical on every platform. The
[verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md) gives the
bars, the measured deviations, the deliberate differences from 0.4.1 and the
branch sensitivity of the subcooled-LN₂ chilldown rows.
