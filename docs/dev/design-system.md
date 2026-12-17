# OpenFLUME design system

The editor (`crates/app`) has one design system: **Apple's dark-mode
system colours, stacked by elevation, on IBM Carbon's structure**, drawn in
the platform's UI font, with a handful of OpenFLUME decisions. Every colour,
type style, spacing step, radius, stroke width, shadow and control size is a
token in [`crates/app/src/ui/tokens.rs`](../../crates/app/src/ui/tokens.rs);
`ui::theme::apply` maps them onto egui's style; `ui::surface` draws
elevation; `ui::components` holds the widgets; `ui::fonts` loads the type.
Nothing else defines a visual value.

* Specimen: palette command **"Design system specimen"** (hidden until
  typed) or `cargo run -p openflume-app -- --specimen`. Renders:
  `OPENFLUME_DESIGN_DIR=/abs/dir cargo test -p openflume-app --test design_system_render`
  (add `OPENFLUME_SYSTEM_FONTS=1` to render in this machine's UI font
  instead of the bundled Inter).
* Evidence: `uv run tools/design-tokens.py` (accent scale, contrast, maps,
  CVD), `crates/app/tests/design_tokens.rs` (the same checks on the shipped
  constants, the surface order), `tests/system_fonts.rs`,
  `tests/numeric_alignment.rs`.

![Foundations](design-system/specimen.png)

## 1. Sources

