# OpenFLUME design system

The editor (`crates/app`) has one design system: **IBM Carbon** with a
handful of OpenFLUME decisions. Every colour, type style, spacing step,
radius, stroke width and control size is a token in
[`crates/app/src/ui/tokens.rs`](../../crates/app/src/ui/tokens.rs);
`ui::theme::apply` maps them onto egui's style; `ui::components` holds the
widgets. Nothing else defines a visual value.

* Specimen: palette command **"Design system specimen"** (hidden until
  typed) or `cargo run -p openflume-app -- --specimen`. Renders:
  `OPENFLUME_DESIGN_DIR=/abs/dir cargo test -p openflume-app --test design_system_render`.
* Evidence: `uv run tools/design-tokens.py` (accent scale, contrast, maps,
  CVD) and `crates/app/tests/design_tokens.rs` (the same checks on the
  shipped constants).

![Foundations](design-system/specimen.png)

## 1. What we adopted from Carbon

| Carbon | Version read | Used for |
| --- | --- | --- |
| [`@carbon/themes`](https://github.com/carbon-design-system/carbon/tree/main/packages/themes) | 11.87.0 | g100 / g90 roles; button, tag, notification component tokens |
| [`@carbon/colors`](https://github.com/carbon-design-system/carbon/tree/main/packages/colors) | 11.63.0 | gray, teal, orange, warm-gray steps |
| [`@carbon/layout`](https://github.com/carbon-design-system/carbon/tree/main/packages/layout) | 11.64.0 | spacing scale, `sm` / `xs` sizes |
| [`@carbon/type`](https://github.com/carbon-design-system/carbon/tree/main/packages/type) | 11.72.0 | productive styles: sizes, line heights, letter spacing |
| [`@carbon/charts`](https://github.com/carbon-design-system/carbon-charts) | 1.27.28 | dark categorical palette (14, in order) |

Values were read from the published npm packages (repository `main` at
`c7999bc3`, 2026-12-16), not retyped from the website. Apache-2.0 notice:
`crates/app/LICENSE-Carbon`. Carbon's guidance we follow as written:
[colour roles and layering](https://carbondesignsystem.com/elements/color/tokens/),
[productive type](https://carbondesignsystem.com/elements/typography/type-sets/),
[spacing](https://carbondesignsystem.com/elements/spacing/overview/),
[button usage](https://carbondesignsystem.com/components/button/usage/),
[notifications](https://carbondesignsystem.com/components/notification/usage/),
[data-viz colour](https://carbondesignsystem.com/data-visualization/color-palettes/).

**Layering.** g100 for the app, g90 for what floats above it: the canvas and
tab pages sit on `background` (#161616); docks, toolbars, the status bar
and cards on `layer-01` (#262626); menus, popovers, tooltips and dialogs on
`layer-02` (#393939, which is g90's `layer-01`). Dark themes separate layers
by lightness; floating surfaces add one soft shadow.

## 2. OpenFLUME's decisions

1. **Accent from the logo.** Ten OKLCH steps at the logo's hue (h 240.5°),
   each at the OKLab lightness of the Carbon gray step with the same number,
   chroma at the logo's (0.121) or the sRGB gamut edge. The logo `#197cb4`
   *is* step 60, the step Carbon uses for `button-primary`, so the brand blue
   is the primary button and the scale inherits Carbon's contrast structure.
   It replaces Carbon blue in `interactive`, `focus`, `link-primary`,
   `button-primary`, `highlight`, `support-info` and every selected state.
2. **IBM Plex Sans and Plex Mono** (IBM, OFL with Reserved Font Name
   "Plex"): Sans Regular and SemiBold, Mono Regular, the unmodified release
   files. Carbon's own typeface. It replaced Atkinson Hyperlegible, whose
   slashed zero reads as Ø (diameter) in an engineering UI; Plex Sans's zero
   is plain and its figures are tabular by default.
3. **A 13 px body** (Carbon: 14): body, heading-01 and code-02 are set at
   13 px, calibrated against IDEs (§4).
4. **Two radii:** 4 px controls, 6 px surfaces (Carbon is square).
5. **Editor density:** exactly two control heights, calibrated against IDEs
   (§4).
6. **Colour maps per quantity**, checked for CVD (§6).
7. **Fields are inset** (`field` = `background`, one step *below* the layer,
   with a `border-strong-01` edge): egui's stock buttons and text fields share
   one widget style, so a field must differ by fill, not only by its bottom
   border as in Carbon.
8. **Secondary buttons are a raised layer** (`layer-02` + border), not
   Carbon's gray 60, which is too heavy at editor density. Ghost buttons use
   `text-primary` (Carbon: link blue) so toolbars stay calm.
9. **Tooltips are dark** (`layer-02`), not Carbon's inverse, as in IDEs.

### Accent scale

![Accent](design-system/accent.png)

| step | hex | on background | on layer-01 | on layer-02 | white text on it | role |
| --- | --- | --- | --- | --- | --- | --- |
| 10 | `#eaf6ff` | 16.48 | 13.78 | 10.52 | 1.10 | accent tag text |
| 20 | `#c3e5ff` | 13.76 | 11.51 | 8.78 | 1.31 | |
| 30 | `#8bcfff` | 10.74 | 8.98 | 6.86 | 1.68 | **focus**, text on highlight, link hover |
| 40 | `#59b1ed` | 7.70 | 6.44 | 4.91 | 2.35 | **link-primary**, canvas selection |
| 50 | `#3b96cf` | 5.56 | 4.65 | 3.55 | 3.26 | **interactive**, border-interactive, support-info |
| 60 | `#197cb4` | 3.95 | 3.30 | 2.52 | **4.58** | **button-primary** (the logo) |
| 60-hover | `#006aa1` | | | | 5.87 | button-primary-hover |
| 70 | `#005884` | 2.35 | 1.97 | 1.50 | 7.69 | accent tag fill |
| 80 | `#003d5e` | 1.58 | 1.32 | 1.01 | 11.48 | **highlight** (selected rows, chips), primary active |
| 90 | `#002941` | 1.20 | 1.00 | 1.30 | 15.07 | |
| 100 | `#001829` | 1.00 | 1.19 | 1.56 | 18.06 | |

Text steps need ≥ 4.5:1 on all three surfaces (40 and lighter); the focus
ring ≥ 3:1 (30: ≥ 6.86, and 6.82 on `highlight`).

## 3. Tokens

### Colour roles (g100 unless noted; contrast on background / layer-01 / layer-02)

| Role | Value | Contrast | Use |
| --- | --- | --- | --- |
| `BACKGROUND` | #161616 | | canvas, tab pages, plot areas |
| `LAYER_01` | #262626 | | docks, toolbar, status bar, cards |
| `LAYER_02` | #393939 | | menus, popovers, tooltips, dialogs, notifications |
| `LAYER_03` | #525252 | | |
| `LAYER_HOVER_01/02` | #333333 / #474747 | | row hover |
| `FIELD` / `FIELD_HOVER` | #161616 / #262626 | | inset text fields, checkbox boxes |
| `BACKGROUND_HOVER/ACTIVE` | gray 50 at 16 % / 40 % | | ghost hover / press on any layer |
| `BORDER_SUBTLE_00` | #393939 | | dividers on background |
| `BORDER_SUBTLE_01` | #525252 | | dividers on layers, window edges |
| `BORDER_STRONG_01` | #6f6f6f | 3.60 / 3.01 / 2.30 | control edges at rest (background, layer-01) |
| `BORDER_STRONG_02` | #8d8d8d | 5.45 / 4.56 / 3.48 | hovered edges; edges on layer-02 |
| `TEXT_PRIMARY` | #f4f4f4 | 16.45 / 13.76 / 10.50 | body, values |
| `TEXT_SECONDARY` | #c6c6c6 | 10.59 / 8.86 / 6.76 | labels, inactive tabs |
| `TEXT_HELPER` | #a8a8a8 | 7.61 / 6.36 / 4.86 | helper, units, captions |
| `TEXT_ERROR` | #ff8389 | 7.63 / 6.38 / 4.87 | error text |
| `TEXT_PLACEHOLDER` / `TEXT_DISABLED` | #f4f4f4 at 40 % / 25 % | | (exempt) |
| `LINK_PRIMARY` | accent 40 | 7.70 / 6.44 / 4.91 | links, active filter text |
| `INTERACTIVE` | accent 50 | 5.56 / 4.65 / 3.55 | checked, slider fill, tab indicator |
| `FOCUS` | accent 30 | 10.74 / 8.98 / 6.86 | keyboard focus ring, focused field edge |
| `HIGHLIGHT` / `TEXT_ON_HIGHLIGHT` | accent 80 / accent 30 (6.82) | | selected rows, chips, pressed toggles |
| `BUTTON_PRIMARY` (+hover, active) | accent 60 / 60-hover / 80 | white 4.58 / 5.87 / 11.48 | |
| `BUTTON_SECONDARY` (+hover, active) | #393939 / #474747 / #525252 | | |
| `BUTTON_DANGER` (+hover, active) | #da1e28 / #b81921 / #750e13 | white 5.0 | |
| `SUPPORT_ERROR/WARNING/SUCCESS/INFO/CAUTION` | #fa4d56 / #f1c21b / #42be65 / accent 50 / #ff832b | ≥ 3.44 on all | status icons, notification bars |
| `TAG_{GRAY,ACCENT,GREEN,RED}_{BG,TEXT}` | Carbon tag tokens (blue → accent) | ≥ 4.5 | |
| `DIAGRAM_*` | teal 50 / teal 30 fluid, cool-gray 40 branches, orange 50 / 70 / 30 / 40 thermal, warm-gray notes | | the canvas: hue says which **network**, never a magnitude |
| `DIAGRAM_AXIS_X/Y/Z` | red 50 / green 40 / blue 50 | | the 3D view's axis triad and ground axes: the CAD X-red, Y-green, Z-blue convention (added with the migration: the spec had no role for it; letters in `TEXT_INVERSE`) |

### Type (Carbon productive; IBM Plex; nothing below 12 px)

| Token | Carbon | Size / line | Weight | Use |
| --- | --- | --- | --- | --- |
| `font::HEADING_03` | heading-03 | 20 / 28 | 400 | page titles, empty-state headlines on pages |
| `font::HEADING_02` | heading-compact-02 | 16 / 22 | 600 | dialog and card titles (egui `Heading`) |
| `font::HEADING_01` | heading-compact-01 | **13** / 18 | 600 | tool-window titles, section headers |
| `font::BODY` | body-compact-01 | **13** / 18 | 400 | body, fields, buttons, rows, values (egui `Body`, `Button`) |
| `font::LABEL` | label-01 | 12 / 16 | 400 | field labels, tags, status bar, legends (egui `Small`) |
| `font::HELPER` | helper-text-01 | 12 / 16 | 400 | helper and error text |
| `font::MONO` | code-02 | **13** / 20 | 400 | code, formulas, model text, ids (egui `Monospace`) |
| `font::MONO_SMALL` | code-01 | 12 / 16 | 400 | the convergence diary, logs |

**Numbers use Plex Sans.** Its default figures are tabular (every digit
advances 600 / 1000 em in Regular and SemiBold; `tests/design_tokens.rs`
checks it), so columns of values line up in `BODY` and `LABEL` with no
OpenType `tnum` (egui does no shaping, so it could not select it) and no
modified font. This beats the alternatives: Plex Mono for numeric columns
would bring its dotted zero, which reads as a symbol beside engineering
units, and a `tnum`-swapped subset would be a renamed derivative under the
OFL (Reserved Font Name "Plex") to maintain. `MONO` is for code only.
Glyphs Plex lacks (ˣ, ⋯ and other math operators; Greek and µ in Mono) fall
back through `theme::FALLBACK_FONTS` (Noto Sans Regular subset: Greek, ṁ,
ˣ, super/subscripts, arrows, math) and then egui's Hack (▲ ● ▾). egui sets
one line as the font's line box (1.3 em, Plex's hhea ascent + descent);
Carbon's line heights apply to multi-line text.

### Spacing, radius, size, stroke, elevation

| Token | Values |
| --- | --- |
| `space::S01 … S09` | 2, 4, 8, 12, 16, 24, 32, 40, 48 (Carbon `spacing-01…09`; nothing else) |
| `radius::CONTROL` / `SURFACE` | 4 / 6 |
| `size::CONTROL_SM` / `CONTROL_XS` | 32 / 24 |
| `size::ICON` / `INDICATOR` | 16 (icons) / 14 (checkbox box, select caret) |
| `size::INSPECTOR_LABEL_WIDTH` | 128 (the inspector's label column; `FORM_LABEL_WIDTH` 192 is Setup's) |
| `font::diagram(zoom)` | text that is part of the drawing (a note's text): `LABEL` × zoom, clamped to 8–16 px; the one text allowed under 12 px, because it is a zoomed-out picture, not UI |
| `stroke::BORDER` / `FOCUS` / `NOTIFICATION_BAR` | 1 / 2 / 3 |
| `elevation::FLOATING` | 0 2 px 6 px, black 30 % (Carbon's menu shadow) |

egui mapping (`theme::style`): item spacing 8 × 4; button padding 8 × 3
(24 − the 17 px body row, halved and rounded down, since egui's button
margins are whole pixels) with `interact_size` making up the last pixel, so
a stock button *and* combo box are exactly 24 px (checked by a test; this is
what fixes the "More ▾" clipping class);
`interact_size` 40 × 24; window margin 16; menu margin 8 × 4; thin scroll
bars; widget states: rest = raised secondary / inset field with a strong
edge, hover = hover layer + strong-02 edge, active = pressed layer,
open = interactive edge; selection = `HIGHLIGHT` with `FOCUS` stroke.

## 4. Density: calibrated against IDEs

| | VS Code | JetBrains New UI | Zed | Carbon | **OpenFLUME** |
| --- | --- | --- | --- | --- | --- |
| UI text | 13 px (Segoe / SF) | 13 px Inter | 16 px default | 14 px | **13 px Plex** |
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
compact modes, which are Carbon's `xs` and `sm`. IDEs set 13 px text in
Inter / SF / Segoe (x-height ≈ 0.51–0.55 em, 6.6–7.1 px). Plex's x-height is
0.516 em: 14 px Plex is 7.2 px, above that range, and in the renders its
fields and rows read a size larger than the 12 px labels beside them;
13 px Plex is 6.7 px, inside it. (With Atkinson, x-height 0.496 em, 14 px
was the match.) Body to label stays one step (13 / 12) plus colour and
case; headings carry weight (SemiBold), not size.

## 5. Patterns (IDE conventions, applied)

![Window frame](design-system/frame.png)

* **Window frame.** Toolbar (32, `layer-01`: OpenFLUME, the model name,
  icon-only New / Load / Save / Undo / Redo, Examples; Run, the one primary
  action, at the right before Commands / Docs / About) · left tool window
  (Parts / Outline) · editor tabs (32) over the canvas header (32, on
  `background`) and canvas · results dock below the canvas · inspector on
  the right · status bar (24). Hairlines (`border-subtle-00`) between
  regions; no shadows on docked regions. On a narrow strip the tabs drop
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
  the field on the right. Read-only values use `BODY` (Plex Sans's tabular
  figures), not `MONO`. The header names the selection: "Node · Tank".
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
* **Command palette.** Centred, 560 px, `layer-02` with the floating shadow;
  a search field on top; rows 24 px with the label left and a `LABEL` hint
  (category · shortcut) right; arrow keys move the highlight, Enter runs,
  Esc closes; developer commands are hidden until typed.
* **Focus rings** only for keyboard focus: egui focuses buttons only from
  the keyboard, so the `FOCUS` ring (2 px inside the edge, 1 px inset gap)
  never lingers after a click. Fields show focus with their edge.

## 6. Colour maps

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
the low end stays visible on the canvas (1.8:1 / 1.5:1 against it; colour
fills sit inside an outlined glyph). Viridis under tritanopia has a nearly
flat stretch in hue but keeps rising in lightness, which carries the order.

**Categorical** (plot series): Carbon dark 14 in order. Minimum pairwise
OKLab distance among the first n:

| | n = 4 | n = 6 | n = 8 | n = 14 |
| --- | --- | --- | --- | --- |
| normal | .230 | .133 | .105 | .097 |
| deuteranopia | .153 | .126 | .062 (purple-60 ~ blue-50) | .057 |
| protanopia | .108 | .053 (teal-60 ~ red-50) | .053 | .053 |
| tritanopia | .111 | .111 | .072 | .024 (cyan-40 ~ teal-40) |

The first eight stay ≥ 0.05 apart under every CVD (tested); beyond eight,
series also need dashes or direct labels.

**Series colours are per element, in order.** `state::chart_math::SeriesSlots`
(session-only) gives each element the next categorical colour the first
time any view plots it, and the element keeps it in every view: Tank is the
same colour in the Pressure and Temperature views, in the dock and in the
Results tab. So the first elements a user sees get the CVD-safe first
eight. Two different elements of one chart never share a colour while a
slot is free; overlays (baseline, compared runs) take their primary's
colour, dashed; boundary references are gray 50, dashed. The table lives in
`state::colormap::CATEGORICAL` (the headless plot model needs it);
`tokens::colormap::CATEGORICAL` is the same table as `Color32`.

![Categorical](design-system/categorical.png)

## 7. Components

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
| More actions | ghost `⋯` icon menu; menus on `layer-02`, 24 px items, destructive last in `TEXT_ERROR` after a separator | |

Setup forms use `ui::form` (`section`, `advanced`, `Row` with `.help`,
`.no_effect`, `.unit`, `.select`, `.checkbox`, `.number`), now styled by
the tokens; preview:

![Setup form](design-system/specimen-setup.png)

## 8. Do and don't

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

## 9. Enforcement and migration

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
  [migrated](design-system/app-migrated.png).
