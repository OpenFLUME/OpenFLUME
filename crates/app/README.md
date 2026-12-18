# openflume-app

The OpenFLUME editor: one egui/eframe application that runs natively and in
the browser (wasm through trunk).

```
cargo run -p openflume-app                         # native
cargo run -p openflume-app -- --example tank-blowdown
cd crates/app && trunk serve                       # web, http://127.0.0.1:8080/#example=tank-blowdown
cd crates/app && trunk build --release             # static site in crates/app/dist
```

Install trunk once with `cargo install trunk --locked`.

The desktop packages (macOS .dmg, Windows .msi, Linux .deb and AppImage) are
configured in `[package.metadata.packager]` of `Cargo.toml`, with their
templates in `packaging/`, and built by cargo-packager in `release.yml`
([releasing](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/releasing.md)).
A model path argument (`openflume-app model.fn`) opens that model, which is
how the Windows and Linux file associations open `.fn` files.
`state::cli_tool` is **Install command-line tool**; on Windows, `build.rs`
embeds the icon in the executable.

## Architecture

```
src/
  lib.rs, main.rs        entry points (native run_native; wasm WebRunner on #openflume_canvas)
  state/                 UI-agnostic: no egui imports, no I/O except through `Storage`
  platform/              persistence, file dialogs, solver backends; one implementation per target
  ui/                    egui presentation; reads and mutates a `state::Store`
tests/                   state, shell and kittest UI tests
index.html, Trunk.toml   web build
```

Dependencies point one way: `ui` → `state`, `platform` → `state`, `state` →
`openflume-core`. `state` never names egui, so everything the editor decides
(what a click does to the model, what is undoable, what is dirty, what is
valid) is tested without a window.

### `state`

| Module | Role |
| --- | --- |
| `store/` | The document store: `mod` (struct, boot, `commit_config`, invariants), `edit`, `structural` (add, remove, duplicate, repeat, split, group), `variants`, `session` (new, load, example, text sync), `view` (selection, tabs, view prefs, 3D camera), `place`, `clipboard`, `library`, `results`. |
| `canvas_geometry`, `canvas_layout`, `connection_geometry`, `connection_rules` | Shared sizes, snapping, layout normalization, connect-handle sides, topology rules. |
| `next_step`, `validation` | The canvas header's next-step pill (the first blocking validation issue phrased as an action, or "Ready"), live validation, the health and run-state pills, error-to-element matching. |
| `parts`, `palette` | The Parts panel catalog (groups, keywords, shortcuts) and the command list. |
| `repeat_selection`, `formula_completion`, `formula_binding`, `formula_chip_edit`, `formula_browser_layout`, `fields` | Repeat and split analysis, formula completion and chips, component field access. |
| `units`, `format`, `js_fmt` | Unit presets and conversion, the significant-figure formatter, JavaScript number formatting. |
| `component_library`, `component_trust`, `component_authoring`, `library_scan` | Custom components: parsing, palette tool ids, embedding and drift, SHA-256 consent and the run preflight, the authoring form that generates Rhai, scan bounds. |
| `projection3d`, `physical_layout`, `ground_grid` | The orthographic camera, schematic-to-physical placement and the ground grid of the 3D view. |
| `provenance` | Config hash, SHA-256, settings summary and provenance header lines. |
| `examples`, `example_link`, `problem_templates` | Examples embedded from `examples/*.fn` (indexed by `examples/index.json`), startup links, new-model templates. |
| `persistence` | The `Storage` trait, key names, `Prefs`. |
| `solve`, `solver_runner`, `run_controller` | What crosses the solver boundary, the job queue `SolverRunner` with its `SolveBackend`s, and run orchestration with variant ownership. See "Running solves". |
| `run_history`, `runs_file`, `run_diary_session`, `run_discard`, `run_comparison` | Run records and the per-variant ring buffer, the `.runs.json` sidecar and storage mirror, the diary lifecycle, the comparison CSV. |
| `convergence_diary`, `diary_presentation` | The bounded, deterministic convergence diary and its labels and exports. |
| `channels`, `channel_views`, `channel_explorer`, `channel_export`, `csv` | The result channel registry, keys and resolution, the aggregate presets, value formatting and search, channel CSV. |
| `result_plots`, `plot_series`, `plot_view`, `flow_path`, `default_series`, `chart_math`, `chart_export` | The plot model, axis rules and overlays, flow paths and profiles, the default-series rule, series colors, chart CSV and SVG. |
| `color_data`, `canvas_readouts`, `selection_inspect`, `analysis_shell`, `result_tables` | Color ramps, legend domains and result snapshots; the values under element names; the selection's results; the run strip; result tables and time-series CSV. |
| `sweep/` | Parameter sweeps. See "Parameter sweeps". |
| `solid_property_ui`, `junction_ui`, `setup_summary` | Material names and property summaries, the reacting-junction editor and readout, the Setup pages' summaries and "No effect now" rules. |

