# openflume-app

The OpenFLUME editor: one egui/eframe application that runs natively and in the
browser (wasm via trunk). It is the Rust port of `src/ui` (the React app); the
behavioural specification is `docs/dev/ui-inventory.md` (referred to as "§n"
below).

**Status: Phases A, B, C and D: the port is complete.** The architecture, the
UI-agnostic state, the model editor, the custom component library (with trust,
authoring and import), the 3D physical-layout view and formula-field parity
(A, C), running solves and the whole results experience (B: Run / Cancel with
live progress, the Results tab, colour-by-result, the time scrubber, inspect
mode, the `.runs.json` sidecar) and now the Sweep workspace (D: session-only
parameter sweeps over the shared solver) and the reacting-junction editor are
done. What is intentionally not ported is listed, with reasons, under
"Implemented and deferred, by inventory section".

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
| `next_step` | The canvas header's next-step pill: the first blocking validation issue phrased as an action (via the readiness checklist), or "Ready — Run". Reads validation, never adds any. The toolbar's status pill (`status_pill`) reads the same step, adding the run outcome once the model is ready. |
| `parts` | The Parts panel catalogue (groups, keywords, shortcuts) and the type chip's short list; the canvas, the palette and the panel share it. |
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
| `sweep/` | Parameter sweeps (`src/ui/sweep/*`): `types`, `targets` (the catalogue: which fields are sweepable, bounds, units, option axes), `variants` (linspace, validation, materialisation, job creation), `summary`, `runner` (the sequential queue), `store` (the session-only job store and lifecycle), `ui_policy` (keys, grouping, defaults, row text, progress line, CSV / JSON). See "Parameter sweeps". |
| `solid_property_ui`, `junction_ui` | Material names and the one-phrase property summary (`solidPropertyUi.ts`); the reacting-junction editor's decisions and the junction readout of a result (`JunctionSection` / `JunctionResultsSection`). |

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

Every file dialog is asynchronous (`Platform::open_dialog` answers through a
`DialogReply`; the shell's `FileDialogs` keeps the one open dialog and polls
its answer each frame), so the window keeps drawing while one is open and
the result lands on the next frame. Natively the `rfd` async dialog is
started on the UI thread (a sheet of the window on macOS) and awaited, with
the file I/O, on a helper thread (`pollster`); the web build's file input
answers Cancel on its `cancel` event or, where a browser lacks it, when the
page regains focus and no `change` follows within 400 ms
(`platform::picker`). A failed write is reported in the banner as "Failed
to save <file>: <reason>", for every save and export. One dialog at a time: a request made
while one is open is dropped.

Storage keys keep the web build's names (`fluids-network-config-v1`, …) so the
two builds agree. Native-only dependencies (`rfd`, `dirs`, `env_logger`) sit
behind `cfg(not(target_arch = "wasm32"))`; web-only ones behind `wasm32`.

### `ui`

`StudioApp` (`ui/app.rs`) owns the `Store`, the `Platform`, the live
validation state and all presentation state (canvas camera, dialogs, text
buffers). It implements `eframe::App`.

* `tokens`: the design tokens, the only place colours, type, spacing, radii,
  strokes and control sizes are defined (see "Design system").  `theme`: the
  egui style built from them, the fonts, the shared frames (`dock_frame`,
  `bar_frame`, `dialog_frame`, `card_frame`, `page_frame`), `tab_page` (the
  scroll area + margins that the Setup, Sweep and Results tabs sit in), the
  `form_*` styling of `form`, and the legacy colour names, now aliases of
  roles.  `components`: the design system's widgets.  `specimen`: the
  developer page that renders them.  `icons`: the icon font and the
  `icon_button` / `icon_toggle` / `icon_text_button` / `icon_menu` helpers
  (see "Icons").
* `outline`: left dock (variant picker, filter, sections, "M" override marks,
  status icons, hover cards, drag reorder).
