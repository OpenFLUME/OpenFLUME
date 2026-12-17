# TypeScript reference generators

The scripts under `overlay/` produced the checked-in reference data:
`crates/core/tests/golden/**`, `crates/validation/tests/golden/**`,
`crates/app/tests/golden/config_hashes.json`, `crates/heos/tests/reference/**`,
`crates/heos/data/fluids.bin` and `examples/*.fn`. They run only against the
0.4.1 TypeScript tree, whose last commit is tagged `last-typescript`, and are
kept unchanged as provenance. The `producedBy` fields of the goldens and the
comments in the Rust tests name them by their paths inside the overlaid
checkout, for example `scripts/rust-port/dump-goldens.ts`.
`docs/dev/verification-record.md` describes what each data set verifies.

`overlay/` mirrors the repository layout: every file sits at the path where it
runs (`overlay/scripts/rust-port/*`, `overlay/crates/core/tests/golden/gen_*.ts`,
…), so its relative imports of `src/…` and `node_modules/…` and its output
paths resolve.

## Running one

```sh
git worktree add ../OpenFLUME-typescript last-typescript
cd ../OpenFLUME-typescript
npm ci
cp -R ../OpenFLUME/tools/typescript-reference/overlay/. .   # path to your main checkout
mkdir -p crates/heos/tests/reference crates/heos/tests/reference_native examples   # output directories
npx tsx scripts/rust-port/dump-goldens.ts                   # etc., see below
```

Copy the generated files back into the repository and review the diff.

| script (in the overlaid checkout) | produces |
| --------------------------------- | -------- |
| `scripts/rust-port/export-examples.ts` | `examples/*.fn`, `examples/index.json` |
| `scripts/rust-port/dump-goldens.ts` | `crates/core/tests/golden/{examples,builders,manifest}` (see `crates/core/tests/golden/README.md`) |
| `crates/core/tests/golden/gen_*.ts` (`npx tsx`) | the leaf-module cross-check JSON files next to them |
| `crates/validation/tests/golden/gen_validation_cases.test.ts` (`npx vitest run --config crates/validation/tests/golden/vitest.config.ts`) | `crates/validation/tests/golden/*.json` |
| `crates/app/tests/golden/gen_config_hashes.mts` | `crates/app/tests/golden/config_hashes.json` (header comment has the invocation) |
| `scripts/rust-port/heos-reference.mjs`, `heos-critical-edge.mjs` | `crates/heos/tests/reference/*.json.gz` (coolprop-wasm 7.2.1dev) |
| `scripts/rust-port/heos-pack-fluids.mjs` | `crates/heos/data/fluids.bin` (needs the CoolProp checkout named in its header) |
| `scripts/rust-port/heos-native-spot.{sh,cpp}` | native CoolProp spot values for fluids the wasm build cannot flash (needs a CoolProp checkout) |
| `scripts/rust-port/gen-fluid-catalogue.ts` | the fluid catalog cross-checked by `crates/heos/tests/api.rs` (`typescript_fluid_catalogue.ts.txt` is the original `src/core/fluids/generated/fluidCatalogue.ts`) |
| `scripts/rust-port/extract-report-templates.mjs` | `crates/validation/src/reports/templates/**` from the TypeScript report generators |
| `scripts/rust-port/cea_tables_from_ts.py` | one-off bridge that emitted `cea_tables.rs` from the TS tables through `tools/build-cea-tables.py`'s emitter |
| `scripts/rust-port/bench-real-fluid-state-ph.ts`, `diff-report.sh`, `svg-diff.mjs` | throughput comparison with `cargo run --release -p openflume-core --example bench_real_fluid`; report and SVG diffing |
| `scripts/rust-port/chill-sensitivity.ts`, `chill_sensitivity.py`, `chill-closure-probe.ts`, `chill-instrumentation.patch` | the TypeScript half of the chilldown perturbation study; results in `chill-sensitivity-results/` |

The TypeScript report generators (`scripts/*-report.ts`), the Playwright
end-to-end suite and the rest of the tree are in the tag.
