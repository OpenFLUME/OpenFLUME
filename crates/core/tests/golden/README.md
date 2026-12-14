# TypeScript-era golden results

Reference results produced by the **TypeScript solver** (`src/core`) before the
TypeScript tree was removed. The Rust port is verified against them (see
`docs/dev/porting-record.md`, "Verification strategy"). They are regression evidence: do not
regenerate them from Rust, and do not edit them by hand. The TypeScript
generator can only be re-run from the commit recorded in each file's
`provenance.gitCommit` (or the port branch that contains `scripts/rust-port/`).

```
golden/
  manifest.json          every case: id, mode, wall time, size, converged, status
  examples/<slug>.json   one file per Examples-menu model (config: ../../../../examples/<slug>.fn)
  builders/<id>.fn       config of a parameterized-builder / test-only case
  builders/<id>.json     its result
```

`<slug>` is the app's `#example=` slug; `examples/index.json` at the repository
root lists them in menu order. `builders/` holds the option sets that the
TypeScript test suites actually use for `buildLeeMartin`, `buildGfrLoop`,
`buildChilldown`, `buildChilldownTwoPhase` (including the NBS wall/flow-model
rows), plus the test-only config exports of `src/ui/examples.ts` that are not in
the menu (`sanity-*`, `gfssp-*`, `pump-startup`, the N₂O venturis,
`cryogenic-line-chilldown-two-phase`). Each builder `.json` records
`builder` and `options` (the arguments), `usedBy` (the TS test/script) and the
config file.

Model-level cross-checks of the leaf modules live next to these (`gen_*.ts` → `*.json`, generators in `tools/typescript-reference/overlay/crates/core/tests/golden/`); for the real-fluid
adapter, `gen_real_fluid_cases.ts` → `real_fluid_cases.json` records the TypeScript `RealFluid` (CoolProp via
coolprop-wasm) on 8 fluids plus the limits of all 124 catalogue fluids, compared by `tests/real_fluid_golden.rs`.

## File format

```jsonc
{
  "format": "openflume-golden/1",
  "id": "tank-blowdown",
  "kind": "example",                    // or "builder"
  "name": "Tank blowdown", "group": "Applications",   // examples only
  "builder": "buildLeeMartin", "options": {…}, "usedBy": "…",  // builders only
  "configFile": "examples/tank-blowdown.fn",
  "provenance": {
    "gitCommit": "…",                   // commit of the TS tree that solved it
    "gitDirty": false,                  // uncommitted changes under src/ at dump time
    "coolpropWasmVersion": "6.6.0",
    "node": "v26.8.1",
    "producedBy": "scripts/rust-port/dump-goldens.ts"
  },
  "mode": "steady" | "transient",       // settings.mode
  "wallTimeMs": 12.3,                   // solver only, real-fluid init excluded; indicative
  "decimation": null | { … },
  "result": { … }                       // SteadyResult | TransientResult, src/core/schema.ts
}
```

`result` is the solver's return value verbatim (field names and nesting as in
`SteadyResult` / `TransientResult`), including `converged`, per-node and
per-branch values, solid nodes, conductors, per-step diagnostics
(`stepResiduals`, `stepNewtonIterations`, …), `capillary`, `junctions`,
`finalRegisters`, `stats` and so on, when the solver produced them.

### How the solve was run

As the app's worker does (`src/ui/solverWorker.ts`, `runPreflight.ts`): the
config is deep-cloned, passed through `decodeAndValidateNetwork` (any
validation error would be a failure, not a golden), `initRealFluids()` is
awaited when `networkUsesRealFluid(config)`, then `solveSteady` or
`solveTransient` is chosen by `settings.mode`. Parameter bindings are resolved
inside the solvers. No progress callbacks; a `shouldAbort` wall-clock limit of
120 s turns a runaway solve into a skip (listed in `manifest.json`). Presentation
only canvas normalisation (`normalizeCanvasLayout`, applied when the UI loads an
example) is not applied; it does not affect the solve.

### Number encoding

JSON numbers are the shortest decimal that round-trips the IEEE-754 double
exactly (what `JSON.stringify` prints), so parsing recovers the identical bit
pattern. JSON cannot carry a few values, so these are **strings**:

| value        | encoded as   |
| ------------ | ------------ |
| `NaN`        | `"NaN"`      |
| `+Infinity`  | `"Infinity"` |
| `-Infinity`  | `"-Infinity"`|
| `-0`         | `"-0"`       |

A reader must accept a string in any position where a number is expected and
map these four spellings. `undefined` object members are omitted; `undefined`
array elements (none occur in practice) are `null`. Genuine string fields
(`phase`, ids) never take these four spellings.

`NaN` is legitimate output: for example real-fluid `specificHeat`,
`thermalConductivity` and `speedOfSound` histories are `NaN` at samples where
the node is in the two-phase dome.

### Decimation (transient results only)

A transient history with at most 2000 samples is stored in full
(`"decimation": null`). Longer histories are decimated; the `decimation` object
then has

```jsonc
{ "originalSamples": N, "keptSamples": K, "indices": [0, 1, …, N-1], "rule": "…" }
```

* `indices` are the kept positions in the original history (ascending). Every
  array that is time-aligned (`length === N`: `times`, all node / branch /
  solid / conductor / capillary series, …) is cut at exactly these indices, so
  series stay mutually aligned and `result.times[k] === originalTimes[indices[k]]`.
* Per-step diagnostic arrays of length `N - 1` (`stepResiduals`,
  `stepResidualsScaled`, `stepNewtonIterations`, `stepOuterIterations`; entry
  `j` belongs to the step ending at sample `j + 1`) are cut at `i - 1` for each
  kept `i >= 1`.
* Kept samples: first and last; ±3 samples around the strongest single-step
  jumps (any series changing by more than 20 % of its own range in one step; at
  most 71 such events); ±3 samples around each capillary event time; and a
  uniform stride to fill the 2000-sample budget. Event lists (`capillary.events`)
  and scalar fields (`finalRegisters`, `stats`, `outerCapSteps`, …) are never
  decimated and describe the full run.

To compare, run the Rust solver in full and pick `indices` from its history
(valid for fixed time stepping, where the time grids coincide; adaptive runs
should be compared on interpolated or scalar quantities). If no example is
listed with `"decimated": true` in `manifest.json`, no file needed this.

## Regenerating

The generators (`scripts/rust-port/*`, `gen_*.ts`) need the TypeScript tree and
no longer live in this directory: they are kept as provenance in
`tools/typescript-reference/` (see its README for the `last-typescript`
checkout and overlay). From a checkout of that tag with the overlay applied:

```sh
npx tsx scripts/rust-port/export-examples.ts   # examples/*.fn + examples/index.json (round-trip checked)
npx tsx scripts/rust-port/dump-goldens.ts      # all goldens, a few minutes
npx tsx scripts/rust-port/dump-goldens.ts --only=tank-blowdown,lee-martin-default
npx tsx scripts/rust-port/dump-goldens.ts --kind=examples|builders
```

Options: `--time-limit=<s>` (default 120), `--max-samples=<n>` (default 2000).
Subset runs merge into `manifest.json`. Regenerating is only meaningful for a
deliberate change of the TypeScript reference; say why in the commit message.
