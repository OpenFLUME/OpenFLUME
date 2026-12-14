# UI polish pass (branch `port/ui-polish`)

Scope: `crates/app` only (plus one workspace dependency). Functionality is
unchanged; the pass fixes page padding, adds icons to the controls and rebuilds
the Results plotting experience.

## Screenshots

* `before/` – the app before the pass (native render, `render_polish` test).
* `after/` – the same scenes after (`OPENFLUME_RENDER_DIR=docs/dev/ui-polish/after
  cargo test -p openflume-app --test render_polish`). `tank-*` (transient),
  `junction-*` (steady, station plot), `cooldown-*` (44 channels, 40 drawn),
  `lh2-*` (multi-series, long run), `narrow-*` (820 px), `mid-*` (1000 px).
  `tank-results-hover.png` shows the crosshair and readout.
* `web/` – the web build (`trunk build --release`, served locally and driven in
  the in-app browser at 1000×700 CSS px, device pixel ratio 2): Model, Setup, Sweep,
  Results with the crosshair, a steady example's Results.

## What changed

| Area | Change |
| --- | --- |
| Padding | `theme::tab_page` (scroll area + `PAGE_MARGIN_X/Y` frame) wraps Setup, Sweep and Results; docks use `dock_frame`; the toolbar and tab strip `bar_frame`; dialogs `dialog_frame`; cards `card_frame` (sweep definition, disclosures, plot panels). One spacing scale in `ui::theme`. Docks truncate long names instead of widening; the outline's default width follows the window (200–250 px). |
| Icons | `ui::icons`: Phosphor Regular subset (77 glyphs, 20 KiB), `Icon` enum, `icon_button`, `icon_button_small`, `icon_button_state`, `icon_toggle`, `icon_text_button(_with)`, `icon_selectable`, `icon_menu`. Toolbar (New / Save / Load / Undo / Redo / Examples / Commands / Docs / Run / Cancel), workspace tabs, canvas rail and selection menu, outline (status, pin, discard, variants), inspector actions, dialogs, run history, sweep job cards, scrubber, results header and exports all have icons; icon-only buttons have tooltips and accessible labels. |
| Plot toolbar | Pan / box-zoom mode, zoom in / out, reset zoom, crosshair, sample markers, log scale, grid, legend, show / hide all, time-cursor stepper, copy CSV, export menu (CSV, SVG dark / light), settings popover. |
| Plot layout | Plot tabs with add / duplicate / rename / close; channel panel on the left (plotted list with swatches, values, show / hide, remove; search, filter, sort, presets; virtualised list); the panel folds above the plot below 620 px and can be hidden; compare-runs popover and chips; default plot height from the window; empty states. |
| Plot rendering | Legend chips with swatches (dashed for overlays), hover highlight, locate; linked x axes; crosshair rule through all stacked plots with value + unit readout; 1-2-5 ticks and label spacing (a 900 s axis showed only "0" before); log y axis; markers on by default for station / position axes. |

## Not done

* PNG export (still deliberately not ported, see `crates/app/README.md`).
* A y-axis link between stacked plots (they are different quantities); only x is linked.
* The built-in `egui_plot` legend is not used: its hidden-series state cannot be
  driven from the app, and the exports need the app's own hidden set.
* The Sweep summary chart keeps `egui_plot`'s default tick spacing.

## Sizes

| | before | after | delta |
| --- | --- | --- | --- |
| native release `openflume-app` | 22,377,872 B | 22,490,720 B | +112,848 B (+0.5 %) |
| web `openflume-app_bg.wasm` (wasm-opt z) | 10,507,748 B | 10,565,824 B | +58,076 B (+0.55 %) |
| same, gzip -9 | 3,863,619 B | 3,894,741 B | +31,122 B (+0.8 %) |
| worker wasm | 7,173,451 B | 7,173,451 B | 0 |
