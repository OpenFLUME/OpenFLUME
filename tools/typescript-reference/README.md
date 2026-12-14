# TypeScript reference generators

The Rust port was verified against the TypeScript implementation. The
checked-in evidence — `crates/core/tests/golden/**`, `crates/validation/tests/golden/**`,
`crates/app/tests/golden/config_hashes.json`, `crates/heos/tests/reference/**`,
`crates/heos/data/fluids.bin`, `examples/*.fn` — was produced by the scripts
under `overlay/`. They only run against the TypeScript tree, which was deleted
from `main`; the last commit that contains it is tagged **`last-typescript`**.
They are kept unchanged as provenance (the `producedBy` fields of the goldens
and the comments in the Rust tests name them by their paths *inside the
overlaid TypeScript checkout*, e.g. `scripts/rust-port/dump-goldens.ts`).

`overlay/` mirrors the repository layout: every file sits at the path where it
originally ran (`overlay/scripts/rust-port/*`, `overlay/crates/core/tests/golden/gen_*.ts`,
…), so their relative imports of `src/…`, `node_modules/…` and their output
paths still resolve.

## Running one

```sh
git worktree add ../OpenFLUME-typescript last-typescript
cd ../OpenFLUME-typescript
npm ci
cp -R ../OpenFLUME/tools/typescript-reference/overlay/. .   # path to your main checkout
mkdir -p crates/heos/tests/reference crates/heos/tests/reference_native examples   # output directories
npx tsx scripts/rust-port/dump-goldens.ts                   # etc., see below
```

Copy the generated files back into the Rust repository and review the diff;
regenerate goldens only for a deliberate change of the reference, and say why
in the commit message (AGENTS.md).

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
| `scripts/rust-port/gen-fluid-catalogue.ts` | the fluid catalogue cross-checked by `crates/heos/tests/api.rs` (`typescript_fluid_catalogue.ts.txt` is the original `src/core/fluids/generated/fluidCatalogue.ts`) |
| `scripts/rust-port/extract-report-templates.mjs` | `crates/validation/src/reports/templates/**` from the TypeScript report generators |
| `scripts/rust-port/cea_tables_from_ts.py` | one-off bridge that emitted `cea_tables.rs` from the TS tables through `tools/build-cea-tables.py`'s emitter |
| `scripts/rust-port/bench-real-fluid-state-ph.ts`, `diff-report.sh`, `svg-diff.mjs` | throughput comparison with `cargo run --release -p openflume-core --example bench_real_fluid`; report and SVG diffing |

The TypeScript report generators (`scripts/*-report.ts`), the Playwright
end-to-end suite and the rest of the old tree are not copied here; they are in
the tag.