| Source | Version read | Used for |
| --- | --- | --- |
| Apple [Human Interface Guidelines: Color](https://developer.apple.com/design/human-interface-guidelines/color) | 2025-12-16 revision ("Liquid Glass"), read 2026-12-16 | `systemGray`…`systemGray6` and the tints (Red, Orange, Yellow, Green, Teal, Blue), dark and increased-contrast dark |
| UIKit, resolved on macOS 26.7 (Mac Catalyst, `UIColor.resolvedColor` with a dark trait collection) | macOS 26.7.3 | `systemFill`…`quaternarySystemFill`, `opaqueSeparator`, `link` (identical on iOS) |
| The iOS UIKit dark values as dumped from the runtime ([`NGSystemColorComparison`](https://noahgilmore.com/blog/dark-mode-uicolor-compatibility/)); WWDC19 session 214, "Implementing Dark Mode on iOS", for the elevated set | iOS 13+ | `systemBackground` and the grouped backgrounds (base and elevated), `label`…`quaternaryLabel`, `placeholderText`, `separator`. UIKit on a Mac resolves these to macOS values and the HIG shows them only as pictures, so the published iOS dump is the record |
| [`@carbon/themes`](https://github.com/carbon-design-system/carbon/tree/main/packages/themes) | 11.87.0 | role names (`layer-01`, `text-secondary`, `button-primary`, …) |
| [`@carbon/colors`](https://github.com/carbon-design-system/carbon/tree/main/packages/colors) | 11.63.0 | the gray lightness steps the accent is derived from; teal, orange, warm-gray steps of the diagram |
| [`@carbon/layout`](https://github.com/carbon-design-system/carbon/tree/main/packages/layout), [`@carbon/type`](https://github.com/carbon-design-system/carbon/tree/main/packages/type) | 11.64.0, 11.72.0 | spacing scale, `sm` / `xs` sizes, productive type sizes and line heights |
| [`@carbon/charts`](https://github.com/carbon-design-system/carbon-charts) | 1.27.28 | dark categorical palette (14, in order) |

Apache-2.0 notice for Carbon: `crates/app/LICENSE-Carbon`. Apple's colours
are values, not artwork; no Apple font or asset is shipped.

## 2. OpenFLUME's decisions

1. **iOS dark mode for every surface, label, fill and separator** (the
   owner's call), mapped onto Carbon's role names so screens name roles,
   not iOS colours (§3).
2. **Accent from the logo.** Ten OKLCH steps at the logo's hue (h 240.5°),
   each at the OKLab lightness of the Carbon gray step with the same number,
   chroma at the logo's (0.121) or the sRGB gamut edge. The logo `#197cb4`
   *is* step 60, the primary button. It replaces `systemBlue` (a second,
   competing blue) in `interactive`, `focus`, `link`, `button-primary`,
   `highlight`, `support-info` and every selected state.
3. **The platform's UI font** (the owner's call: "use whatever the system
   font is"), with one bundled fallback (§4).
4. **A 13 px body**: the macOS and Windows UI body size, and the IDEs' (§5).
5. **Two radii:** 4 px controls, 6 px surfaces (Carbon is square).
6. **Editor density:** exactly two control heights (§5).
7. **Colour maps per quantity**, checked for CVD (§7).
8. **Controls are fills, not outlines** (iOS): a secondary button is
   `secondarySystemFill`, a field `tertiarySystemFill`, sunken by an inner
   shadow; only the checkbox box keeps an edge (`systemGray`), since it has
   no fill to show it. Focus and errors draw the edge.
9. **Tooltips are the popover surface**, as in macOS.

### Accent scale on the new surfaces

![Accent](design-system/accent.png)

| step | hex | on background | layer-01 | layer-02 | layer-03 | white text on it | role |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 10 | `#eaf6ff` | 19.12 | 15.50 | 12.69 | 10.34 | 1.10 | accent tag text |
| 20 | `#c3e5ff` | 15.97 | 12.94 | 10.60 | 8.63 | 1.31 | **focus**, text on highlight (5.85 on 70) |
| 30 | `#8bcfff` | 12.47 | 10.10 | 8.27 | 6.74 | 1.68 | link hover |
| 40 | `#59b1ed` | 8.94 | 7.24 | 5.93 | 4.83 | 2.35 | **link-primary**, canvas selection |
| 50 | `#3b96cf` | 6.45 | 5.23 | 4.28 | 3.49 | 3.26 | **interactive**, support-info |
| 60 | `#197cb4` | 4.58 | 3.71 | 3.04 | 2.48 | **4.58** | **button-primary** (the logo) |
| 60-hover | `#006aa1` | | | | | 5.87 | button-primary-hover |
| 70 | `#005884` | 2.73 | 2.21 | 1.81 | 1.47 | 7.69 | **highlight** (selected rows, chips), accent tag fill |
| 80 | `#003d5e` | 1.83 | 1.48 | 1.21 | 1.01 | 11.48 | primary active |

Re-checked on the iOS surfaces, two steps moved. **Highlight** went from 80
to 70: on the menu level (`#3a3a3c`) step 80 is 1.01:1, an invisible
selection. **Focus** went from 30 to 20, because egui draws a selected label
in the focus colour and 30 on 70 is 4.36:1; 20 is 5.85:1 on the highlight
and ≥ 8.6:1 on every surface.

## 3. Tokens

### iOS colours → roles

| Role | iOS colour (dark) | Value | Use |
| --- | --- | --- | --- |
| `BACKGROUND` | `systemBackground` | `#000000` | level 0: canvas, tab pages, plot areas |
| `LAYER_01` | `secondarySystemBackground` (= `systemBackground` elevated) | `#1c1c1e` | level 1: tool windows, toolbar, tabs, status bar, cards |
| `LAYER_02` | `tertiarySystemBackground` (= `secondarySystemBackground` elevated) | `#2c2c2e` | levels 2–3: floating canvas controls, dialogs, palette |
| `LAYER_03` | `tertiarySystemBackground` elevated (= `systemGray4`) | `#3a3a3c` | levels 4–5: menus, popovers, combo lists, tooltips |
| `FIELD` / `BACKGROUND_ACTIVE` / `LAYER_ACTIVE_*` | `tertiarySystemFill` | 118 118 128 @ 24 % | fields, selects, segmented track; ghost pressed |
| `FIELD_HOVER`, `BUTTON_SECONDARY` | `secondarySystemFill` | 120 120 128 @ 32 % | secondary buttons; field hovered |
| `BUTTON_SECONDARY_HOVER`, `TAG_GRAY_BG` | `systemFill` | 120 120 128 @ 36 % | |
| `BUTTON_SECONDARY_ACTIVE` | `systemGray3` | `#48484a` | |
| `LAYER_HOVER_*`, `BACKGROUND_HOVER`, `BUTTON_DISABLED` | `quaternarySystemFill` | 118 118 128 @ 18 % | row and ghost hover |
| `BORDER_SUBTLE_00/01` | `separator` | 84 84 88 @ 60 % | the few hairlines iOS would draw (§3a "Separators") |
| `BORDER_STRONG_01` / `_02` | `systemGray` / `systemGray` increased contrast | `#8e8e93` / `#aeaeb2` | checkbox box at rest / hovered |
| `TEXT_PRIMARY`, `ICON_PRIMARY`, `TEXT_ON_COLOR` | `label` | `#ffffff` | body, values, titles |
| `TEXT_SECONDARY`, `TEXT_HELPER`, `ICON_SECONDARY` | `secondaryLabel` | 235 235 245 @ 60 % | field labels, helper, units, inactive tabs |
| `TEXT_DISABLED`, `ICON_DISABLED`, `BORDER_DISABLED` | `tertiaryLabel` | 235 235 245 @ 30 % | disabled and "no effect" |
| `TEXT_PLACEHOLDER` | `placeholderText` | 235 235 245 @ 30 % | |
| `TEXT_ERROR`, `BUTTON_DANGER_TEXT`, `TAG_RED_TEXT` | `systemRed`, increased contrast | `#ff6165` | error text |
| `SUPPORT_ERROR`, `DIAGRAM_AXIS_X` | `systemRed` | `#ff4245` | status icons, notification bars |
| `SUPPORT_WARNING` | `systemYellow` | `#ffd600` | |
| `SUPPORT_CAUTION` | `systemOrange` | `#ff9230` | |
| `SUPPORT_SUCCESS`, `DIAGRAM_AXIS_Y` | `systemGreen` | `#30d158` | |
| `TAG_GREEN_TEXT` | `systemGreen`, increased contrast | `#4ad968` | |
| `DIAGRAM_AXIS_Z` | `systemBlue` | `#0091ff` | the 3D triad only |
| `BUTTON_DANGER` (+hover, active) | `systemRed`, increased contrast **light** | `#e9152d` (15 % / 35 % darker) | white on it 4.56 / 5.97 / 8.76; white on `systemRed` would be 3.43 |
| `TAG_RED_BG`, `TAG_GREEN_BG` | the tint @ 16 % | | tinted, as iOS's tinted buttons |
| `DIAGRAM_GRID_MINOR/MAJOR/MAJOR_3D`, `DIAGRAM_GROUP_FILL/LINE`, `DIAGRAM_GHOST` | `systemGray6/5/4`, `systemGray6`/`2`, `systemGray` | | the drawing's neutrals on the black canvas |
| `SUPPORT_INFO`, `INTERACTIVE`, `FOCUS`, `HIGHLIGHT`, `LINK_*`, `BUTTON_PRIMARY*`, `SELECTION`, `TAG_ACCENT_*` | the accent (not `systemBlue`) | §2 | |
| `DIAGRAM_*` network hues, `NOTE_*` | Carbon teal / orange / cool-gray / warm-gray (kept) | | hue says which **network**, never a magnitude |

`SUPPORT_INFO` stays the accent and `systemTeal` is unused: the diagram's
fluid network is teal already, and a second blue would compete with the
logo's. `opaqueSeparator` (`#38383a`) is recorded in `tokens::ios` for
future use; nothing needs an opaque line today.

### Contrast (WCAG 2.2; `tests/design_tokens.rs`)

| | background | layer-01 | layer-02 | layer-03 | target |
| --- | --- | --- | --- | --- | --- |
| `label` | 21.00 | 17.01 | 13.94 | 11.35 | 4.5 |
| `secondaryLabel` | 6.36 | 5.94 | 5.29 | **4.58** | 4.5 |
| `tertiaryLabel` (disabled, exempt) | 2.24 | 2.48 | 2.40 | 2.27 | ≥ 2, a level below secondary |
| error text (`Level::error_text`: `#ff6165`; `#ff8285` on the popover level) | 7.15 | 5.79 | 4.74 | **4.75** | 4.5 |
| link (accent 40) | 8.94 | 7.24 | 5.93 | 4.83 | 4.5 |
| focus (accent 20) | 15.97 | 12.94 | 10.60 | 8.63 | 3 |
| interactive (accent 50) | 6.45 | 5.23 | 4.28 | 3.49 | 3 |
| checkbox edge `systemGray` | 6.44 | 5.22 | 4.27 | 3.48 | 3 |
| `systemRed` / `Yellow` / `Orange` / `Green` | 6.12 / 14.87 / 9.41 / 10.39 | | | 3.31 / 8.04 / 5.08 / 5.61 | 3 |
| a unit (`secondaryLabel`) inside a field (`Level::field`: `tertiarySystemFill`; 15 % on levels 2–3; `layer-02`, opaque, on 4–5) | 5.93 | 4.98 | **4.73** | **5.29** | 4.5 |

`secondaryLabel` sets the ceiling: on `systemGray3` (`#48484a`) it would be
3.9:1, so no surface is lighter than `#3a3a3c`. Text on a control is
`label` (≥ 8.0:1 on any fill on any level). Two roles take a **step per
level** instead of one value, because no single step clears 4.5:1 on all
four surfaces: error and destructive text (the accessible red, 20 % lighter
from the popover level up), and the field fill (a fainter fill on the
floating and modal levels, the level below, opaque, on the popover level).
`surface::level_of(ui)` finds the level a widget draws on (the background
layer is docked, windows are modal, a dialog registers its layer through
`surface::modal_dialog`, any other area is a popover, the strictest step,
which also passes on every lower level), and `components` ask it; no widget
special-cases its surface.

## 3a. Dimensional order and prominence

### Elevation (`tokens::elevation::Level`, `ui::surface`)

The canvas is the **content plane, at the bottom**: the network, the plots
and the results are what the user works on, so they sit on the deepest,
darkest surface and carry the most contrast; everything else is chrome
raised above it. iOS dark mode makes a higher surface lighter, so each level
takes the next iOS background.

| Level | What | Fill (iOS) | Rim | Top light | Shadow (y, blur, black) |
| --- | --- | --- | --- | --- | --- |
| 0 base | canvas, tab pages, plot areas | `systemBackground` `#000000` | | | |
| 1 docked | Parts / Outline, Inspector, Results dock, toolbar, editor tabs, status bar; cards on a page | `secondarySystemBackground` `#1c1c1e` | | white 6 % | none (docked) |
| 2 floating | in-canvas controls: selection bar, view cluster, global map, start card, connect hints and notices, 3D controls | `tertiarySystemBackground` `#2c2c2e` | white 6 % | +10 % | 2, 6, 40 % |
| 3 modal | dialogs, command palette, floating tool windows; with a 60 % black scrim | `#2c2c2e` (the elevated `secondarySystemBackground` a presented sheet takes) | 6 % | +10 % | 4, 12, 45 % |
| 4 popover | menus, popovers, combo lists, the colour-range editor, the type-chip list, the context menu | `tertiarySystemBackground` elevated `#3a3a3c` | 8 % | +14 % | 6, 16, 50 % |
| 5 tooltip | tooltips, toasts, the extend hint | `#3a3a3c` | 8 % | +14 % | as 4 (egui draws both with `popup_shadow`) |

**Popovers above modals.** A combo list opened inside a dialog must read
above the dialog, so the popover level is lighter than the modal level; the
modal is separated from what is behind it by the scrim instead. Four
fills carry six levels; within a fill the shadow and the order separate
them. Every surface level is strictly lighter than the one below, and no
level is darker, has a smaller shadow or a dimmer light than the one below
it (tested).

**Edge light.** Light comes from above. A raised surface has a 1 px rim
inside its edge (the frame's stroke: white at 6 % or 8 %) and a brighter
1 px line along its top (6 %, 10 %, 14 % more), stopping at the corner
radius; the shadow grows with the level. On the black canvas a shadow
cannot show, so there the rim and the top line are what lift a floating
control. A sunken surface (a field, a select, a segmented track, a checkbox
box) has a 1 px inner shadow along its top instead (black 45 %, then 18 %).
Docked regions meet edge to edge, so their top light is the only thing
between the toolbar and the docks, the docks and the status bar.

**One implementation.** `surface::frame(level)` gives a surface its fill,
rim, radius and shadow; `theme::style` gives egui's own popups, menus,
combos, tooltips and windows the popover / modal surface (`window_fill`,
`window_stroke`, `popup_shadow`, `window_shadow`). The top light and the
field shadow are painted by `surface::EdgeLight::light_edges`, called once at the end
of every frame: it walks the frame's shapes, recognises a surface by its
paint (a level's fill with its rim; the docked fill with square or surface
corners; the field fill with control corners) and appends the line to the
same layer with the surface's clip. So stock egui popups are lit exactly
like ours and no call site can forget. Cost: one pass over the shapes, a
few line segments, reused buffers; no tessellation beyond egui's own
shadows.

### Prominence

| Element class | Rule |
| --- | --- |
| The primary action (Run; Create / Save in a dialog) | the only accent fill on screen; white label |
| Selection and focus | accent: highlight 70 under selected rows and chips, the canvas halo 40, the focus ring 20; active toggles take the highlight |
| Secondary actions | a fill (`secondarySystemFill`), never an outline; ghost actions have no fill until hovered |
| Data: the network, plot series, result values | the strongest contrast: `label` values on the darkest plane; data colours from the maps and the categorical palette only |
| Chrome: panels, bars, headers | recedes: one level up, `secondaryLabel` for labels and inactive tabs, icons `secondaryLabel` until hovered |
| Disabled and "no effect" | one label level down (`tertiaryLabel`), with the reason as helper text |
| Status | the iOS tint, as an icon or a 3 px bar, never a filled block; text beside it in `label` |
| Destructive | red text (`#ff6165`) inline; the red fill only in the confirming dialog |

### Separators

Prefer elevation and spacing over lines. `separator` is drawn only where
iOS draws one: the split-view divider between the side docks and the
canvas column, under a section header in a property sheet or form, before
a menu's destructive group, between grouped rows of a list. Regions of one
level meet at the lower one's lit top edge, not at a line; cards have no
border (they are a level up); fields have no resting edge.

### Type (Carbon productive sizes; the system face; nothing below 12 px)

| Token | Carbon | Size / line | Weight | Use |
| --- | --- | --- | --- | --- |
| `font::HEADING_03` | heading-03 | 20 / 28 | 400 | page titles, empty-state headlines on pages |
| `font::HEADING_02` | heading-compact-02 | 16 / 22 | 600 | dialog and card titles (egui `Heading`) |
| `font::HEADING_01` | heading-compact-01 | **13** / 18 | 600 | tool-window titles, section headers |
| `font::BODY` | body-compact-01 | **13** / 18 | 400 | body, fields, buttons, rows, values (egui `Body`, `Button`) |
| `font::LABEL` | label-01 | 12 / 16 | 400 | field labels, tags, status bar, legends (egui `Small`) |
| `font::HELPER` | helper-text-01 | 12 / 16 | 400 | helper and error text (`paragraph`: Carbon's line height when it wraps) |
| `font::MONO` | code-02 | **13** / 20 | 400 | code, formulas, model text, ids (egui `Monospace`) |
| `font::MONO_SMALL` | code-01 | 12 / 16 | 400 | the convergence diary, logs |

No letter spacing: Carbon's tracking was tuned for Plex, and SF Pro's Text
optical size is spaced for small sizes (its `trak` table adds less than
±0.1 px at 12–13 pt). egui sets one line as the face's line box (SF Pro
1.18 em, Inter 1.21, Segoe UI 1.33); the button padding is computed from
the face that loaded, so a stock button stays 24 px on every platform.

## 4. The typeface

| Platform | Sans (Regular, SemiBold) | Mono | How |
| --- | --- | --- | --- |
| macOS | SF Pro, `/System/Library/Fonts/SFNS.ttf`; else Helvetica Neue (`HelveticaNeue.ttc`, the nearest weights) | SF Mono (`SFNSMono.ttf`); else Menlo | SF Pro is one variable font (wdth, opsz 17–96, GRAD, wght); its default instance is the Display cut at wght 400, 12 % narrower than the Text cut at 13 px, and SF Mono's default is Light. Rebuilt at the named Regular / Semibold instances with opsz at its Text end (17) |
| Windows | Segoe UI (`%WINDIR%\Fonts\segoeui.ttf`, `seguisb.ttf`) | Consolas (`consola.ttf`); else Cascadia Mono | static files with tabular digits: used as they are |
| Linux | `fc-match` `system-ui`, then `sans-serif`, Cantarell, Noto Sans, DejaVu Sans, at weight regular / semibold | `fc-match monospace`, then Noto Sans Mono, DejaVu Sans Mono | `fc-match -f '%{file}\n%{index}'` with a 2 s timeout; a variable match is rebuilt like SF Pro |
| web; none found | **Inter 4.1** (bundled) | egui's Hack (bundled by egui) | |

**Rebuilding a system face** (`ui::fonts::instance`). egui's backend
(`ab_glyph` over `ttf-parser`) cannot select a variable instance, does no
shaping and reads kerning only from a legacy `kern` table. So, once at
startup, the user's own font is rebuilt in memory: every cmap glyph is
outlined through `ttf-parser` at the chosen coordinates (gvar and HVAR
applied, composites flattened, CFF cubics approximated by quadratics) and
written back as a simple TrueType glyph; the `tnum` substitutions are baked
into the cmap; the GPOS kerning of printable ASCII becomes a `kern` table.
SF Pro and SF Mono rebuild in about 30 ms; the rebuilt faces are cached
in `<platform cache dir>/openflume/fonts`, keyed by the font file's path,
size and mtime and the instance, so later starts load them in about 1 ms
and an OS update that replaces the font rebuilds it. Nothing is shipped. A static face with tabular digits (Segoe UI) is used unchanged.

**The fallback: Inter, not Plex.** One face is bundled, for the web build
(egui rasterises its own text and cannot read system fonts), the headless
renders and a desktop without a UI font. Inter 4.1 Regular and SemiBold,
subset (Latin, Greek, punctuation, arrows, the math the UI uses) with
`tnum` and ASCII kerning baked in by `assets/fonts/fetch-fonts.py`: 46 KiB
each, against 590 KiB for the three Plex files it replaces. Inter is the
open face closest to SF Pro Text: a 13 px UI line sets within 1 % of SF's
width (Plex: 5 % narrower) with a 1.21 em line box (SF 1.18, Plex 1.30), so
the CI renders lay out like the native app. Its OFL has no Reserved Font
Name, so the subset keeps its name (Plex's does, which is why Plex had to
ship unmodified). Code without a system mono face sets in egui's Hack.

**Numbers.** SF Pro's and Inter's default figures are proportional; the
rebuild maps them to the tabular forms, so every style's digits advance
alike (tested on the bundled face and on SF Pro). Numeric table columns are
right-aligned, the last one too; the inspector's read-only values are
`components::value` (the number right-aligned in a 96 px cell, the unit
after it), so a column of values ends on one x and its units start on
one x (`tests/numeric_alignment.rs`). Not the system monospace: SF Mono,
Menlo and Consolas slash their zero, which reads as Ø beside engineering
units. Glyphs a face lacks fall back through the icon font, Inter,
`theme::FALLBACK_FONTS` (a Noto Sans subset: Greek, ṁ, ˣ, super/subscripts,
arrows, math) and egui's Hack (▲ ● ▾); `tests/glyph_coverage.rs` checks the
bundled chain, which is the one CI can see.

### Spacing, radius, size, stroke

| Token | Values |
| --- | --- |
| `space::S01 … S09` | 2, 4, 8, 12, 16, 24, 32, 40, 48 (Carbon `spacing-01…09`; nothing else) |
| `radius::CONTROL` / `SURFACE` | 4 / 6 |
| `size::CONTROL_SM` / `CONTROL_XS` | 32 / 24 |
| `size::ICON` / `INDICATOR` | 16 (icons) / 14 (checkbox box, select caret) |
| `size::INSPECTOR_LABEL_WIDTH` | 128 (the inspector's label column; `FORM_LABEL_WIDTH` 192 is Setup's) |
| `size::VALUE_NUMBER_WIDTH` / `VALUE_UNIT_WIDTH` | 96 / 64 (a read-only value's number cell, and the room kept for its unit) |
| `font::diagram(zoom)` | text that is part of the drawing (a note's text): `LABEL` × zoom, clamped to 8–16 px; the one text allowed under 12 px, because it is a zoomed-out picture, not UI |
| `stroke::BORDER` / `FOCUS` / `NOTIFICATION_BAR` | 1 / 2 / 3 |
| `diagram::EDGE_BOW_SPACING` / `EDGE_BOW_MAX_FRACTION` | 14 screen px between the lanes of a fan of overlapping edges / a bow never deeper than 0.45 of its edge (`ui/canvas/route.rs`) |
| `diagram::EDGE_GLYPH_CLEARANCE` / `EDGE_OVERLAP_DISTANCE` / `EDGE_OVERLAP_MIN_RUN` / `EDGE_COLLINEAR_DEGREES` | 6 px kept round a node a curve bends past / edges closer than 4 px along 12 px, at under 6°, overlap |
| `diagram::EDGE_SIDE_HYSTERESIS` / `EDGE_FLATTEN_TOLERANCE` | 14 px a curve pays to change sides (no flip-flop while dragging) / 0.2 px tessellation error |
| `diagram::NODE_LABEL_EDGE_REACH` | 48 px beyond a node's glyph within which its own edges keep its name off them (the name tries above, right, left) |
| `elevation::*` | per level, §3a |

egui mapping (`theme::style`): item spacing 8 × 4; button padding 8 × (24 −
the face's 13 px row, halved and rounded down, since egui's button margins
are whole pixels) with `interact_size` making up the rest, so a stock
button *and* combo box are exactly 24 px (tested); `interact_size` 40 × 24;
window margin 16; menu margin 8 × 4; thin scroll bars; widget states: rest =
fill, no edge; hover = the next fill; active = pressed fill; open =
interactive edge; selection = `HIGHLIGHT` with the `FOCUS` stroke.

## 5. Density: calibrated against IDEs

| | VS Code | JetBrains New UI | Zed | Carbon | **OpenFLUME** |
| --- | --- | --- | --- | --- | --- |
| UI text | 13 px (Segoe / SF) | 13 px Inter | 16 px default | 14 px | **13 px system face** (SF, Segoe; Inter on the web) |
| List / tree row | 22 px | 24 (compact 22; Classic 20) | dense list items ≈ 24–28 | `xs` 24 | **24** |
| Tabs | 35 classic; 32 bar / 24 tab modern | 40 (compact 32) | 32 | `sm` 32 | **32** |
| Toolbar / title bar | 35 | 40 (compact 32) | ≈ 34 | `sm` 32 | **32** |
| Tool-window / pane header | 22 | 40 (compact 32) | 32 | | **32** |
| Status bar | 22 | ≈ 30 (compact ≈ 24) | ≈ 28 | | **24** |
| Panel padding | 8 | 8–12 | 8 | 16 | **8** |

Sources: VS Code `editorTabsControl.ts` (`EDITOR_TAB_HEIGHT`),
`statusbarPart.ts` (`HEIGHT = 22`), the list widget's 22 px rows; JetBrains
New UI docs and `ide.override.*.rowHeight` registry values; Zed
`crates/ui` (`Tab::container_height` = `Base32`, `ui_font_size` 16).

**Decision.** Keep Carbon's 32 / 24 px heights and 12 px labels; set the
14 px styles at 13 px. IDEs converge on 24 px rows and 32 px bars in their
compact modes, which are Carbon's `xs` and `sm`. 13 px is the macOS (13 pt
body) and Windows (Segoe UI 9 pt = 12 px, 13 px in VS Code) UI size, and in
the system faces it sets at x-heights of 6.8 px (SF Pro Text, 0.526 em) and
7.1 px (Inter, 0.546 em), inside the IDEs' 6.6–7.1 px. Body to label stays
one step (13 / 12) plus colour; headings carry weight (SemiBold), not size.

## 6. Patterns (IDE conventions, applied)

![Window frame](design-system/frame.png)

* **Window frame.** Toolbar (32, `layer-01`: OpenFLUME, the model name,
  icon-only New / Load / Save / Undo / Redo, Examples; Run, the one primary
  action, at the right before Commands / Docs / About) · left tool window
  (Parts / Outline) · editor tabs (32) over the canvas header (32, on
  `background`) and canvas · results dock below the canvas · inspector on
  the right · status bar (24). All docked (level 1, `layer-01`) over the
  canvas plane; regions of one level meet at the lower one's lit top edge,
  the side docks at a `separator` divider; no shadows on docked regions. On a narrow strip the tabs drop
  their icons and use XS padding rather than be cut off.
* **Tool window.** A 32 px header row: `HEADING_01` title left, XS ghost
  icon actions right (`components::tool_window_header`; the left dock's
  header is the Parts / Outline segmented switch and the hide action). No
  padding above the header (it lines up with the editor tabs), 8 at the
  sides and below. A tool window with nothing to show has an empty state.
* **Tree / outline rows.** 24 px, full width; icon 16, label `BODY`
  `TEXT_SECONDARY` (selected: `TEXT_PRIMARY`), detail `LABEL`
  `TEXT_HELPER`; indent 16 per level with a 1 px `border-subtle-01`
  indentation guide; a section row has a disclosure caret and a
  `HEADING_01` title with its count as the detail; row actions trail on the
  right (`components::ListRow`, `list_row`, `list_hint` for an empty
  section's hint). The outline, the Parts list and the palette use it.
* **Row highlight.** Hover `layer-hover-01`; selected `highlight` (selection
  keeps its colour when the panel loses focus); radius `CONTROL`. The same
  everywhere: outline, parts, tables, menus, palette.
* **Property inspector** (JetBrains / Xcode). Labels in one column
  (`LABEL` `TEXT_SECONDARY`, 192 px wide in Setup, 128 in the inspector),
  editors fill the rest, one 24 px row per property, sections with a
  `HEADING_01` header and a hairline above, in sentence case
  (`components::property_row`, `section_header_with`). A label wider than
  its column goes above its editor rather than being cut. Units sit inside
  the field on the right. Read-only values are `components::value`: `BODY`,
  the number right-aligned in its cell, the unit after it in
  `secondaryLabel`, not `MONO`. The header names the selection: "Node · Tank".
* **Editor tabs.** 32 px on `layer-01`; the selected tab takes the content's
  layer (`background`) and a 2 px `interactive` indicator on top; others
  `TEXT_SECONDARY`, hover `layer-hover-01` (`components::tabs`).
* **Status bar.** 24 px on `layer-01`, `LABEL`: run state (icon + support
  colour; this is the old toolbar status pill, with its "Status: …" label
  and its click action), issues count, fluid · mode on the left; save state
  and the unit preset (a menu) on the right. Items are clickable where they
  lead somewhere (issues → the issues list, fluid · mode → Setup → Fluids).
* **Views.** The quantity views of the results (Pressure, Temperature, …)
  are selectable chips (`components::chip`: ghost, `highlight` when on)
  because custom views carry their own rename and close actions; the colour
  quantities of the canvas header, with no such actions, are one
  `segmented` control.
* **Command palette.** Centred, 560 px, the modal level over the scrim;
  a search field on top; rows 24 px with the label left and a `LABEL` hint
  (category · shortcut) right; arrow keys move the highlight, Enter runs,
  Esc closes; developer commands are hidden until typed.
* **Focus rings** only for keyboard focus: egui focuses buttons only from
  the keyboard, so the `FOCUS` ring (2 px inside the edge, 1 px inset gap)
  never lingers after a click. Fields show focus with their edge.

## 7. Colour maps

Out-of-range values keep the end colours (`ColorMap::sample` clamps; the
colour-range slider relies on it). Signed quantities keep a domain centred
on zero, drawn with the quantity's own map. Strips: normal vision, then
deuteranopia, protanopia, tritanopia (Machado 2009).

| Map | Quantities | Source (licence) | OKLab L | min ΔE adjacent (of 33) N / D / P / T | ends ΔE N / D / P / T |
| --- | --- | --- | --- | --- | --- |
| `Magnitude` | pressure, mass flow, ΔP, all others | viridis t ∈ [0.15, 1] (CC0) | 0.39 → 0.92, monotonic in all four | .020 / .017 / .012 / .003 | .61 / .62 / .60 / .53 |
| `Temperature` | temperature | Moreland smooth cool-warm, 2009 (public algorithm) | 0.48 → 0.90 → 0.49, monotonic per half in all four | .017 / .015 / .015 / .016 | .31 / .27 / .25 / .30 |
| `Quality` | vapour quality 0–1 | magma t ∈ [0.25, 0.98] (CC0) | 0.35 → 0.96, monotonic in all four | .021 / .016 / .010 / .011 | .65 / .65 / .64 / .61 |

![Magnitude](design-system/map-magnitude.png)
![Temperature](design-system/map-temperature.png)
![Quality](design-system/map-quality.png)

Carbon's own sequential palettes are single-hue (weak at 33 levels) and its
diverging ones end near black, which vanishes on the dark canvas, so we use
the established maps. The darkest 15 % / 25 % of viridis / magma is cut so
the low end stays visible on the black canvas (2.1:1 / 1.7:1 against it; colour
fills sit inside an outlined glyph). Viridis under tritanopia has a nearly
flat stretch in hue but keeps rising in lightness, which carries the order.

**Categorical** (plot series): Carbon dark 14, taken in
`state::chart_math::SERIES_ORDER`: Carbon's first four (purple-60,
cyan-40, teal-60, magenta-40), then yellow-40, orange-60, green-30,
cyan-20, red-50, blue-50, teal-40, purple-30, magenta-60. Carbon's own
order puts magenta-40 and red-50 fourth and fifth (0.133 apart: the pink
and red walls of a five-series chilldown looked alike) and blue-50 eighth,
next to cyan-40; red-10, its near-white, is left out because white is the
**preview**'s colour (`PLOT_PREVIEW`, dashed), so a previewed series never
looks like a plotted one. Minimum pairwise OKLab distance among the first
n (Carbon's order in brackets):

| | n = 4 | n = 5 | n = 6 | n = 8 |
| --- | --- | --- | --- | --- |
| normal | .230 (.230) | .229 (.133) | .207 (.133) | .176 (.105) |
| every CVD | .108 (.108) | .073 (.053) | .073 (.053) | .072 (.053) |

The first eight stay ≥ 0.07 apart under every CVD and ≥ 0.17 for normal
vision (tested, and on the colours a chilldown plot actually assigns);
beyond eight, series also need dashes or direct labels.

**Series colours are per element, in order.** `state::chart_math::SeriesSlots`
(session-only) gives each element the next categorical colour the first
time any view plots it, and the element keeps it in every view: Tank is the
same colour in the Pressure and Temperature views, in the dock and in the
Results tab. So the first elements a user sees get the CVD-safe first
eight. Two different elements of one chart never share a colour while a
slot is free; overlays (baseline, compared runs) take their primary's
colour, each run in its own dash; the preview is white, dashed; boundary
references are `PLOT_REFERENCE` (`systemGray`), a 1 px line dashed on whole
pixels with a labelled value, never a series. The table lives in
`state::colormap::CATEGORICAL` (the headless plot model needs it);
`tokens::colormap::CATEGORICAL` is the same table as `Color32`.

![Categorical](design-system/categorical.png)

## 8. Components

![Controls](design-system/specimen-controls.png)
![Patterns](design-system/specimen-patterns.png)

| Need | Use | Not |
| --- | --- | --- |
| The one main action of a view or dialog (Run, Create, Save in a dialog) | `ButtonKind::Primary` | two primaries side by side |
| Alternatives beside it (Cancel, Export…) | `Secondary` | |
| Toolbar, row and inline actions | `Ghost` (icon-only: `icon_button`, tooltip = label) | framed buttons in toolbars |
| A destructive action confirmed by a dialog | `Danger` in the dialog; `DangerGhost` inline | red text on a normal button |
| Text / number input | `Field` (label above, unit inside, helper or error below; inspector: `Field::bare` in a `property_row`) | a bare `TextEdit` |
| One of a list | `select` (truncates; caret from the icon font) | radio groups of more than 3 |
| A setting that changes the model or the result | `checkbox` | an eye |
| Show / hide something on screen only | `eye_toggle` | a checkbox |
| A tool or view mode that stays on | `icon_toggle` (pressed = highlight) | |
| Views of the same content (quantity, mode) | `segmented` chips | tabs |
| Pages or documents | `tabs` | segmented chips |
| Metadata, status words | `tag` (gray, accent, green, red; 20 px, text-sized) | buttons styled as tags |
| A message about the current state | `inline_notification` (error, warning, success, info; optional ghost action) | coloured paragraphs |
| An input another setting makes irrelevant | `no_effect(reason)`: disabled + "No effect: …" helper | hiding it |
| Nothing to show yet | `empty_state` (icon, headline, one line, optional primary) | a blank panel |
| Section of a form or inspector | `section_header` / `form::section` | uppercase small text |
| Hover help | tooltip: plain sentence, first clause = the control's name | tooltips that repeat the label |
| More actions | ghost `⋯` icon menu; menus on the popover level, 24 px items, destructive last in `TEXT_ERROR` after a separator | |

Setup forms use `ui::form` (`section`, `advanced`, `Row` with `.help`,
`.no_effect`, `.unit`, `.select`, `.checkbox`, `.number`), now styled by
the tokens; preview:

![Setup form](design-system/specimen-setup.png)

## 9. Do and don't

* **Do** name a role (`color::TEXT_HELPER`), never a hex, a `Color32::from_*`
  or `Color32::WHITE`. **Don't** add a colour to a screen: add a role to the
  tokens, with its contrast, or reuse one.
* **Do** use `font::*` styles; **don't** call `RichText::size` or build a
  `FontId`. Four sizes exist: 12, 13, 16, 20.
* **Do** space with `space::S01…S09`; **don't** write `add_space(6.0)`.
  Related items 4–8, groups 12–16, sections 24.
* **Do** make every one-line control 24 or 32 px; **don't** add a third
  height.
* **Do** use `radius::CONTROL` for anything you click and `SURFACE` for
  anything that contains; **don't** round to taste.
* **Do** keep the accent for interaction and selection; **don't** use it for
  decoration, headings or a network's colour.
* **Do** colour data with the quantity's map and the categorical palette;
  **don't** reuse diagram or support colours for data.
* **Do** show disabled-because-irrelevant controls with the reason; **don't**
  hide them.
* **Do** show focus rings for keyboard focus only.
* **Do** give a surface its level (`surface::frame(Level::…)`,
  `surface::floating`, `theme::dialog_frame`); **don't** build a frame with a
  fill and a shadow by hand, or draw your own highlight: `light_edges`
  recognises surfaces by their paint.
* **Do** separate with elevation and spacing; **don't** add a hairline iOS
  would not draw, or an outline to a button or a field at rest.

## 10. Enforcement and migration

* `crates/app/clippy.toml` bans `Color32::from_*`, `FontId::{new,
  proportional, monospace}`, `RichText::size`, `CornerRadius::same`;
  `tests/design_lint.rs` scans for numeric `add_space` / `item_spacing` /
  `.size(` / `corner_radius(` literals, raw `Color32::` constants and
  `FontId` constructors outside `ui/tokens.rs`. Both are **on for the whole
  crate, with no allow-list**: only `ui/tokens.rs` constructs a value. The
  `design-lint` feature remains as a no-op so existing commands work
  (`OPENFLUME_DESIGN_LINT_REPORT=1 cargo test -p openflume-app --test design_lint -- --nocapture`
  prints the count per file).
* Every screen is migrated (Setup on `ui::form`, the rest on
  `ui::components`). The old `theme::BG_0 … NOTE_EDGE`, `SPACE_*` names
  remain as aliases of roles for code not yet renamed; new code names the
  role. [Before](design-system/app-before.png) /
  [tokens only, before the migration](design-system/app-tokens-only.png) /
  [migrated, Carbon g100](design-system/app-migrated.png) /
  [iOS surfaces, Inter](design-system/app-surfaces.png) /
  [iOS surfaces, SF Pro (the native app on macOS)](design-system/app-surfaces-sf.png).

![iOS surfaces in SF Pro](design-system/app-surfaces-sf.png)
