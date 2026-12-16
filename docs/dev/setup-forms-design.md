# Setup forms: diagnosis

**Status (ux/ds-setup):** every Setup page is now built from `ui/form.rs` on
the design tokens, as planned at the end of this note; the findings below
describe the pages before that migration. Regressions:
`crates/app/tests/setup_pages.rs`.

Input to the design-system work. It records why the Setup pages (Physics and
Solver first) read badly, with evidence from renders and code, and the
structural components ready for the new tokens. It doesn't pick tokens: colour,
type, spacing and radius come from the adopted design system.

Renders: `OPENFLUME_UX_DIR=<dir> cargo test -p openflume-app --test ux_snapshots ux_setup_pages`
renders every Setup page at 1440×900, 1024×700 and 760×520. Crops are in
`figures/setup-forms/`. The full set is outside the repo, in
`~/code/openflume-ux-redesign/setup/before/`.

![Physics, 1440 wide](figures/setup-forms/before-physics.png)
![Solver, adaptive stepping](figures/setup-forms/before-solver-adaptive.png)

## Findings

1. **Inverted hierarchy.** `widgets::section` draws headings at 10 pt `TEXT_3`
   (#858585), all caps. Field labels (`widgets::labelled`) are 10.5 pt
   `TEXT_2` (#b5b5b5). So a heading is smaller and dimmer than the labels it
   groups, and the full-width rule under it is the only thing that shows a
   new group. Control text is 12.5 pt, so the values outrank everything else.
2. **Rules do the grouping, and they sit in the wrong place.** Each section
   stacks about 10 px of space, the heading, a 720 px rule (`ui.separator()`)
   and about 10 px of space. The heading is as far from the group above it as
   from its own fields. The page has one more rule under the tab strip, so it
   opens with two rules in a row. The rules run the full form width, but the
   controls take 120–190 px, so the lines are the strongest shapes on the page.
3. **Help is missing, and the "no effect" reasons are gone.** The 0.4 React
   page had help next to almost every control. The port dropped nearly all of
   it: the ΔP formula, the scheme trade-off, the audit advice, the absolute
   tolerance note and "Steady mode only". The Physics disabled-scheme select
   and the disabled audit checkbox don't say why they're inactive, and the
   audit still shows a tick. Solver hides the steady-solver select in
   transient mode instead of saying why it doesn't apply. The formulation
   summary is now a 10.5 pt line squeezed between two controls.
4. **Label placement is inconsistent.**
   - Labels sit above controls on Solver, Physics, Fluids and Species, and beside
     them on Units (a `Grid` at body size `TEXT_1`).
   - Checkboxes carry their own text.
   - Species property columns show their values with no species names.
   - "End Time [s]" puts the unit in the label, while other fields have no unit at all.
5. **Width and line length.** At 1440 px the form fills 720 px but the
   controls fill 120–190 px, leaving a ragged left strip under long rules.
   Field widths are literals in each page (90, 120, 130, 190, 220). Long
   strings such as section help and errors aren't capped and wrap at the full
   720 px, about 120 characters.
6. **Spacing rhythm.** The vertical gaps are 2, 4, 6 and 8 px, and the page
   code adds ad-hoc `add_space(4.0/6.0)` calls. Label to control is 2 px and
   control to next label is about 9 px, so the gap between groups (about 13 px)
   is barely bigger than the gap between fields.
7. **egui widgets are used as styling.** `Frame::group` makes the Fluids and
   Species cards, with a different border and radius from `theme::card_frame`.
   `CollapsingHeader` indents its body, which moves the label column of the
   advanced fields. The Physics closure group says the same thing twice: a
   caption ("All published values") and then a separate header ("Closure
   constants"). Every page styles its own `RichText` with sizes 10.0, 10.5 and
   `.small()`. No helper is shared beyond `section`, `labelled` and `hint`.
8. **Bugs found while reading the code.**
   - The Relaxation placeholder says "0.9 (default)", but the solver default
     is 1.0 (`step_controls`).
   - Globalization stores `None` when you pick Trust region, so a transient
     model, whose default is line search, can't select Trust region.
   - An out-of-range value for relaxation, dt or end time silently clears the
     field instead of being rejected.
   - The species editor indexes arrays from the file directly (`names[i]`,
     `rs[ri]`), so ragged input can panic.
   - `ṁ` (U+1E41) isn't in the bundled fonts and renders as a missing-glyph
     box (`result_tables` uses it).
9. **The canvas header's "More ▾" is out of scale** (`canvas/result_panels.rs`,
   `color-by-more`). It's an `egui::ComboBox` in the 32 px header row
   (`HEADER_HEIGHT`). Its label sits about 3 px below the neighbouring chips
   and clips at the bottom. Its filled triangle is about twice the size of the
   Fluid/Mode chevrons, and its square field styling clashes with the pill
   chips beside it. (Reported only: the canvas belongs to another branch.)

![Canvas header, 2×](figures/setup-forms/canvas-header-more.png)

## 0.4 page: what to keep

Keep:
- grouping by topic;
- help next to each control;
- "No effect in the current configuration" notes that depend on context;
- the formulation callout.

Don't copy:
- three equal columns, whatever each column's weight;
- help lines of 100 characters or more;
- a disabled select that still looks active.

## Components ready for the tokens

`ui/form.rs` holds structural components that no page uses yet. All their
styling comes from the `theme::form_*` and `theme::FORM_*` placeholders, which
currently point at existing values:

- `section`
- `Row` (`select`, `checkbox`, `number`, `text`, `show`)
- `Number`
- `note`, `error`, `description`, `subheading`
- `callout` and `summary`
- `advanced`

`state/setup_summary.rs` holds the logic, with no egui:
- `physics_applicability` and `solver_applicability`: the "no effect" rules
  of `PhysicsTab` and `stepControls.ts`;
- `formulation_summary` and `solver_summary`;
- `default_globalization`;
- `numerics_overrides`.

Planned layout:
- `label | control [unit]` with help under the control, when the form is at
  least `FORM_STACK_BELOW` wide; stacked below that;
- checkbox help indented to the checkbox text;
- help capped at `FORM_HELP_MAX_WIDTH`;
- groups made with space, not rules;
- advanced groups not indented, and their headers show what's been changed.
