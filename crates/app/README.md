# openflume-app

The OpenFLUME editor: one egui/eframe application that runs natively and in the
browser (wasm via trunk). It is the Rust port of `src/ui` (the React app); the
behavioural specification is `docs/dev/ui-inventory.md` (referred to as "§n"
below).

**Status: Phases A, B and C.** The architecture, the UI-agnostic state, the
model editor, the custom component library (with trust, authoring and import),
the 3D physical-layout view and formula-field parity (A, C) and now running
solves and the whole results experience (B) are done: Run / Cancel with live
progress, the Results tab (plots, charts, tables, findings, solver diary, run
history), colour-by-result, the time scrubber, inspect mode and the
`.runs.json` sidecar. Parameter sweeps are the remaining phase; the Sweep tab is
a placeholder (the run infrastructure is generic so sweeps can reuse it).

```
cargo run -p openflume-app                         # native
cargo run -p openflume-app -- --example tank-blowdown
cd crates/app && trunk serve                       # web, http://127.0.0.1:8080/#example=tank-blowdown
cd crates/app && trunk build --release             # static site in crates/app/dist
```

Install trunk once with `cargo install trunk --locked`.

## Architecture

```
src/
  lib.rs, main.rs        entry points (native run_native; wasm WebRunner on #openflume_canvas)
  state/                 UI-agnostic: no egui imports, no I/O except through `Storage`
  platform/              persistence and file dialogs, one implementation per target
  ui/                    egui presentation; reads and mutates a `state::Store`
tests/                   ports of src/ui/tests/*.test.ts, plus shell and smoke tests
index.html, Trunk.toml   web build
```

Dependencies point one way: `ui` → `state`, `platform` → `state`;
`state` → `openflume-core`. `state` never names egui, so everything the editor
decides (what a click does to the model, what is undoable, what is dirty, what
is valid) is unit-tested without a window.

### `state`