* `canvas/`: `scene` builds a plain description of what to draw from the
  config, `route` fans overlapping edges out into curves (screen-space
  bundles, collinear overlaps and pass-throughs, with side memory; spacing
  and thresholds are `tokens::diagram`), `paint`/`glyphs` draw it, `mod` is
  the interaction state machine
  (there are no modes: scroll / Space-drag / middle-drag pan, pinch or
  Ctrl/Cmd+scroll zoom, a plain drag draws a selection box, move, port drags
  that connect or extend into a new node, orbit, the canvas shortcuts),
  `overlays` has the view cluster, the selection bar, the type chip, the member
  picker, the context menu, banners, minimap and note editor, `physical` places
  the scene in the 3D view and draws the axis triad and camera presets,
  `header` the strip above the canvas (Fluid and Mode chips, the next-step
  pill of `state::next_step`) and the empty canvas's start card.
* `parts`: the Parts panel, a tab of the left dock beside the outline: the
  searchable, grouped catalogue of `state::parts`, drag to place / click then
  click, flow parts arm a tool or retype the connection they are dropped on.
* `inspector/`: contextual editor for every entity and component type;
  `widgets` holds the unit-aware number field, formula field, schedule editor.
* `library`: the New-component dialog and the component library window.
* `setup/`: Solver, Physics, Fluids, Species, Units, Extensibility.
* `palette`, `dialogs`, `model_views`: command palette (Ctrl/Cmd+K), confirm /
  new-model / repeat / split / issues dialogs, Model Text and Model Table.
* `results/`: the results dock and the Results tab (the maximised dock):
  `dock` the dock under the canvas (strip, header, compact tables); `mod`
  banners, run strip, disclosures; `time_control` the one time control;
  `plots` the view chips (the active custom view's ⋯, "+ New view", the
  rule's ⓘ, the profile's quantity chips), the Add series picker, preview /
  Keep, the plot's ⋯ menu, axis / path / compare controls; `chart` Fit, the ⋯
  items, the one-row legend (values at the cursor, "+N more") and the
  `egui_plot` charts; `tables`; `diary`; `history`; `findings`.
  `canvas/result_panels` is the colour chips and inline legend on the right of
  the canvas header; the
  inspector's `results` section lists the selection's solved values (it
  replaced the canvas's Inspect mode).
* `sweep/`: the Sweep tab (`mod` the definition card, `jobs` the job cards,
  variants table and diary window, `chart` the summary chart and the sparkline).
  The outline lists the session's sweeps under "Sweeps".
* `inspector/junction`: the reacting-junction editor and its results readout.

## Icons and theme

The window and macOS Dock icon is the OpenFLUME "O" mark: `assets/icon-256.png`,
rendered from `docs/public/favicon.svg` by `uv run tools/render-app-icon.py`
(`platform::window_icon`); the web build's favicon is the same SVG
(`assets/favicon.svg`, kept identical by `tests/icons.rs`).

Controls carry icons from a **subsetted Phosphor Regular** font
(`assets/fonts/phosphor-subset.ttf`, ~20 KiB; the full font is 488 KiB).  Phosphor
Icons are MIT licensed (© 2020-2021 Phosphor Icons, `assets/fonts/LICENSE-phosphor.txt`
must travel with the font); the glyph names and codepoints come from the
`egui-phosphor` crate (MIT OR Apache-2.0), which is a dependency for its
constants only: its 488 KiB font is never referenced, so the linker drops it.
`ui::icons::Icon` names every glyph; after adding one run
`python3 crates/app/assets/fonts/subset-icons.py` (needs `pip install fonttools`)
and `tests/icons.rs` fails if a glyph is missing from the subset.  An icon is a
private-use codepoint, so each helper replaces the widget's accessible label
with its tooltip's head (`"Reset zoom: back to the full range"` is found as
"Reset zoom"); the smoke tests find controls by those labels.  Icon buttons are
wrap-safe (no nested `Ui`), so the wrapped toolbars of the Results tab fold
instead of overflowing.

