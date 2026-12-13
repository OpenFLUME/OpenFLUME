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
| `scalar`, `dual`           | `dual.ts`                                | todo   |
| `usercode::expression`     | `usercode/expression.ts`                 | todo   |
| `usercode::formula_tokens` | `usercode/formulaTokens.ts`              | todo   |
| `usercode::rewrite_ids`    | `usercode/rewriteIds.ts`                 | todo   |
| `usercode::sandbox`        | `usercode/sandbox.ts` (JS → Rhai)        | todo   |
| `closure_params`           | `closureParams.ts`                       | todo   |
| `stiff_ode`                | `stiffOde.ts`                            | todo   |
| `graph`, `topology`        | `graph.ts`, `topology.ts`                | todo   |
| `diagnostics`, `perf`      | `diagnostics.ts`, `perf.ts`              | todo   |
| `solver::linalg`           | `solver/linalg.ts`                       | todo   |
| `solver::outer_cycle`      | `solver/outerCycle.ts`                   | todo   |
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
| `examples/*.fn`            | `src/ui/examples.ts` + builders          | todo   |
| `openflume-validation`     | `src/validation/*`, `scripts/*-report.ts`| todo   |
| `openflume-cli`            | `python/bridge`, `scripts/serve.ts`, tools | todo |
| `openflume-python`         | `python/`                                | todo   |
| `openflume-app`            | `src/ui`, `src/App.tsx`                  | todo   |