**One invariant ties the store together.** The store holds the base network
(what is saved) and the active variant. `config` is `apply_variant(base,
active)`, and is what the canvas, inspector and validator read. Every
mutation goes through `commit_config`, which routes the change to the base
(no variant active) or to the variant's patch (`diff_variant`) and then
recomputes `config`. `Store::check_invariants` asserts the identity, and the
tests call it after every action.

`Store::edit(closure)` is the standard mutation. It pushes an undo step only
if the config changed. Notes, reorder and canvas moves do not mark a
displayed result stale. Dirty tracking compares a `SaveSnapshot(revision)`
taken at save time.

### `platform`

| | native (`cfg(not(wasm32))`) | web (`wasm32`) |
| --- | --- | --- |
| Storage | one JSON file per key in `<config dir>/OpenFLUME` (`$OPENFLUME_CONFIG_DIR` overrides), atomic temp file and rename | `localStorage` |
| Component library | a directory of `*.component.rhai` (`$LIBRARY_DIR`, else the folder chosen in the library window, else `library/components`), symlink-safe, bounded, exclusive create | the four bundled components plus imported files in `localStorage` |
| Save / Load | `rfd` dialogs | download / file upload |
| Startup link | `--example <slug>`, or a model path | `#example=<slug>` |
| Command-line tool | macOS: a link in `/usr/local/bin` to the CLI in the bundle (`osascript` for the password prompt); Windows, Linux: a note | a note |

Every file dialog is asynchronous: `Platform::open_dialog` answers through a
`DialogReply`, and the shell's `FileDialogs` polls it each frame, so the window
keeps drawing. Natively the `rfd` dialog starts on the UI thread (a sheet on
macOS) and is awaited, with the file I/O, on a helper thread. The web file
input answers Cancel on its `cancel` event or, where a browser lacks it, when
the page regains focus and no `change` follows within 400 ms
(`platform::picker`). One dialog at a time: a request made while one is open
is dropped. A failed write is reported as "Failed to save <file>: <reason>".

Both builds use the same storage keys (`fluids-network-config-v1`, …).
Native-only dependencies (`rfd`, `dirs`, `env_logger`) sit behind
`cfg(not(target_arch = "wasm32"))`.

### `ui`

`StudioApp` (`ui/app.rs`) owns the `Store`, the `Platform`, the live
validation and all presentation state, and implements `eframe::App`.

* `tokens`, `theme`, `surface`, `components`, `fonts`, `icons`, `form`: the
  design system (see "Design system").
* `outline`: the left dock (variant picker, filter, sections, override marks,
  hover cards, drag reorder). `parts`: the Parts panel beside it.
* `canvas/`: `scene` describes what to draw, `route` fans overlapping edges
  into curves, `paint` and `glyphs` draw, `mod` is the interaction state
  machine (no modes: scroll, Space-drag or middle-drag pans, pinch or
  Ctrl/Cmd + scroll zooms, a plain drag draws a selection box, port drags
  connect), `overlays` (view cluster, selection bar, type chip, context menu,
  minimap, note editor), `physical` (the 3D view), `header` (Fluid and Mode
  chips, the next-step pill, the start card), `result_panels` (the color chips
  and inline legend).
* `inspector/`: the editor for every entity and component type, including
  the reacting junction; `widgets` holds the unit-aware number field, the
  formula field and the schedule editor.
* `setup/`: Solver, Physics, Fluids, Species, Units, Extensibility, on
  `ui::form`.
* `results/`: the results dock and the Results tab: `dock`, `time_control`,
  `plots` (view chips, series picker, preview and Keep), `chart` (the
  `egui_plot` charts, legend and ⋯ menu), `tables`, `diary`, `history`,
  `findings`.
* `sweep/`: the Sweep tab.
* `library`, `palette`, `dialogs`, `model_views`: the component library
  window, the command palette (Ctrl/Cmd+K), dialogs, Model text and Model
  Table.

## Design system

Every color, type style, spacing step, radius, stroke and control size is a
token in `ui/tokens.rs`. Clippy (`clippy.toml`) and `tests/design_lint.rs`
ban raw values everywhere else in the crate. The spec, with token tables,
contrast ratios and component rules, is
[`docs/dev/design-system.md`](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/design-system.md).
The specimen opens from the palette ("Design system specimen") or with
`cargo run -p openflume-app -- --specimen`.