Text is set in **the platform's UI font**, read from the user's system at
startup and never bundled (`ui::fonts`): SF Pro and SF Mono on macOS
(Helvetica Neue and Menlo if absent), Segoe UI and Consolas / Cascadia Mono on
Windows, the fontconfig `system-ui` / `sans-serif` / `monospace` matches on
Linux (`fc-match` with a 2 s timeout, then Cantarell, Noto Sans, DejaVu Sans).
egui draws a variable font only at its default instance and does no shaping,
so a system face is rebuilt in memory at the Text optical size and the
Regular / Semibold instances, with its tabular figures baked into the cmap
and its ASCII kerning as a `kern` table (`ui::fonts::instance`). The web
build, the headless renders and a system without a UI font use the one
bundled face, **Inter 4.1** Regular and SemiBold (`assets/fonts/inter-*.ttf`,
~46 KiB each: a subset with `tnum` and kerning baked in by
`assets/fonts/fetch-fonts.py`; SIL OFL 1.1 without a Reserved Font Name,
`assets/fonts/LICENSE-inter.txt`, which must travel with the fonts), and
egui's Hack for code. Every chain is the primary face, the icon font, Inter,
`theme::FALLBACK_FONTS`, then egui's Hack (▲ ● ▾), Ubuntu and emoji faces.
Today the fallback list is one face,
`assets/fonts/noto-sans-fallback.ttf` (~60 KiB): Noto Sans Regular, SIL OFL 1.1, whose licence is
`assets/fonts/LICENSE-noto-sans.txt` and must travel with the font. It is
subset to whole Unicode blocks by `assets/fonts/subset-fallback.py`.
`tests/glyph_coverage.rs` scans the string and char literals of the app and
core crates, the examples and the fluid and coolant catalogues, and fails
when a shown character has no glyph.

## Design system

The editor's look is Apple's dark-mode system colours stacked by elevation
(six levels, lighter as they rise, with a lit top edge and a shadow per
level; `ui::surface`) on IBM Carbon's structure (role names, productive
type, spacing, `sm` / `xs` sizes; Apache-2.0 notice in `LICENSE-Carbon`),
with OpenFLUME's accent from the logo, the system UI font with a 13 px body,
4 / 6 px radii, two control heights (32, 24) and per-quantity colour maps
(`state::colormap`: magnitude, temperature, quality). The spec, with token tables, contrast ratios, the
IDE calibration and component rules, is
[`docs/dev/design-system.md`](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/design-system.md).
The specimen opens from the palette ("Design system specimen") or with
`cargo run -p openflume-app -- --specimen`. Token bans (raw colours, font
sizes, radii, spacing literals) are on for the whole crate, with no
allow-list: clippy (`clippy.toml`) and `cargo test -p openflume-app --test
design_lint`. The `design-lint` feature is now a no-op kept for existing
commands.

The spacing scale is `ui::tokens::space` (Carbon `S01…S09`); the older names
in `ui::theme` (`SPACE_*`, `DOCK_MARGIN`, `PAGE_MARGIN_*`, `CARD_*`) map onto
it.  The Setup, Sweep and Results tabs render inside
`theme::tab_page` instead of ad-hoc margins; the docks truncate long names
instead of widening, and their default width follows the window.
`docs/dev/ui-polish/` holds before / after screenshots of the pass
(`render_polish` regenerates the native ones).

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
config and a mode): sweeps submit their variant solves through the same
`SolverRunner`: the `RunController` owns it and lends it to the `SweepStore`
for each call (`run.runner_mut()`), so there is one solver and one job at a
time; the shell refuses manual Run while a sweep runs, and a sweep refuses to
start while the solver is busy (see "Parameter sweeps").

## Results

* **Store** (`store/results`): the displayed result belongs to the variant that
  produced it (a variant switch clears it); runs are a ring buffer capped at 10
  **per variant**; a dropped baseline is cleared; every change to history is
  mirrored to storage (`fluids-network-runs-v1`, removed when empty) and a reload
  reattaches the runs of the same document token and lands on the newest.
  Staleness of a selected run is judged against that run's own variant.
* **Dock**: every Run keeps the Model tab, colours the canvas by Pressure
  (Temperature when the result has no pressure variation; the user's chip wins
  for the session and, until then, the colour follows the active view) and
  opens the dock unless the user collapsed it this session
  (`ResultsState::dock_collapsed`, session only). Steady: compact tables
  (`result_tables::compact_result_tables`), a row selects; transient: the
  plot, with the time control in the header.
