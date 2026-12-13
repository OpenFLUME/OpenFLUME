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
- Golden cross-checks against the TypeScript implementation for the leaves live in
  `crates/core/tests/golden/` (`gen_*.ts` regenerate them with `npx tsx`).

## Pending tests

Ported tests that are ignored until a dependency lands (remove the line when
re-enabled):

- `tests/topology.rs` — 2 cases (`topology_consistency_with_validate_network`): pending `validate` port.
- `tests/closure_params.rs` — `validate_network_surfaces_closure_params_errors` (pending `validate`);
  4 Swamee–Jain plumbing cases (pending `components`: `darcy_friction_factor`, `Pipe`, `Bend`);
  4 convection plumbing cases (pending `correlations`, real fluids, `HeatedPipe`);
  4 end-to-end cases (pending `transient`, `solid_properties`, `solver::build_solver_context`).
  The `H_RELAX == 0.5` / `FALLBACK_H_FLOOR == 5` assertions of the structural-exclusion case move to `correlations`.
- `tests/outer_cycle.rs` — `fires_on_a_periodic_outer_orbit_and_leaves_the_result_bit_identical`: pending `transient`.
- `tests/diagnostics.rs` — `h_floor_clamp_counter_fires_when_the_clamp_binds…` (pending `correlations`, real fluids);
  slow chilldown baseline (pending `transient`; stays `#[ignore = "slow: …"]`).
- Not ported (belongs to the Rhai sandbox port of `usercode::sandbox`): the `defineComponent compiler`
  block of `usercode.test.ts`.

## Module map

Status: `todo` · `wip` · `done` (ported + tests ported and passing).

### crates/heos

| Rust                       | Source                                   | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `openflume-heos`           | CoolProp HEOS (C++), via coolprop-wasm   | todo   |

### crates/core

| Rust module                | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `schema`                   | `schema.ts`                              | todo   |
| `config`                   | `config.ts`                              | todo   |
| `text`                     | `substrate/textProjection.ts`            | todo   |
| `variants`                 | `variants.ts`                            | todo   |
| `validate::references`     | `validate/references.ts`                 | todo   |
| `scalar`, `dual`           | `dual.ts`                                | done   |
| `usercode::expression`     | `usercode/expression.ts`                 | done   |
| `usercode::formula_tokens` | `usercode/formulaTokens.ts`              | done   |
| `usercode::rewrite_ids`    | `usercode/rewriteIds.ts`                 | done   |
| `usercode::sandbox`        | `usercode/sandbox.ts` (JS → Rhai)        | todo   |
| `closure_params`           | `closureParams.ts`                       | done   |
| `stiff_ode`                | `stiffOde.ts`                            | done   |
| `graph`, `topology`        | `graph.ts`, `topology.ts`                | done   |
| `diagnostics`, `perf`      | `diagnostics.ts`, `perf.ts`              | done   |
| `solver::linalg`           | `solver/linalg.ts`                       | done   |
| `solver::outer_cycle`      | `solver/outerCycle.ts`                   | done   |
| `js_compat` (new)          | JS `Math.*`/`%`/`String(n)` semantics    | done   |
| `fluids`                   | `fluids/*`                               | todo   |
| `components`               | `components/*`, `componentFactory.ts`    | todo   |
| `correlations`             | `correlations/*`, `correlations.ts`      | todo   |
| `dar_hartwig`, `tt_wf`, `fluid_front` | same names                    | todo   |
| `combustion`, `chemistry`  | `combustion/*`, `chemistry.ts`           | todo   |
| `solid_properties`         | `solidProperties.ts`                     | todo   |
| `fluid_assignment`         | `fluidAssignment.ts`                     | todo   |
| `param_bindings`, `formula_fields`, `geometry` | same names       | todo   |
| `repeat`                   | `repeat.ts`                              | todo   |
| `validate`                 | `validate.ts`, `validate/*`              | todo   |
| `capillary`                | `capillary.ts`                           | todo   |
| `logic_runtime`, `controller_runtime` | same names                    | todo   |
| `solver`                   | `solver.ts`, `solver/*`                  | todo   |
| `transient`                | `transient.ts`, `transient/*`            | todo   |
| `continuation`             | `continuation.ts`                        | todo   |
| `model_advisor`, `result_findings` | same names                       | todo   |

### Other crates

| Rust                       | TypeScript                               | Status |
| -------------------------- | ---------------------------------------- | ------ |
| `examples/*.fn`            | `src/ui/examples.ts` + builders          | exported (+ TS goldens in `crates/core/tests/golden/`) |
| `openflume-validation`     | `src/validation/*`, `scripts/*-report.ts`| todo   |
| `openflume-cli`            | `python/bridge`, `scripts/serve.ts`, tools | todo |
| `openflume-python`         | `python/`                                | todo   |
| `openflume-app`            | `src/ui`, `src/App.tsx`                  | todo   |