Text is set in the platform's UI font, read at startup and rebuilt in memory
at its Text optical size with tabular figures (`ui::fonts`). The web build,
the headless renders and a system without a UI font use the bundled Inter 4.1
subset. Glyphs a face lacks fall back to the icon font, Inter, a Noto Sans
subset (`assets/fonts/noto-sans-fallback.ttf`) and egui's Hack;
`tests/glyph_coverage.rs` fails when a shown character has no glyph. Each
font's license file in `assets/fonts/` must travel with it.

Icons are a subset of Phosphor Regular (`assets/fonts/phosphor-subset.ttf`,
MIT). `ui::icons::Icon` names every glyph; after adding one, run
`python3 crates/app/assets/fonts/subset-icons.py` (needs `fonttools`).
`tests/icons.rs` fails if a glyph is missing from the subset. An icon
button's accessible label is the head of its tooltip, which is how the tests
find it.

The window and Dock icon is `assets/icon-256.png`: the "O" mark of
`docs/public/favicon.svg` on a white tile. `uv run tools/render-app-icon.py`
renders it together with the package icons in `packaging/icons` (`.icns`,
`.ico` and PNGs). The web favicon is the bare SVG (`assets/favicon.svg`, kept
identical by `tests/icons.rs`).

## Running solves

`StudioApp` owns a `RunController` over a `SolverRunner`. The platform
supplies the `SolveBackend`, so the run path is UI-agnostic and tested with a
synchronous or scripted backend.

| backend | where the solve runs | cancel |
| --- | --- | --- |
| native `ThreadBackend` | one `std::thread` (64 MiB stack) per job; events through an `mpsc` channel | cooperative: the `CancelToken` is checked once per Newton iteration, so a canceled transient returns its partial trajectory |
| web `WorkerBackend` | a dedicated Web Worker running this crate's own wasm (`openflume-worker`, built by trunk with `data-type="worker"`); config and messages are JSON strings | the worker is terminated and respawned on the next run; the partial data is the last progress report |
| `InlineBackend` | the calling thread, to completion | none; for tests and the headless harness |

The solver is a blocking call and cannot be resumed from a `spawn_local`
task, so the web build keeps the page responsive with a second thread, which
on the web is a Worker. The wasm module is instantiated a second time, a
solve pays one JSON round trip (`NaN` travels as `null`), and the worker is
created on the first Run, after a `Ready` handshake.

Run rules (`run_controller`): one run at a time. The preflight
(`prepare_run_config`: trust, local-component embedding, validation) runs
before any diary exists. The owner (variant id, document token) is captured
with the config snapshot, so a completion is filed under the variant it
started from and dropped when the document was replaced. Cancel finalizes a
partial diary and files no record. Progress is throttled to 10 Hz in
`execute_solve`. Sweeps submit their solves through the same `SolverRunner`,
so Run and a sweep never overlap.

## Results

* **Store** (`store/results`): the displayed result belongs to the variant
  that produced it. Runs are a ring buffer of 10 per variant, mirrored to
  storage (`fluids-network-runs-v1`); a reload reattaches the runs of the same
  document token.
* **Dock**: Run keeps the Model tab, colors the canvas by pressure
  (temperature when pressure does not vary) and opens the dock unless it was
  collapsed this session. Steady runs show compact tables; transient runs show
  the plot.
* **Views** (`result_plots::PlotKind`): Pressure, Temperature, Mass flow and
  Quality (two-phase only), the Profile along the main flow path, and Custom
  views. A view with `auto` set draws the default-series rule's picks
  (`state::default_series`). Constant boundaries are labeled reference lines,
  never series. The canvas selection is previewed white and dashed, with Keep.
* **Time**: one control writes the store's `time_index`, which the canvas
  colors and labels, the inspector and the plot cursor read.
* **Plots**: a time plot draws one series per channel, placed on the run's
  own steps by time. Spatial axes draw one line per quantity. A pinned
  baseline and up to four compared runs overlay in their primary's color,
  each in its own dash.
* **Charts** (`egui_plot`): a drag zooms a box, Shift + drag pans, Ctrl +
  scroll or pinch zooms, a double-click or Fit fits, a drag on the time
  cursor scrubs. Ticks and grid lines follow `chart_math::axis_ticks` (1-2-5
  steps, labels never touching).
* **Exports**: channel CSV, chart CSV and SVG (the view on screen), table and
  time-series CSV, the comparison CSV, the diary as JSON or text, and the
  `.runs.json` sidecar. Charts do not export PNG: a faithful PNG would need a
  software rasterizer and a bundled font in both builds, and the SVG carries
  the same chart losslessly.

## Parameter sweeps