* **Views** (`result_plots::PlotKind`): Pressure / Temperature / Mass flow /
  Quality (two-phase only) quantity views, the Profile (one quantity,
  `ResultPlot::profile_quantity`, of every element on the main flow path:
  `default_series::profile_channels`), and Custom views (free-form plots; a
  steady one starts on the main path's pressures and is created from the
  plot's ⋯). A steady dock offers Table and Profile. A view with `auto` set
  draws the default-series rule's picks (`state::default_series`, rule in its
  module note); constant boundaries are `ChartReference`s of their group:
  labelled reference lines drawn only inside the visible series' range,
  never series, never in the bounds. Editing a view's series clears `auto`,
  "Reset to auto" (beside the view chips) sets it. `kind` and `auto` have serde defaults, so a
  plot serialised before views reads back as a Custom view unchanged
  (`tests/default_series.rs`). The single canvas selection is previewed
  white and dashed (`chart_math::PREVIEW_COLOR`, never a series colour) with
  Keep (`plots::preview_channel`, derived from the selection, not stored).
  Series take the categorical palette in `chart_math::SERIES_ORDER`.
* **Time**: one control (`results::time_control`) writes the store's
  `time_index`, which the canvas colouring and labels, the inspector and the
  plot cursor read; dragging the plot cursor scrubs; Space plays / pauses over
  the dock.
* **Plots**: a plot is an x axis and channels. Time plots draw one series per
  channel; spatial axes (station along a flow path, position X/Y/Z, element
  order) draw one line per quantity across the network, one stacked chart per
  quantity sharing the x axis. A time series is placed on the run's own
  steps by time (a series with gaps, like quality, is NaN where it has no
  sample). The pinned baseline and up to four compared runs overlay in the
  mirrored channel's colour, each in its own dash
  (`plot_view::overlay_pattern`), resolved against its own captured config
  and interpolated onto the primary grid (no extrapolation).
* **Charts** are `egui_plot` with gestures instead of tool modes: a primary drag
  zooms a box (as the TypeScript chart did), Shift + drag pans, Ctrl + scroll
  or pinch zooms, a double-click (or *Fit*, shown only while zoomed) fits, a
  drag that starts on the time cursor scrubs, and the hover readout (a rule
  through every stacked plot at the nearest sample, a marker on each series and
  values with units, also shown in the legend) is always on; ←/→/Home/End
  over the plot step the cursor and a click sets it. The time cursor is drawn
  under the series (`plot_grid::show_with_cursor`), 1 px, with a handle; a
  time axis has no margin. The plot fills the dock, and on the Results tab
  the page above the collapsed sections. The ⋯ menu holds *Compare runs*, the exports (Copy CSV,
  CSV, SVG dark / light, channels CSV of the view / all) and the plot options
  (log scale for positive quantities, sample markers, grid, boundary values,
  legend, show / hide all, line width, height). The x axes of the stacked
  plots are linked. The legend is one row: the read-out x, then an item per
  series (swatch, name, value at the cursor or the hovered sample; click to
  hide, Alt-click to solo, × on hover), "+N more", the preview last; Add
  series, Fit and ⋯ at the right. Ticks and grid lines are one rule,
  `chart_math::axis_ticks` (1-2-5 steps, labels never touching), installed by
  `plot_grid::ticked`; there is no minor grid.
* **Exports**: channel CSV (this plot / all channels, display units, provenance),
  chart CSV and **SVG** (dark and light; the view on screen:
  `chart_export::chart_svg_view`), table CSV, the time-series CSV, the
  comparison CSV, the diary as JSON / text, the `.runs.json` sidecar (shared
  with the TypeScript app: the file format and the channel keys are identical).
  **PNG** chart export is not ported.

## Parameter sweeps (§8)

A sweep varies ONE field of the model along a numeric range (start / end /
count, 1–25 variants, inclusive and linear) or over an explicit list of options
(heat-transfer model, cp / k material, fluid inertia, boiling model,
extrapolation, fluid-front gate), solving each variant in turn.  Everything
decided here lives in `state::sweep` and is tested without a window; the Sweep
tab only paints.