| Module | Role (TypeScript source) |
| --- | --- |
| `store/` | The document store (`store.ts`): `mod` (struct, boot, `commit_config`, invariants), `edit` (field edits), `structural` (add/remove/duplicate/repeat/split/group), `variants`, `session` (new/load/example, text sync), `view` (selection, tabs, view prefs, 3D view and camera), `place`, `clipboard`, `library` (library snapshot, library tools, embed / update-from-local). |
| `canvas_geometry`, `canvas_layout`, `connection_geometry`, `connection_rules` | Shared sizes, snapping, layout normalisation, connect-handle sides, topology rules. |
| `repeat_selection`, `formula_completion`, `formula_binding`, `fields` | Repeat/split analysis, formula completion and chips, JSON-round-trip component field access. |
| `units`, `format`, `js_fmt` | Unit presets and conversion; the significant-figure formatter, with JavaScript number formatting reproduced exactly. |
| `entity_summary`, `validation`, `palette`, `text_sync`, `zoom_tiers`, `workspace`, `schedule_parse`, `settings_json` | Hover cards, live validation / health pill / error → element matching, command list, text-view diagnostics, label density, tabs, clipboard schedule parsing, extensibility JSON. |
| `component_library`, `component_trust`, `component_authoring`, `library_scan` | Custom components (§12): parsing, palette tool ids, embedding and drift (`componentLibrary.ts`); SHA-256 consent and the run preflight (`runPreflight.ts`); the structured authoring form that generates Rhai (`componentAuthoring.ts`); the scan bounds of `scripts/serve.ts`. |
| `projection3d`, `physical_layout` | The orthographic camera and the schematic ↔ physical placement of the 3D view (`projection3d.ts`, `physicalLayout.ts`). |
| `provenance` | `configHash` / SHA-256 / settings summary / provenance header lines (`provenance.ts`), bit-identical to the TypeScript hashes. |
| `formula_chip_edit`, `formula_browser_layout` | Chip validity and atomic chip removal; the "Build a formula" popover placement (`FormulaExpressionEditor.tsx`, `formulaBrowserLayout.ts`). |
| `examples`, `example_link`, `problem_templates` | Examples embedded with `include_str!` from `examples/*.fn` (indexed by `examples/index.json`), startup links, new-model templates. |
| `persistence` | `Storage` trait, key names, `Prefs`. |
| `solve`, `solver_runner`, `run_controller` | What crosses the solver boundary (`workerProtocol.ts`: jobs, throttled progress, results, JSON messages) and `execute_solve`; the job queue `SolverRunner` with its `SolveBackend`s (`workerClient.ts`); the run orchestration with variant ownership and the document-token guard (`runController.ts`). See "Running solves". |
| `run_history`, `runs_file`, `run_diary_session`, `run_discard`, `run_comparison` | Run records and the per-variant ring buffer cap, baseline compatibility (`runHistory.ts`); the `.runs.json` sidecar and storage mirror (`runsFile.ts`); the diary lifecycle (`runDiarySession.ts`); discard copy; the comparison CSV. |
| `convergence_diary`, `diary_presentation` | The bounded, deterministic convergence diary (`convergenceDiary.ts`) and its labels / exports (`diaryPresentation.ts`). |
| `channels`, `channel_views`, `channel_explorer`, `channel_export`, `csv` | The channel registry, keys, inventory and resolution (`channels.ts`; keys are interchangeable with the TypeScript app's); the 13 aggregate presets (`channelViews.ts`); value formatting and search (`channelExplorer.ts`); channel CSV and filenames (`channelContext.ts`, `csv.ts`). |
| `result_plots`, `plot_series`, `plot_view`, `flow_path`, `chart_math`, `chart_export` | The plot model, axis rules and overlays (`resultPlots.ts`, `plotSeries.ts`, the composition half of `ResultPlots.tsx`); flow paths and profiles (`flowPath.ts`); series colours (`chartMath.ts`); chart CSV / SVG. |
| `color_data`, `canvas_readouts`, `selection_inspect`, `analysis_shell`, `result_tables` | Colour ramps, legend domains and result snapshots (`colorData.ts`); the values written under element names; inspect mode (`selectionInspect.ts`); the run strip (`analysisShell.ts`); the result tables and time-series CSV (`ResultsPanel.tsx`). |
| `store/results` | The results half of `store.ts`: displayed result, ring buffer, selection, baseline, live trajectory, plots, colour-by, time index, the storage mirror. |

**One invariant ties the store together.** The store holds the *base* network
(what is saved) and the active variant. `config` is the base with the active
variant applied (`apply_variant(base, active)`), and is what the canvas,
inspector and validator read. Every mutation goes through `commit_config`, which
routes the change to the base (no variant active) or to the variant's patch
(`diff_variant`), then recomputes `config`. `Store::check_invariants` asserts
`config == apply_variant(base, active)` and is called after every action in
the tests.

`Store::edit(closure)` is the standard mutation. It pushes one undo step only
if the config actually changed, so a no-op edit burns no undo slot. History is
recorded after a successful commit. Notes, reorder and canvas moves do not mark
a displayed result stale. Dirty tracking compares a `SaveSnapshot(revision)`
taken at save time.

### `platform`

| | native (`cfg(not(wasm32)))` | web (`wasm32`) |
| --- | --- | --- |
| Storage | one JSON file per key in `<config dir>/OpenFLUME` (`$OPENFLUME_CONFIG_DIR` overrides), atomic temp-file + rename | `localStorage` |
| Component library | a directory of `*.component.rhai` (`$LIBRARY_DIR`, else the folder chosen in the library window, else `library/components`), symlink-safe, bounded, exclusive create | the four bundled components (`include_str!`) plus the user's imported files in `localStorage` |
| Import components | `rfd` multi-file dialog, files are created in the library directory | hidden multi-file `<input>`, files are stored in `localStorage` |
| Save / Load | `rfd` dialogs | download / file upload |
| Startup link | `--example <slug>` | `#example=<slug>` |

Storage keys keep the web build's names (`fluids-network-config-v1`, …) so the
two builds agree. Native-only dependencies (`rfd`, `dirs`, `env_logger`) sit
behind `cfg(not(target_arch = "wasm32"))`; web-only ones behind `wasm32`.

### `ui`

`StudioApp` (`ui/app.rs`) owns the `Store`, the `Platform`, the live
validation state and all presentation state (canvas camera, dialogs, text
buffers). It implements `eframe::App`.

* `outline`: left dock (variant picker, filter, sections, "M" override marks,
  status icons, hover cards, drag reorder).
* `canvas/`: `scene` builds a plain description of what to draw from the
  config, `paint`/`glyphs` draw it, `mod` is the interaction state machine
  (pan, zoom, move, marquee, connect, orbit), `overlays` has the rail, selection
  menu, connect chooser, minimap and note editor, `physical` places the scene in
  the 3D view and draws the axis triad and camera presets.
* `inspector/`: contextual editor for every entity and component type;
  `widgets` holds the unit-aware number field, formula field, schedule editor.
* `library`: the New-component dialog and the component library window.
* `setup/`: Solver, Physics, Fluids, Species, Units, Extensibility.
* `palette`, `dialogs`, `model_views`: command palette (Ctrl/Cmd+K), confirm /
  new-model / repeat / split / issues dialogs, Model Text and Model Table.
* `results/`: the Results tab (`mod` banners, run strip, disclosures; `plots`
  tabs, channel picker, axis / path / compare controls; `chart` the
  `egui_plot` charts; `tables`; `diary`; `history`; `findings`).
  `canvas/result_panels` is the colour legend, time scrubber and inspect panel.

## Running solves

`StudioApp` owns a `RunController` over a `SolverRunner`; the platform supplies
the `SolveBackend` (`Platform::solver_backend(wake)`), so the whole run path is
UI-agnostic and tested with a synchronous or scripted backend.

| backend | where the solve runs | cancel |
| --- | --- | --- |
| native `ThreadBackend` | one `std::thread` (64 MiB stack) per job; events through an `mpsc` channel, the UI is woken on every event | cooperative: the solver's `CancelToken` is checked once per Newton iteration, so a cancelled transient returns its **partial trajectory** (kept for the "Cancelled at t = …" banner) |
| web `WorkerBackend` | a dedicated **Web Worker** running this crate's own wasm (`openflume-worker`, built by trunk with `data-type="worker"`); config and messages are JSON strings | hard stop: the worker is terminated and respawned on the next run, as the TypeScript app did; the partial data is the last live progress report |
| `InlineBackend` | the calling thread, to completion inside `submit` | none; used by tests and the headless UI harness |

**Why a worker on the web, and not time slices.** The solver is a blocking
synchronous call: it cannot be suspended halfway and resumed from a `spawn_local`
task, so "chunking" a solve on the page's thread would need the numerics rewritten
as a resumable state machine. A second thread is the only way to keep the page
responsive, and on the web that is a Worker. Tradeoffs: the wasm module (solver
and EOS tables, ~10 MiB in a debug build) is downloaded and instantiated a second
time; a solve pays one JSON round trip of config and result (`NaN` travels as
`null` and reads back as `NaN`); and the worker is created lazily on the first
Run, so the first solve of a page pays the instantiation (a request posted before
the worker's `onmessage` exists is lost, hence the `Ready` handshake in
`WorkerBackend`). Verified in a browser: Run → progress → results, and a second
run on the reused worker.

**Run rules** (`run_controller`, port of `runController.ts`): one run at a time;
preflight (`prepare_run_config`: trust, local-component embedding, validation)
before any diary exists; the owner (variant id, document token) is captured with
the config snapshot, so a completion is filed under the variant it STARTED from
(shown only when that variant is still active) and dropped when the document was
replaced; Cancel finalises a partial CANCELLED diary and never files a record.
Progress is throttled to 10 Hz inside `execute_solve`, and a transient report
carries the trajectory so far for the live charts. The queue is generic (a
config and a mode): the sweep phase submits its variant solves through the same
`SolverRunner`.

## Results

* **Store** (`store/results`): the displayed result belongs to the variant that
  produced it (a variant switch clears it); runs are a ring buffer capped at 10
  **per variant**; a dropped baseline is cleared; every change to history is
  mirrored to storage (`fluids-network-runs-v1`, removed when empty) and a reload
  reattaches the runs of the same document token and lands on the newest.
  Staleness of a selected run is judged against that run's own variant.
* **Plots**: a plot is an x axis and channels. Time plots draw one series per
  channel; spatial axes (station along a flow path, position X/Y/Z, element
  order) draw one line per quantity across the network, one stacked chart per
  quantity sharing the x axis. The pinned baseline and up to four compared runs
  overlay dashed in the mirrored channel's colour, each resolved against its own
  captured config and interpolated onto the primary grid (no extrapolation).
* **Charts** are `egui_plot`: drag pans, Ctrl + scroll zooms, a **secondary**-
  button drag box-zooms (the TypeScript chart box-zoomed on a primary drag; a
  plot widget must pan on it), double-click or Reset zoom returns to the full
  range, hover shows the nearest sample of every visible series, a click sets the
  time cursor, ←/→/Home/End move it. The legend toggles series and locates the
  element on the canvas.
* **Exports**: channel CSV (this plot / all channels, display units, provenance),
  chart CSV and **SVG** (dark and light), table CSV, the time-series CSV, the
  comparison CSV, the diary as JSON / text, the `.runs.json` sidecar (shared
  with the TypeScript app: the file format and the channel keys are identical).
  **PNG** chart export is not ported.

## Autosave policy (§16.7)

Every committed edit writes the base network to storage immediately; there is
no debounce window in which an edit could be lost. The write is atomic, so a
crash mid-write leaves the previous autosave intact. A failed write does not
fail the edit: it sets `Store::persist_error`, shown as "autosave failed" in the
toolbar.

## Decisions on the open questions (§16)

1. **New confirms unsaved changes**, like Load and Example.
2. **Load opens work-in-progress models**: solver-validation findings do not
   block it and show in the health pill. Syntax, decode and reference errors
   reject the load atomically and leave the open model untouched.
3. **Discard confirmations are kept.**
4. **The run cap stays per variant** (10).
5. Sweep locking: belongs to the sweep phase. 6. **Cooperative cancel**: native
   cancels through the solver's `CancelToken` and keeps the partial trajectory;
   the web build terminates its worker (see "Running solves").
7. **Write-through autosave** (above).
8. **Schedule paste**: a paste text box on the schedule editor instead of a
   direct clipboard read. Canvas copy/paste uses the egui clipboard.
9. Hover timing is matched in behaviour, not pixels.
10. **`--example <slug>` replaces `#example=`** natively, with the same confirm
    over existing work.
11. **Companion component library: replaced by the platform library** (see
    "Custom component library" below).
12. **Results mirror**: done (`store/results`, the storage mirror keyed on the
    document token).
13. **Load is an undo step** but does not restore runs: a new document starts
    with no runs; the `.runs.json` sidecar is imported through Load.

Other deliberate differences from the TypeScript app:

* `remove_node` also removes a reacting junction attached to that node.
* Formula fields are a text edit with an autocomplete popup (Ctrl+Space, Tab or
  Enter accepts), a read-only chip strip (a reference that does not match the
  model is drawn red) and an `f(x)` browser window ("Model values" / "Functions"
  tabs, sections per accessor, anchored under the field and draggable).
  Backspace next to a reference (or Delete before it) removes the whole
  reference atomically, and Ctrl+Z restores it (the text edit's own undo).
  There is no chip *selection*, no double-click "explode" and no chip-editing
  surface: the field shows the raw reference source, so there is nothing to
  explode. Completion offsets are byte offsets (the TypeScript used UTF-16).
* Unit choice is per quantity from the preferences; there is no per-field unit
  select.
* egui's bundled fonts lack some symbols the React UI used (`ṁ`, `✕`, `⧉`); the
  UI uses plain-text equivalents.

## Custom component library (§12)

User components are Rhai scripts (`*.component.rhai`, `docs/usercode.md`).

* **Discovery** reads metadata only: `compile_user_component` runs the script's
  top level once inside the sandboxed engine (deterministic, bounded, no I/O);
  `pressure_drop` / `heat` are never called. A malformed file is skipped and
  reported in the library window, never hiding the rest. Two files with one key:
  the first by path wins, the other is reported.
* **Scan bounds** are the companion server's: 256 KiB per file, 256 files, 4 MiB
  aggregate, applied in path order (UTF-16 code-unit order) so the same library
  always yields the same listing and the same warnings. Native scans resolve
  real paths and refuse symlink escapes and directory cycles.
* **Palette**: every component is a tool (`userComponent:<key>`) in the Connect
  menu's Custom group and in the connect chooser; picking one creates the
  branch with the declared parameter defaults and embeds the source in the same
  undo step. A tool whose component vanished is disarmed.
* **Embedding and drift**: Save embeds each referenced library component that is
  not already embedded into the saved file (the open model is not changed);
  existing embedded source is never silently replaced. A branch whose embedded
  copy differs from the library shows the drift notice with "Update to local
  source" (re-embeds and keeps edited parameter values).
* **Trust** (`component_trust`): consent is by **SHA-256 of the exact source
  bytes**, remembered under `fluids-network-trusted-component-sources-v1`. An
  embedded source is trusted when it equals the library copy, ships with the app
  (a bundled library component or a bundled example), or was approved. Loading
  a file with anything else asks "Trust embedded component code?" first. The
  run preflight (`prepare_run_config`, for the run and sweep phases) blocks with
  "Run blocked: embedded component code is not trusted (…)", embeds referenced
  library components into its clone (or reports them for hash-pinned sweeps) and
  validates; the input is never mutated.
  *Deliberate difference:* bundled sources are also exempt at load time (the
  TypeScript prompted for them on file load but not on run).
* **Authoring** (the "+ Create custom component" chooser entry, "New
  component…" in the Connect menu and the library window): the form generates
  the Rhai source from metadata, a parameter JSON array and the bodies of
  `pressure_drop(args)` / optional `heat(args)`. Bodies are checked by compiling
  a wrapper (no evaluation; line numbers are relative to the body), then the
  finished source is parsed exactly as the library parses it. The file is
  `<slug>.component.rhai` (lower-case letters and digits joined by single
  hyphens, at most 64 characters), created exclusively: an existing file or an
  existing key is refused, never overwritten.
* **Web**: the library is the four bundled components plus the user's imports
  (stored in `localStorage`, same bounds); "Import…" adds `.component.rhai`
  files after the same checks. Imports on a native build are created in the
  library directory.

## 3D view (§2.8)

"3D view" in the rail projects the same model onto its physical `position`
(metres): per-axis fallback to the schematic, inferred axes on the authored
scale, orthographic camera with Iso / Front / Top / Side presets. A primary
drag orbits (0.4° per pixel), middle / right drag pans, node dragging and the
marquee are disabled, connect handles still work. Depth fades far elements and
stacks near ones above. The view and the camera are session state in the store
(never dirty the document); a new document resets the camera (a variant switch
does not, unlike the TypeScript). Notes and subnetwork containers are dropped in
3D, as in the web build.

## Implemented and deferred, by inventory section

| § | Area | Status |
| --- | --- | --- |
| 1 | Shell: toolbar, outline, workspace tabs, command palette, health pill | done. Run is a disabled placeholder; Docs opens the site |
| 2.1–2.7, 2.9, 2.10, 2.14, 2.16 | Canvas: rail, node placement, branch / conductor connect, selection and marquee, duplicate / repeat / split, labels and zoom tiers, notes, grid and snapping, subnetworks, hints, view options | done. Ghost ports in subnetwork tabs are parked within 220 px of the member centroid |
| 2.8 | 3D / physical layout view | done: toggle, presets, orbit, pan, triad, readout, depth fade |
| 2.11–2.13 | Colour by result (picker, ramps, legend with min / max sliders and reset, initial-values note), time scrubber (play / pause / step / slider, `Slider` keys), inspect mode and the "Selected properties" panel, result readouts under element names | done |
| 2.15 | P&ID glyphs | simple painted glyphs for each component family |
| 3 | Property editing: every entity and component type, multi-selection, unit-aware and formula fields, schedules, solid property specs, convection model | done. Reacting junctions are a read-only summary plus Remove. The component authoring dialog (§3.10) is done (see above); formula fields: see "Other deliberate differences" |
| 4 | Model Text (bidirectional sync, line-attributed errors) and Model Table | done |
| 5 | Setup: Solver, Physics, Fluids, Species, Units, Extensibility | done |
| 6 | Running | done: toolbar Run / Cancel / progress, palette commands, preflight, thread and web-worker backends, ownership and document-token guard |
| 7 | Results | done: explorer header with run selector, plots (tabs, rename, axis, path, compare overlays, channel picker with presets), interactive charts, findings, run details, result tables, solver diary, run history with baseline pinning, exports. Not ported: PNG chart export, the focus-context graph and path schematic of `channelContext.ts`, the aggregate chart / row composition of `channelViews.ts` (unused by the UI) |
| 8 | Sweeps | deferred; placeholder (Analysis parts of §8 are the Results tab) |
| 9 | Variants: create, switch, rename, duplicate, delete, override marks, edits routed to the patch | done, with per-variant runs (a variant switch clears the displayed result, deleting a variant drops its runs); sweeps deferred |
| 10 | Persistence, files, sessions | New / Load / Save `.fn`, autosave, document token, dirty tracking, the provenance hash and trusted-source storage; the results mirror, Save writing `<name>.runs.json` beside the model, Load sniffing a runs sidecar and importing it (no confirmation), results discard with confirmation |
| 11 | Examples, templates, links | done (`--example`, `#example=`) |
| 12 | Custom component library | done (see "Custom component library"); no companion server: the platform supplies the library |
| 13 | Shortcuts | Ctrl/Cmd+K, Z, Shift+Z, D, S, `\`, Delete, copy/paste on the canvas; Run and Cancel through the palette (the TypeScript app has no Run shortcut); chart ←/→/Home/End; scrubber and legend sliders take the arrow keys |
| 14, 15 | Invariants and constants | state tests; constants live next to the code that uses them |

The run preflight now uses core's real `validate_network`: an empty model, or
one without a boundary, is blocked with its validation errors (a "Run failed —
…" banner on the Results tab, no diary).

## Tests

`cargo test -p openflume-app`. The state tests are ports of the matching
`src/ui/tests/*.test.ts` files (assertions and tolerances kept):

| File | Ports |
| --- | --- |
| `format`, `units` | `format.test.ts`, `units.test.ts` |
| `store_actions` | model-editing half of `storeActions.test.ts` |
| `repeat_selection` | UI half of `repeatGuardParity`, pure parts of `repeatStore`, `repeatDialog`, `splitPipeDialog` |
| `formula_completion` | `formulaCompletion.test.ts` |
| `canvas_geometry` | `canvasGeometry`, `canvasLayout`, `connectionRules`, `connectionGeometry` |
| `examples`, `text_model` | `exampleLink`, `problemTemplates`, `examplesTextRoundTrip`, `textModelSync` |
| `view_policy` | `scheduleParse`, `settingsJson`, `zoomTiers`, `workspaceLayout`, `canvasVisibility`, `componentRegistry`, command palette |
| `component_library` | `componentLibrary.test.ts`, `componentAuthoring.test.ts`, `runPreflight.test.ts`, and the scan / create / file-name cases of `scripts/__tests__/serve.test.ts` (Rhai sources; limits and symlink behaviour kept), plus the store integration of library tools |
| `library_fs` | the native `scanLibrary` / `createLibraryComponent` cases on a real directory (symlink escapes, cycles, limits, exclusive create) |
| `provenance` | `provenance.test.ts`, plus a golden: every example's `config_hash`, `config_sha256` and settings summary equal the TypeScript app's (`tests/golden/config_hashes.json`, regenerated by `tests/golden/gen_config_hashes.mts`) |
| `projection3d` | `projection3d.test.ts`, `physicalLayout.test.ts`, and the session-only store view state |
| `formula_chips` | `formulaBrowserLayout.test.ts`, `isFormulaChipValid` of `formulaExpressionEditor.test.tsx`, the atomic chip-removal rule |
| `shell_state` | `entitySummary`, live validation, health pill, error matching, clipboard, autosave and boot, `FileStorage` |
| `ui_smoke` | the whole shell run headless through `egui_kittest` (every example, every inspector kind, every Setup section, palette, subnetwork tab, startup links), the library window and authoring dialog, load-time trust prompt, Save embedding, every example in the 3D view at every preset, the formula field's atomic Backspace and browser |
| `convergence_diary` | `convergenceDiary.test.ts` and `diaryPresentation.test.ts` (all cases) |
| `channels`, `channel_export`, `channel_views` | `channels.test.ts` (inventory, keys incl. a TypeScript-compatible key, resolution, filtering, defaults, capillary side tables), `csv.test.ts` and the CSV / filename half of `channelContext.test.ts`, `channelViews.test.ts` (registry, availability, preset channels, display sets) and `channelExplorer.test.ts` |
| `flow_plots` | `flowPath.test.ts` (incl. the shipped examples solved for real), `plotSeries.test.ts`, `resultPlots.test.ts` |
| `color_data` | `colorData.test.ts` (resolution, ramps, legend slider math, overrides, snapshot) |
| `run_records` | `runHistory.test.ts`, the pure half of `runsFile.test.ts`, `runDiarySession.test.ts`, `selectionInspect.test.ts`, `analysisShell.test.tsx` (the view-model half) |
| `run_controller` | `runController.test.ts` (ownership, document guard) plus the cancel / error / progress paths, per-variant ring buffer, the storage mirror, import, and real end-to-end runs of `tank-blowdown` and `three-pipe-junction` through the runner |
| `solver_runner` | the runner rules with the scripted fake; the native thread backend with real solves (done, error, cooperative cancel returning the aborted partial trajectory); the worker JSON protocol |
| `plot_view`, `result_tables`, `chart_math` | the plot composition (inventory → resampled overlays → display units → colours), the tables and CSVs, series colours and chart exports, against real solves |
| `results_ui` | UI smoke tests through `egui_kittest`: click Run, results tab, charts, scrubber, colour legend, cancel with a scripted solver, discard confirmation, Save writing the sidecar |
| `render_png` | developer aid: `OPENFLUME_RENDER_DIR=/tmp/shots cargo test -p openflume-app --test render_png` writes screenshots (a no-op without the variable) |