A sweep varies one field over a linear range (1–25 variants, inclusive) or an
explicit list of options, and solves each variant in turn. All decisions live
in `state::sweep`; the Sweep tab only paints.

* **Session-only.** The `SweepStore` is separate from the document `Store`.
  It reads the document at job creation (a frozen `Arc<NetworkConfig>` with
  its hash), at start (preflight inputs) and for the manual-run gate, and
  writes it only on Promote. Nothing is persisted. Later edits raise a stale
  banner.
* **Targets** (`targets.rs`): settings, fluid- and solid-node fields, every
  component's and conductor's scalar fields, and the option axes. Only finite
  scalars that exist are offered; formula-bound fields never are. Values are
  SI. A value is applied through the config's JSON form and decoded again, so
  a variant is always a valid model.
* **Execution.** One variant at a time through the shared runner. A failed
  variant is recorded and the sweep continues. The preflight runs on the
  frozen base first; a refusal fails the job before any solve.
* **Mutual exclusion.** A sweep does not start while a manual run is active,
  and Run is disabled while a sweep runs.
* **Cancel** finalizes the job at once and calls `SolverRunner::abandon`, so a
  late event of the canceled solve is dropped by job id.
* **Rerun** keeps completed variants; the frozen configs are rebuilt from the
  base and hash-checked.
* **Promote** creates a saved variant named `<target> = <value>` whose patch is
  the swept field, files the run under it and shows it: one undoable edit.
* **Export**: CSV with provenance comments (spreadsheet-injection guarded) and
  JSON in raw SI.

## Autosave

Every committed edit writes the base network to storage at once, atomically.
A failed write does not fail the edit: it sets `Store::persist_error`, shown
as "autosave failed" in the status bar. An autosave that does not decode is
backed up under `fluids-network-config-v1.unreadable` and never overwritten
silently.

## Custom component library

User components are Rhai scripts (`*.component.rhai`, `docs/usercode.md`).

* **Discovery** runs a script's top level once in the sandbox to read its
  metadata; `pressure_drop` and `heat` are never called. A malformed file is
  skipped and reported. Of two files with one key, the first by path wins.
* **Scan bounds**: 256 KiB per file, 256 files, 4 MiB in total, in path
  order, so a library always yields the same listing. Native scans refuse
  symlink escapes and directory cycles.
* **Embedding and drift**: Save embeds each referenced library component that
  is not embedded; existing embedded source is never replaced silently. A
  branch whose embedded copy differs from the library offers "Update to local
  source".
* **Trust** (`component_trust`): consent is by SHA-256 of the exact source
  bytes. An embedded source is trusted when it equals the library copy, ships
  with the app, or was approved. Loading a file with anything else asks first,
  and the run preflight blocks untrusted code.
* **Authoring**: the form generates the Rhai source from metadata, a
  parameter list and the function bodies, checks the bodies by compiling a
  wrapper, and creates `<slug>.component.rhai` exclusively.

## 3D view

The 3D view projects the model onto its physical `position` (meters), with a
per-axis fallback to the schematic. The camera is orthographic, with Iso and
six side presets (Front / Back, Top / Bottom, Right / Left). A primary drag
orbits as a z-up turntable, middle or right drag pans, node dragging and box
selection are off, and connect handles work. The grid is a ground plane under
the model (`state::ground_grid`). The camera is session state; a new document
resets it. Notes and subnetwork containers are not drawn in 3D.

## Tests

`cargo test -p openflume-app`. The state tests run without a window; the
`ui_*`, `results_*`, `canvas_ux`, `sweep_ui_smoke`, `setup_pages`,
`plot_toolbar` and `ui_interactions` tests drive the shell headless through
`egui_kittest`. `provenance` checks every example's config hash against
`tests/golden/config_hashes.json`.

Developer aids, no-ops unless their variable is set:

| test | renders |
| --- | --- |
| `docs_figures` | `OPENFLUME_DOCS_FIGURES=$PWD/docs/figures/user-manual`: the user-manual figures (1400 × 920 at 2×) |
| `design_system_render` | `OPENFLUME_DESIGN_DIR=/abs/dir`: the specimen pages, the window-frame mock and the Model tab |
| `ux_snapshots`, `ux_canvas_snapshots` | `OPENFLUME_UX_DIR=/tmp/ux`: results, canvas and Setup states at 1440 × 900, 1024 × 700 and 760 × 520 (`OPENFLUME_UX_ONLY=<prefix>` limits the Setup pages) |
| `render_polish` | `OPENFLUME_RENDER_DIR=/tmp/shots`: Model, Setup, Sweep and Results of four examples at three widths |
| `render_png` | `OPENFLUME_RENDER_DIR=/tmp/shots`: screenshots |