* **Session-only.**  The `SweepStore` is separate from the document `Store`.  It
  reads the document in three places (the config snapshot at job creation, the
  preflight inputs at start, the manual-run gate) and writes it in one: Promote.
  Nothing is persisted, so a sweep never touches the model text, undo, dirty
  flag, displayed result or run history.  A job solves a frozen snapshot
  (`Arc<NetworkConfig>` with its FNV hash); later edits only raise the stale
  banner.  Sweeps survive New / Load, like the TypeScript jobs.
* **Targets** (`targets.rs`): settings (dt, endTime, tolerance, relaxation, when
  present), fluid-node pressure / temperature / volume / heatInput, solid-node
  temperature / mass / heatInput / cp, every branch component's and conductor's
  scalar fields, and the option axes above.  Only finite scalar numbers that
  exist are offered; a union field (`k`, `cp`) only while it holds a plain
  number; formula-bound fields are never targets (sweeping the literal a formula
  *references* is fine: the binding re-resolves per variant); tables, schedules
  and library names are out of reach.  Values are config-native SI whatever the
  display preset (angles in degrees, raw fields in kg, N/m, W/K, … as labelled).
  Applying a value goes through the config's JSON form and back through serde,
  so a variant can never be a corrupt model.  An option may drop companion
  fields the choice makes illegal (switching away from `custom` removes the
  expression, away from `ttWf` the front gate).
* **Execution.**  `SolveQueue` submits one unit at a time to the shared runner;
  the next is submitted only after the previous one's terminal event is
  consumed.  A variant failure is recorded and the sweep continues; a job with a
  failed variant is `failed`.  `SweepStore::poll` (every frame; a synchronous
  backend runs a whole sweep inside one call) folds events and starts the next
  variant; `drain_events` is the same without starting one (tests observe the
  instant between two variants).  The run preflight (`PreflightOptions::sweep()`:
  trust, a referenced library component that is not embedded is an error
  "Embed it from the component library before sweeping", validation) runs on the
  frozen base before any variant is solved; a refusal fails the job and spends no
  solver.
