# openflume-app

The OpenFLUME editor: one egui/eframe application that runs natively and in the
browser (wasm via trunk). It is the Rust port of `src/ui` (the React app); the
behavioural specification is `docs/dev/ui-inventory.md` (referred to as "§n"
below).

**Status: Phase A.** The architecture, the UI-agnostic state and the model
editor are done. Solving, results, charts, sweeps and run history are designed
for (the store keeps the staleness and document-token hooks they need) but not
implemented: the Run button is disabled and the Sweep and Results tabs are
placeholders.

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
| `store/` | The document store (`store.ts`): `mod` (struct, boot, `commit_config`, invariants), `edit` (field edits), `structural` (add/remove/duplicate/repeat/split/group), `variants`, `session` (new/load/example, text sync), `view` (selection, tabs, view prefs), `place`, `clipboard`. |
| `canvas_geometry`, `canvas_layout`, `connection_geometry`, `connection_rules` | Shared sizes, snapping, layout normalisation, connect-handle sides, topology rules. |
| `repeat_selection`, `formula_completion`, `formula_binding`, `fields` | Repeat/split analysis, formula completion and chips, JSON-round-trip component field access. |
| `units`, `format`, `js_fmt` | Unit presets and conversion; the significant-figure formatter, with JavaScript number formatting reproduced exactly. |
| `entity_summary`, `validation`, `palette`, `text_sync`, `zoom_tiers`, `workspace`, `schedule_parse`, `settings_json` | Hover cards, live validation / health pill / error → element matching, command list, text-view diagnostics, label density, tabs, clipboard schedule parsing, extensibility JSON. |
| `examples`, `example_link`, `problem_templates` | Examples embedded with `include_str!` from `examples/*.fn` (indexed by `examples/index.json`), startup links, new-model templates. |
| `persistence` | `Storage` trait, key names, `Prefs`. |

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
  (pan, zoom, move, marquee, connect), `overlays` has the rail, selection menu,
  connect chooser, minimap and note editor.
* `inspector/`: contextual editor for every entity and component type;
  `widgets` holds the unit-aware number field, formula field, schedule editor.
* `setup/`: Solver, Physics, Fluids, Species, Units, Extensibility.
* `palette`, `dialogs`, `model_views`: command palette (Ctrl/Cmd+K), confirm /
  new-model / repeat / split / issues dialogs, Model Text and Model Table.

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
4. **The run cap stays per variant** (applies with the run phase).
5. Sweep locking and 6. cooperative cancel: belong to the solver phases.
7. **Write-through autosave** (above).
8. **Schedule paste**: a paste text box on the schedule editor instead of a
   direct clipboard read. Canvas copy/paste uses the egui clipboard.
9. Hover timing is matched in behaviour, not pixels.
10. **`--example <slug>` replaces `#example=`** natively, with the same confirm
    over existing work.
11. Companion component library: deferred (see below).
12. **Results mirror**: deferred to the results phase.
13. **Load is an undo step** but does not restore runs (there are none yet).

Other deliberate differences from the TypeScript app:

* `remove_node` also removes a reacting junction attached to that node.
* Formula fields are a text edit with an autocomplete popup (Ctrl+Space, Tab or
  Enter accepts), a read-only chip strip and an `f(x)` browser window. The
  atomic chip delete and explode of the React chip editor are not ported.
  Completion offsets are byte offsets (the TypeScript used UTF-16).
* Unit choice is per quantity from the preferences; there is no per-field unit
  select.
* egui's bundled fonts lack some symbols the React UI used (`ṁ`, `✕`, `⧉`); the
  UI uses plain-text equivalents.

## Implemented and deferred, by inventory section

| § | Area | Status |
| --- | --- | --- |
| 1 | Shell: toolbar, outline, workspace tabs, command palette, health pill | done. Run is a disabled placeholder; Docs opens the site |
| 2.1–2.7, 2.9, 2.10, 2.14, 2.16 | Canvas: rail, node placement, branch / conductor connect, selection and marquee, duplicate / repeat / split, labels and zoom tiers, notes, grid and snapping, subnetworks, hints, view options | done. Ghost ports in subnetwork tabs are parked within 220 px of the member centroid |
| 2.8, 2.11–2.13 | 3D view, colour by result, time scrubber, inspect mode | deferred (need results / projection) |
| 2.15 | P&ID glyphs | simple painted glyphs for each component family |
| 3 | Property editing: every entity and component type, multi-selection, unit-aware and formula fields, schedules, solid property specs, convection model | done. Reacting junctions are a read-only summary plus Remove. The component authoring dialog (§3.10) and its "Create custom component" entry are omitted |
| 4 | Model Text (bidirectional sync, line-attributed errors) and Model Table | done |
| 5 | Setup: Solver, Physics, Fluids, Species, Units, Extensibility | done |
| 6–8 | Running, Results, Sweeps | deferred; placeholders |
| 9 | Variants: create, switch, rename, duplicate, delete, override marks, edits routed to the patch | done. Per-variant runs / sweeps are deferred |
| 10 | Persistence, files, sessions | New / Load / Save `.fn`, autosave, document token, dirty tracking. Provenance hash, results mirror and run files are deferred |
| 11 | Examples, templates, links | done (`--example`, `#example=`) |
| 12 | Custom component library | deferred |
| 13 | Shortcuts | Ctrl/Cmd+K, Z, Shift+Z, D, S, `\`, Delete, copy/paste on the canvas; Run / cancel shortcuts arrive with the solver |
| 14, 15 | Invariants and constants | state tests; constants live next to the code that uses them |

`core::validate::validate_network` is currently a stub that returns no
issues, and `validate_references` does not check node → group references.
The health pill and error → element matching are tested against synthetic
issue strings; real validation findings will appear once core implements it.

## Tests

`cargo test -p openflume-app`. The state tests are ports of the matching
`src/ui/tests/*.test.ts` files (assertions and tolerances kept):

| File | Ports |
| --- | --- |
| `format`, `units` | `format.test.ts`, `units.test.ts` |
| `store_actions` | model-editing half of `storeActions.test.ts` (run-history cases belong to the results phase) |
| `repeat_selection` | UI half of `repeatGuardParity`, pure parts of `repeatStore`, `repeatDialog`, `splitPipeDialog` |
| `formula_completion` | `formulaCompletion.test.ts` |
| `canvas_geometry` | `canvasGeometry`, `canvasLayout`, `connectionRules`, `connectionGeometry` |
| `examples`, `text_model` | `exampleLink`, `problemTemplates`, `examplesTextRoundTrip`, `textModelSync` |
| `view_policy` | `scheduleParse`, `settingsJson`, `zoomTiers`, `workspaceLayout`, `canvasVisibility`, `componentRegistry`, command palette |
| `shell_state` | `entitySummary`, live validation, health pill, error matching, clipboard, autosave and boot, `FileStorage` |
| `ui_smoke` | the whole shell run headless through `egui_kittest` (every example, every inspector kind, every Setup section, palette, subnetwork tab, startup links) |
| `render_png` | developer aid: `OPENFLUME_RENDER_DIR=/tmp/shots cargo test -p openflume-app --test render_png` writes screenshots (a no-op without the variable) |