* **Mutual exclusion, both ways.**  `start_job` refuses while a manual run is
  active (`RunStatus::Running` or a busy runner) or another sweep is active;
  while `SweepStore::is_running` the shell does not start a manual run, so
  the toolbar Run is disabled ("A parameter sweep is running — manual Run is
  paused") and the palette offers Cancel, which cancels the sweep.
* **Cancellation is synchronous and generation-guarded.**  `cancel_job`
  finalises the job at once (running and pending variants become `cancelled`,
  finished ones keep results and diaries, the in-flight one gets a partial
  CANCELLED diary, a never-started one none), drops its queue and calls
  `SolverRunner::abandon`, which stops the solver and forgets the job: any late
  settle (a worker's last words, a cooperative cancel returning a partial
  result) is dropped by job id, so a cancelled job can never flip back to done
  and a new solve may start immediately.
* **Diaries.**  Every variant solve has its own `DiaryCollector` (created from the
  variant config, fed by the live progress, finalised on done / failure / cancel).
* **Rerun** resets failed / cancelled / pending variants (or all) and keeps
  completed ones with their results and diaries; the frozen configs are
  re-materialised from the base and hash-verified before solving.
* **Promote** re-materialises the variant's config, creates a saved simulation
  variant named `<target label> = <value>` whose patch is exactly the swept
  field, files the run under it (with the variant's own diary), shows it and
  switches to Results: one undoable edit, the base network untouched, the run not
  stale.
* **Export.**  CSV (one row per variant, provenance comments, one resolved unit
  per envelope column, spreadsheet-injection guarded) as in the TypeScript app;
  **JSON** (same provenance, raw SI) is an addition.
* **The tab.**  Target picker (grouped, filterable, the selected target stays
  visible), start / end / variants inputs that commit on blur / Enter with the
  unit named, or the option checklist (current marked, a validation reason inline
  on an unusable option, only the usable ones preselected), the values preview,
  the structural / per-variant errors, Run Sweep / Create / New sweep.  Job cards:
  status, summary, a sparkline, Start / Cancel / Rerun incomplete / Rerun all /
  Discard / Export, the stale and error banners, the live progress line and bar,
  the variants table (status, converged, detail, diary button, envelopes in the
  user's units, duration, Promote), a metric picker and an `egui_plot` summary
  chart (a line over the swept value, bars per option for an option sweep), and a
  diary window.  The outline's "Sweeps" rows open a job.
* **Differences from the web app.**  No log spacing: the definition accepts
  `linear` and `options` only and any other spacing is a structural error (the
  TypeScript test for it is ported).  The TypeScript store checked
  `preparingOperation` (a Save in flight); Save is synchronous here, so there is
  no such window.  A solver error on the web backend discards the worker, so the
  next variant pays a fresh worker start.  `Peak |mdot|` replaces `ṁ` (font).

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
5. **Sweep locking**: both directions (see "Parameter sweeps"). 6. **Cooperative cancel**: native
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
* Some symbols the React UI used (`✕`, `⧉`) are drawn with the icon font;
  text glyphs come from the UI font and its fallbacks (see "Icons and theme").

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

"3D view" in the canvas's view cluster projects the same model onto its physical `position`
(metres): per-axis fallback to the schematic, inferred axes on the authored
scale, orthographic camera with Iso and the six side presets in opposite pairs
(Front / Back, Top / Bottom, Right / Left; "Right" was "Side"). A primary
drag orbits (0.4° per pixel; a z-up turntable: pitch −90° looking up from
under the model to +90° looking down, yaw wraps), the triad marks both ends
of each axis, middle / right drag pans, node dragging and the
marquee are disabled, connect handles still work. Depth fades far elements and
stacks near ones above. The grid becomes a ground grid (`state::ground_grid`):
a horizontal plane under the model (z = 0, or the lowest element when the
model reaches below it) projected with the model's camera, on decade spacing
picked per zoom with the minor lines cross-fading, faded radially, with depth
and as the plane turns edge-on, with the world x and y axes drawn in the
triad's colours. The Grid toggle (G) hides it, as it hides the 2D grid. The view and the camera are session state in the store
(never dirty the document); a new document resets the camera (a variant switch
does not, unlike the TypeScript). Notes and subnetwork containers are dropped in
3D, as in the web build.

## Implemented and deferred, by inventory section

| § | Area | Status |
| --- | --- | --- |
| 1 | Shell: toolbar, outline, workspace tabs, command palette, health pill | done: Run / Cancel (locked while a sweep runs), the outline's Sweeps rows, Docs opens the site |
| 2.1–2.7, 2.9, 2.10, 2.14, 2.16 | Canvas: node placement, branch / conductor connect, selection and marquee, duplicate / repeat / split, labels and zoom tiers, notes, grid and snapping, subnetworks, hints, view options | done, then redesigned (no modes, the Parts panel replaces the rail, port drags connect without the "Connect with" chooser, see `docs/user-manual.md` §6.3–6.4). Ghost ports in subnetwork tabs are parked within 220 px of the member centroid |
| 2.8 | 3D / physical layout view | done: toggle, presets, orbit, pan, triad, readout, depth fade |
| 2.11–2.13 | Colour by result (chips in the canvas header, ramps, inline legend and its colour-range popover: the two-knob bar over the data range with end-colour dead zones, min / mid / max fields and "auto", as `LegendRangeSlider` / `ColorLegend` did, initial-values note, automatic on Run), the time control (play / pause / step / slider, `Slider` keys; in the results dock since the UX redesign), the selection's results in the inspector (replaces inspect mode), result readouts under element names | done |
| 2.15 | P&ID glyphs | simple painted glyphs for each component family (deliberately not the `PidSymbol.tsx` artwork: a glyph set that is legible at every zoom tier is what the canvas needs, and the symbol geometry has no behavioural contract) |
| 3 | Property editing: every entity and component type, multi-selection, unit-aware and formula fields, schedules, solid property specs, convection model | done, including the reacting-junction (combustor) editor (toggle, thermochemistry model, propellants, efficiency, product fluid, inlet roles) and its results readout (Pc, O/F, per-role mdot, CEA gas state, clamped / stale pills, read at the scrubber step). The component authoring dialog (§3.10) is done (see above); formula fields: see "Other deliberate differences" |
| 4 | Model Text (bidirectional sync, line-attributed errors) and Model Table | done |
| 5 | Setup: Solver, Physics, Fluids, Species, Units, Extensibility | done |
| 6 | Running | done: toolbar Run / Cancel / progress, palette commands, preflight, thread and web-worker backends, ownership and document-token guard |
| 7 | Results | done: explorer header with run selector, plots (tabs, rename, axis, path, compare overlays, channel picker with presets), interactive charts, findings, run details, result tables, solver diary, run history with baseline pinning, exports. **Intentionally not ported:** PNG chart export (a faithful 2x PNG needs a software rasteriser and a bundled font in both builds, megabytes of wasm for what the SVG export already carries: the same chart, legend and provenance footer, lossless; the web build's SVG opens in any browser or editor), and the focus-context graph / network graph / layout of `channelContext.ts` and the aggregate chart / row composition of `channelViews.ts` (nothing in the TypeScript UI calls them: they are exercised only by their own unit tests) |
| 8 | Sweeps | done (see "Parameter sweeps"): target catalogue and policies, definition validation, sequential execution, cancel, rerun, discard, stale banner, diaries, promote, CSV / JSON export, the Sweep tab |
| 9 | Variants: create, switch, rename, duplicate, delete, override marks, edits routed to the patch | done, with per-variant runs (a variant switch clears the displayed result, deleting a variant drops its runs) and Promote from a sweep |
| 10 | Persistence, files, sessions | New / Load / Save `.fn`, autosave, document token, dirty tracking, the provenance hash and trusted-source storage; the results mirror, Save writing `<name>.runs.json` beside the model, Load sniffing a runs sidecar and importing it (no confirmation), results discard with confirmation |
| 11 | Examples, templates, links | done (`--example`, `#example=`) |
| 12 | Custom component library | done (see "Custom component library"); no companion server: the platform supplies the library |
| 13 | Shortcuts | Ctrl/Cmd+K, Z, Shift+Z, D, S, `\`, Delete, copy/paste on the canvas; on the canvas also Ctrl/Cmd+Enter (Run), B N S A T (place at the pointer), P V O (arm), `/` (search parts), F (fit), G (grid), Space-drag (pan); Cancel through the palette; chart ←/→/Home/End; scrubber and legend sliders take the arrow keys. Bare keys never act while a field has focus or a dialog is open (`ui::ctx::shortcuts_allowed`) |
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
| `sweep_targets`, `sweep_variants`, `sweep_summary`, `sweep_ui`, `sweep_store` | `sweepTargets`, `sweepVariants`, `sweepSummary`, `sweepUi`, `sweepStore`.test.ts: every case, with the same assertions (the store's fake `SolverWorkerClient` became a scripted `SolveBackend` with the same four behaviours; `Object.isFrozen` became "the base is untouched and variants share nothing", the `preparingOperation` gate has no Rust counterpart), plus the field-table / registry check that replaces the TypeScript compile-time exhaustiveness, the lock in both directions, a late event after cancel, the shared preflight and a real steady sweep on the synchronous backend |
| `sweep_ui_smoke` | the Sweep tab through `egui_kittest`: a default sweep on an example run to completion by the buttons (synchronous backend), the table, CSV / JSON export, Promote, an option sweep, a blocked definition, a transient sweep, the diary window, and a scripted solver for lock-out, live progress and Cancel |
| `junction_ui` | `junctionUi.test.tsx`: the store actions, the editor (through the inspector) and the junction results at a time step |
| `results_ui` | UI smoke tests through `egui_kittest`: click Run, results tab, charts, time control, colour legend, cancel with a scripted solver, discard confirmation, Save writing the sidecar |
| `results_dock` | the dock through `egui_kittest`: it opens on Run, collapsing persists for the session, Run colours by pressure, chips recolour and the choice survives the next run, Quality only when two-phase, row click selects, default series with no clicks, the chilldown's opening view, view edits survive switching, preview → Keep → ×, the time control drives the canvas legend and the plot cursor, Space play / pause, idle frames |
| `default_series` | the default-series rule on every transient example solved for real (tank blowdown and chilldown pinned exactly; caps, distinctness and references for all) and the migration of a pre-views plot config to a Custom view |
| `icons`, `plot_toolbar` | the icon font (every `Icon` has a glyph in the subset), the plot toolbar through `egui_kittest` (gone controls, the ⋯ menu's items, plot options, Fit after a box zoom and the double-click fit, show / hide all, legend chips, the time control's steps, custom views add / duplicate / close, × and + Add → Clear, export reaching the platform) and the shared page frame's margins on Setup / Sweep / Results |
| `ui_interactions` | interaction regressions through `egui_kittest`, frame by frame: the command palette's dismissal (click outside, Escape, window blur, after a command, clean reopen), the time control's playback and stable layout, idle repaint with the pointer on a chart, keys not reaching the canvas behind a dialog or while typing, menus that stay open while used, clicking a formula suggestion |
| `canvas_ux`, `parts`, `next_step` | the modeless canvas through `egui_kittest` (box selection, Shift-add, Space / middle-drag and scroll pan, Ctrl/Cmd+scroll zoom, click to select and inspect), the Parts panel (search, drag-to-place, click-to-place, arming), port drags (to a node, into empty space), the type chip, the remembered type, shortcuts and typing, the start card, the canvas header and status pill, undo of every gesture, layout at 760 × 520, idle frames; and the pure catalogue |
| `edge_routing` | overlapping edges through `egui_kittest`: the owner's stacked column draws every edge apart and clear of other nodes, a lone edge stays straight, a click on a curve selects it, labels sit outside their curves, box selection with curves, the LOX thruster's frame budget (the router's rules are unit-tested in `ui/canvas/route.rs`) |
| `ux_canvas_snapshots` | developer aid: `OPENFLUME_UX_DIR=/tmp/ux cargo test -p openflume-app --test ux_canvas_snapshots` renders the canvas states at 1440 × 900, 1024 × 700 and 760 × 520 |
| `render_polish` | developer aid: `OPENFLUME_RENDER_DIR=docs/dev/ui-polish/after cargo test -p openflume-app --test render_polish` renders Model, Setup, Sweep and Results of four examples at wide, mid and narrow widths |
| `ux_snapshots` | developer aid: `OPENFLUME_UX_DIR=/tmp/ux cargo test -p openflume-app --test ux_snapshots` renders the results states (steady, blowdown, chilldown: after Run, a selection, the Results tab) at 1440 × 900 and 1024 × 700, (`ux_edge_routing`) the overlapping-edges fixture and the LOX, cryo and radiator examples as `edges-*-after.png`, and (`ux_setup_pages`) every Setup page at those sizes and 760 × 520; `OPENFLUME_UX_ONLY=<prefix>` limits the Setup pages rendered |
| `docs_figures` | developer aid: `OPENFLUME_DOCS_FIGURES=$PWD/docs/figures/user-manual cargo test -p openflume-app --test docs_figures` retakes the user-manual figures (1400 × 920 at 2×) |
| `design_tokens` | WCAG contrast of the colour roles on their surfaces, the accent scale's derivation, colour-map lightness and CVD (Machado 2009) behaviour, the categorical palette under CVD, the type / spacing scales, 24 px stock controls, the font chains and glyph coverage, the specimen without ID clashes |
| `design_lint` | the spacing-literal / raw-colour scanner (fails on any hit outside `ui/tokens.rs`; `OPENFLUME_DESIGN_LINT_REPORT=1` prints the count per file) |
| `setup_pages` | the Setup pages on `ui::form` through `egui_kittest`: every persisted setting edited through its control (one case each), the suggestion callouts, "No effect now" controls disabled exactly when `state::setup_summary` says, no overlap or overflow at 1440 × 900, 1024 × 700 and 760 × 520, no ID clash, idle after one frame. |
| `design_system_render` | developer aid: `OPENFLUME_DESIGN_DIR=/abs/dir cargo test -p openflume-app --test design_system_render` renders the specimen pages, the window-frame mock and the Model tab on the tokens |
| `render_png` | developer aid: `OPENFLUME_RENDER_DIR=/tmp/shots cargo test -p openflume-app --test render_png` writes screenshots (a no-op without the variable) |
