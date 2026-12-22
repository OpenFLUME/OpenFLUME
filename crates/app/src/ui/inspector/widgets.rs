//! Field widgets of the property inspector: committed text fields, unit-aware
//! numeric inputs, formula-capable parameter fields, selects and schedule grids.
//!
//! Commit rules (all fields): Enter or leaving the field commits, Escape
//! reverts, nothing is written while typing, so one gesture is one undo step.

use egui::{Align, Color32, Id, Key, Layout, TextEdit, Ui};
use openflume_core::schema::Param;
use openflume_core::usercode::formula_tokens::{FormulaSegment, segment_formula};

use crate::state::fields::{FieldDef, FieldKind};
use crate::state::format::{DEFAULT_SIG_FIGS, format_sig};
use crate::state::formula_binding::{
    FORMULA_SCOPE_HELP, FORMULA_SEMANTICS_HELP, FormulaInputParse, FormulaPreview,
    expression_parse_error, parse_formula_input, preview_bound_field,
};
use crate::state::formula_browser_layout::{
    AnchorRect, BrowserPlacement, Viewport, accessor_label, anchored_placement,
};
use crate::state::formula_chip_edit::{DeleteKey, atomic_chip_delete, is_formula_chip_valid};
use crate::state::formula_completion::{
    CompletionKind, FormulaAccessor, SuggestionKind, apply_formula_completion, completion_context,
    reference_source,
};
use crate::state::schedule_parse::{
    first_monotonic_violation, has_duplicate_x, parse_schedule_text,
};
use crate::state::units::{QuantityKind, convert_from_si, convert_to_si, format_number};
use crate::ui::components::{self as c, ButtonKind, ControlSize};
use crate::ui::ctx::FieldCtx;
use crate::ui::icons::{Icon, icon_button_small, icon_text_button};
use crate::ui::theme;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// One property row (the inspector's grammar, `components::property_row`):
/// the label in the inspector's label column, the control beside it.
pub fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    // A narrow dock gives its editors at least half the row.
    let lw = size::INSPECTOR_LABEL_WIDTH.min(ui.available_width() * 0.5);
    c::property_row(ui, label, lw, add);
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(theme::text(&font::HELPER, text, color::TEXT_HELPER));
}

pub fn error_line(ui: &mut Ui, text: &str) {
    ui.label(theme::text(&font::HELPER, text, color::TEXT_ERROR));
}

/// A section of the inspector: `HEADING_01` in sentence case with a
/// hairline above (`components::section_header`).
pub fn section(ui: &mut Ui, title: &str) {
    c::section_header(ui, title);
}

/// The width of a field in a property row: the rest of the row after
/// `reserve` px of trailing controls, never under a usable minimum.
fn field_width(ui: &Ui, reserve: f32) -> f32 {
    (ui.available_width() - reserve).max(space::S09 + space::S05)
}

/// A text field that commits on Enter / focus loss and reverts on Escape.
/// Returns the new text only when it was committed and differs from the model.
pub fn text_commit(
    ui: &mut Ui,
    id: Id,
    model: &str,
    width: f32,
    hint_text: &str,
) -> Option<String> {
    text_commit_in(ui, id, model, width, hint_text, false)
}

/// [`text_commit`] for a number in a grid column: right-aligned.
pub fn number_commit(ui: &mut Ui, id: Id, model: &str, width: f32) -> Option<String> {
    text_commit_in(ui, id, model, width, "", true)
}

fn text_commit_in(
    ui: &mut Ui,
    id: Id,
    model: &str,
    width: f32,
    hint_text: &str,
    numeric: bool,
) -> Option<String> {
    let buf_id = id.with("buf");
    let mut buf: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| model.to_string());
    if !ui.memory(|m| m.has_focus(id)) {
        buf = model.to_string();
    }
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let mut field = c::Field::bare().id(id).width(width).placeholder(hint_text);
    if numeric {
        field = field.numeric();
    }
    let resp = field.show(ui, &mut buf);
    let mut out = None;
    if resp.has_focus() && escape {
        buf = model.to_string();
        resp.surrender_focus();
    } else if resp.lost_focus() && buf != model {
        out = Some(buf.clone());
    }
    ui.data_mut(|d| d.insert_temp(buf_id, buf));
    out
}

/// [`text_commit`] with a unit inside the field on the right.
pub fn text_commit_unit(
    ui: &mut Ui,
    id: Id,
    model: &str,
    width: f32,
    hint_text: &str,
    unit: &str,
) -> Option<String> {
    let buf_id = id.with("buf");
    let mut buf: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| model.to_string());
    if !ui.memory(|m| m.has_focus(id)) {
        buf = model.to_string();
    }
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let mut field = c::Field::bare().id(id).width(width).placeholder(hint_text);
    if !unit.is_empty() {
        field = field.unit(unit);
    }
    let resp = field.show(ui, &mut buf);
    let mut out = None;
    if resp.has_focus() && escape {
        buf = model.to_string();
        resp.surrender_focus();
    } else if resp.lost_focus() && buf != model {
        out = Some(buf.clone());
    }
    ui.data_mut(|d| d.insert_temp(buf_id, buf));
    out
}

/// Multi-line variant of [`text_commit`] (Ctrl/Cmd+Enter or focus loss commits).
pub fn multiline_commit(ui: &mut Ui, id: Id, model: &str, rows: usize) -> Option<String> {
    let buf_id = id.with("buf");
    let mut buf: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| model.to_string());
    if !ui.memory(|m| m.has_focus(id)) {
        buf = model.to_string();
    }
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let resp = crate::ui::components::text_edit(
        ui,
        TextEdit::multiline(&mut buf).id(id).desired_rows(rows),
        f32::INFINITY,
    );
    let mut out = None;
    if resp.has_focus() && escape {
        buf = model.to_string();
        resp.surrender_focus();
    } else if resp.lost_focus() && buf != model {
        out = Some(buf.clone());
    }
    ui.data_mut(|d| d.insert_temp(buf_id, buf));
    out
}

/// The display text of an SI value in `quantity`.
pub fn display_text(si: f64, quantity: QuantityKind, unit_id: &str) -> String {
    format_number(convert_from_si(quantity, si, unit_id))
}

pub(crate) fn parse_literal(text: &str, quantity: QuantityKind, unit_id: &str) -> Option<f64> {
    let v: f64 = text.trim().parse().ok()?;
    v.is_finite().then(|| convert_to_si(quantity, v, unit_id))
}

/// Unit symbol shown beside a field.
fn unit_symbol(def: &FieldDef, ctx: &FieldCtx) -> String {
    match def.unit_note {
        Some(n) => n.to_string(),
        None if def.quantity == QuantityKind::Dimensionless => String::new(),
        None => ctx.prefs.unit(def.quantity).symbol.to_string(),
    }
}

/// What a numeric field commit produced.
#[derive(Debug, Clone, PartialEq)]
pub enum NumberChange {
    /// New SI value.
    Set(f64),
    /// Field cleared (only offered for optional fields).
    Clear,
}

/// A unit-aware literal number (no formulas): typed in the display unit,
/// converted to SI on commit.
pub fn unit_number(
    ui: &mut Ui,
    id: Id,
    ctx: &FieldCtx,
    label: &str,
    quantity: QuantityKind,
    unit_note: Option<&str>,
    value_si: Option<f64>,
    optional: bool,
) -> Option<NumberChange> {
    let unit_id = ctx.prefs.get(quantity).to_string();
    let symbol = unit_note.map(str::to_string).unwrap_or_else(|| {
        if quantity == QuantityKind::Dimensionless {
            String::new()
        } else {
            ctx.prefs.unit(quantity).symbol.to_string()
        }
    });
    let model = value_si
        .map(|v| display_text(v, quantity, &unit_id))
        .unwrap_or_default();
    let mut out = None;
    labelled(ui, label, |ui| {
        let w = field_width(ui, 0.0);
        if let Some(text) = text_commit_unit(
            ui,
            id,
            &model,
            w,
            if optional { "optional" } else { "" },
            &symbol,
        ) {
            out = if text.trim().is_empty() {
                optional.then_some(NumberChange::Clear)
            } else {
                parse_literal(&text, quantity, &unit_id).map(NumberChange::Set)
            };
        }
    });
    out
}

/// A plain dimensionless number (no unit system, no formula).
pub fn plain_number(
    ui: &mut Ui,
    id: Id,
    label: &str,
    value: Option<f64>,
    hint_text: &str,
) -> Option<Option<f64>> {
    let model = value.map(format_number).unwrap_or_default();
    let mut out = None;
    labelled(ui, label, |ui| {
        let w = field_width(ui, 0.0);
        if let Some(text) = text_commit(ui, id, &model, w, hint_text) {
            out = if text.trim().is_empty() {
                Some(None)
            } else {
                text.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .map(Some)
            };
        }
    });
    out
}

/// Result of a formula-capable field edit.
#[derive(Debug, Clone, PartialEq)]
pub enum ParamChange {
    Set(Param),
    Clear,
}

/// Per-field transient state of the formula editor.
#[derive(Clone, Default)]
struct FormulaState {
    selected: usize,
}

/// Temp-data key of the parameter path [`param_field`] focuses and scrolls
/// to once (from [`Store::request_field_focus`](crate::state::store::Store)).
pub const FOCUS_FIELD_KEY: &str = "inspector-focus-field";

/// A numeric parameter that may be bound to a formula.
///
/// * literal text → converted from the display unit to SI;
/// * non-numeric text (with or without a leading `=`) → stored as `{ expr }`;
/// * a bound field shows a resolved preview in the display unit, a "Use
///   resolved value" action, parse errors inline (the stored formula is only
///   replaced by an explicit commit), a `f(x)` model browser and autocomplete.
///
/// `path` is the readable parameter path used for the preview
/// (`branch 'seg1'.length`).  Formula chips render as a read-only strip (the web
/// build's chip editor edited them in place; here the source text is edited and
/// completion inserts complete references: see the crate README).
pub fn param_field(
    ui: &mut Ui,
    id: Id,
    ctx: &FieldCtx,
    def: &FieldDef,
    path: &str,
    value: Option<&Param>,
) -> Option<ParamChange> {
    let (quantity, unit_id) = (def.quantity, ctx.prefs.get(def.quantity).to_string());
    let degrees = def.kind == FieldKind::AngleDegrees;
    let mut change = None;
    let model = match value {
        Some(Param::Value(v)) => {
            if degrees {
                display_text(
                    convert_to_si(QuantityKind::Angle, *v, "deg"),
                    QuantityKind::Angle,
                    &unit_id,
                )
            } else {
                display_text(*v, quantity, &unit_id)
            }
        }
        Some(Param::Expr { expr }) => expr.clone(),
        None => String::new(),
    };
    let symbol = unit_symbol(def, ctx);

    labelled(ui, def.label, |ui| {
        ui.horizontal(|ui| {
            // Completion popup keys must be consumed BEFORE the TextEdit sees them.
            let focused = ui.memory(|m| m.has_focus(id));
            let mut state: FormulaState = ui
                .data_mut(|d| d.get_temp(id.with("fs")))
                .unwrap_or_default();
            let buf_id = id.with("buf");
            let mut buf: String = ui
                .data_mut(|d| d.get_temp(buf_id))
                .unwrap_or_else(|| model.clone());
            if !focused {
                buf = model.clone();
            }
            let completion = focused.then(|| {
                let caret = caret_byte(ui.ctx(), id, &buf);
                (caret, completion_context(&buf, caret, ctx.catalog))
            });
            let popup_open = completion.as_ref().is_some_and(|(_, c)| {
                !c.suggestions.is_empty() && is_formula_context(&buf, c.kind)
            });
            let mut accepted = None;
            if let Some((_, c)) = completion.as_ref().filter(|_| popup_open) {
                let n = c.suggestions.len();
                state.selected = state.selected.min(n - 1);
                ui.input_mut(|i| {
                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowDown) {
                        state.selected = (state.selected + 1) % n;
                    }
                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowUp) {
                        state.selected = (state.selected + n - 1) % n;
                    }
                    if i.consume_key(egui::Modifiers::NONE, Key::Tab)
                        || i.consume_key(egui::Modifiers::NONE, Key::Enter)
                    {
                        accepted = Some(state.selected);
                    }
                });
            }
            // A completion chosen in the model browser last frame.
            let inserted: Option<(Id, String)> =
                ui.data_mut(|d| d.get_temp(Id::unique("formula-insert")));
            if let Some((target, text)) = inserted
                && target == id
            {
                ui.data_mut(|d| d.remove::<(Id, String)>(Id::unique("formula-insert")));
                let caret = caret_byte(ui.ctx(), id, &buf).min(buf.len());
                buf.insert_str(caret, &text);
                set_caret(ui.ctx(), id, &buf, caret + text.len());
                ui.memory_mut(|m| m.request_focus(id));
            }
            if let (Some(i), Some((_, c))) = (accepted, completion.as_ref()) {
                let (text, caret) = apply_formula_completion(&buf, c, &c.suggestions[i]);
                buf = text;
                set_caret(ui.ctx(), id, &buf, caret);
            }

            // Atomic chip removal: Backspace / Delete next to a model reference
            // removes the whole reference (consumed before the TextEdit sees the
            // key, and only with an empty selection so range deletes stay normal).
            if focused && selection_is_empty(ui.ctx(), id) {
                let caret = caret_byte(ui.ctx(), id, &buf);
                let key = ui.input_mut(|i| {
                    if i.key_pressed(Key::Backspace)
                        && atomic_chip_delete(&buf, caret, DeleteKey::Backspace).is_some()
                    {
                        i.consume_key(egui::Modifiers::NONE, Key::Backspace);
                        Some(DeleteKey::Backspace)
                    } else if i.key_pressed(Key::Delete)
                        && atomic_chip_delete(&buf, caret, DeleteKey::Delete).is_some()
                    {
                        i.consume_key(egui::Modifiers::NONE, Key::Delete);
                        Some(DeleteKey::Delete)
                    } else {
                        None
                    }
                });
                if let Some(removal) = key.and_then(|k| atomic_chip_delete(&buf, caret, k)) {
                    buf = removal.removed.source;
                    set_caret(ui.ctx(), id, &buf, removal.removed.caret);
                    ui.data_mut(|d| {
                        d.insert_temp(
                            id.with("announce"),
                            format!("Removed reference {}", removal.label),
                        )
                    });
                }
            }
            let escape = ui.input(|i| i.key_pressed(Key::Escape));
            // A click on the suggestion list takes focus from the field (egui
            // surrenders it on a click elsewhere) before the list is drawn;
            // the list's rect from the last frame tells that click apart from
            // a click away, so the field neither commits the half-typed text
            // nor drops the list under the pointer.
            let rect_id = id.with("suggest-rect");
            let pointer_on_popup = popup_open
                && ui
                    .data(|d| d.get_temp::<egui::Rect>(rect_id))
                    .zip(ui.input(|i| i.pointer.interact_pos()))
                    .is_some_and(|(r, p)| r.contains(p));
            // The field takes the row up to the f(x) button; the unit sits
            // inside it (a formula has no display unit).
            let width = field_width(ui, FX_BUTTON_WIDTH + ui.spacing().item_spacing.x);
            let mut field = c::Field::bare()
                .id(id)
                .width(width)
                .placeholder(if def.optional { "optional" } else { "" });
            if !symbol.is_empty() && !matches!(value, Some(Param::Expr { .. })) {
                field = field.unit(&symbol);
            }
            let resp = field.show(ui, &mut buf);
            let wanted: Option<String> = ui.data(|d| d.get_temp(Id::unique(FOCUS_FIELD_KEY)));
            if wanted.as_deref() == Some(path) {
                ui.data_mut(|d| d.remove::<String>(Id::unique(FOCUS_FIELD_KEY)));
                resp.request_focus();
                resp.scroll_to_me(Some(egui::Align::Center));
            }
            if resp.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Space)) {
                state.selected = 0;
            }
            if resp.has_focus() && escape {
                buf = model.clone();
                resp.surrender_focus();
            } else if resp.lost_focus() && pointer_on_popup {
                ui.memory_mut(|m| m.request_focus(id));
            } else if resp.lost_focus() && buf != model {
                change = commit_param_text(&buf, def, &unit_id, degrees);
            }
            let fx = c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, "f(x)").on_hover_text(
                "Browse model values and functions; formula syntax is inserted automatically",
            );
            if fx.clicked() {
                ui.data_mut(|d| {
                    let nonce = d
                        .get_temp::<u64>(Id::unique("formula-browser-nonce"))
                        .unwrap_or(0)
                        + 1;
                    d.insert_temp(Id::unique("formula-browser-nonce"), nonce);
                    d.insert_temp(
                        Id::unique("formula-browser"),
                        BrowserOpen {
                            field: id,
                            label: def.label.to_string(),
                            anchor: fx.rect,
                            nonce,
                        },
                    )
                });
            }
            if let Some((_, c)) = completion
                .as_ref()
                .filter(|_| popup_open && (resp.has_focus() || pointer_on_popup))
            {
                let mut clicked = None;
                let rect =
                    suggestion_popup(ui.ctx(), id, resp.rect, c, state.selected, &mut clicked);
                ui.data_mut(|d| d.insert_temp(rect_id, rect));
                if let Some(i) = clicked {
                    let (text, caret) = apply_formula_completion(&buf, c, &c.suggestions[i]);
                    buf = text;
                    set_caret(ui.ctx(), id, &buf, caret);
                    ui.memory_mut(|m| m.request_focus(id));
                }
            } else {
                ui.data_mut(|d| d.remove::<egui::Rect>(rect_id));
            }
            ui.data_mut(|d| {
                d.insert_temp(buf_id, buf.clone());
                d.insert_temp(id.with("fs"), state.clone());
            });
        });
    });

    // Formula feedback lines.
    let live_text: String = ui
        .data_mut(|d| d.get_temp(id.with("buf")))
        .unwrap_or_default();
    let editing_formula = ui.memory(|m| m.has_focus(id))
        && matches!(
            parse_formula_input(&live_text),
            FormulaInputParse::Formula(_)
        );
    if ui.memory(|m| m.has_focus(id))
        && let Some(msg) = ui.data_mut(|d| d.get_temp::<String>(id.with("announce")))
    {
        hint(ui, &msg);
    }
    if let Some(Param::Expr { expr }) = value {
        chips_strip(ui, expr, ctx);
        match preview_bound_field(ctx.config, path, Some(expr)) {
            FormulaPreview::Ok(v) => {
                let (shown, shown_si) = if degrees {
                    (
                        display_text(
                            convert_to_si(QuantityKind::Angle, v, "deg"),
                            QuantityKind::Angle,
                            &unit_id,
                        ),
                        v,
                    )
                } else {
                    (display_text(v, quantity, &unit_id), v)
                };
                ui.horizontal(|ui| {
                    ui.label(theme::text(
                        &font::HELPER,
                        format!("→ {shown} {symbol}"),
                        color::SUPPORT_SUCCESS,
                    ));
                    if c::button(
                        ui,
                        ButtonKind::Ghost,
                        ControlSize::Xs,
                        None,
                        "Use resolved value",
                    )
                    .clicked()
                    {
                        change = Some(ParamChange::Set(Param::Value(shown_si)));
                    }
                });
            }
            FormulaPreview::Error(errors) => {
                for e in errors {
                    error_line(ui, &e);
                }
            }
        }
    }
    if editing_formula
        && let FormulaInputParse::Formula(expr) = parse_formula_input(&live_text)
        && let Some(err) = expression_parse_error(&expr)
    {
        error_line(ui, &err);
    }
    change
}

fn is_formula_context(buf: &str, kind: CompletionKind) -> bool {
    // Completion only makes sense once the user is writing a formula, or asked
    // for it with Ctrl+Space (a bare number never opens the popup).
    kind != CompletionKind::Toplevel
        || matches!(parse_formula_input(buf), FormulaInputParse::Formula(_))
}

fn commit_param_text(
    text: &str,
    def: &FieldDef,
    unit_id: &str,
    degrees: bool,
) -> Option<ParamChange> {
    match parse_formula_input(text) {
        FormulaInputParse::Empty => def.optional.then_some(ParamChange::Clear),
        FormulaInputParse::Literal(t) => {
            let v: f64 = t.parse().ok().filter(|v: &f64| v.is_finite())?;
            let si = if degrees {
                // Stored in degrees: unit-convert through radians exactly once.
                let rad = convert_to_si(QuantityKind::Angle, v, unit_id);
                convert_from_si(QuantityKind::Angle, rad, "deg")
            } else {
                convert_to_si(def.quantity, v, unit_id)
            };
            Some(ParamChange::Set(Param::Value(si)))
        }
        FormulaInputParse::Formula(expr) if expr.is_empty() => None,
        FormulaInputParse::Formula(expr) => Some(ParamChange::Set(Param::expr(expr))),
    }
}

/// Read-only chip strip: references of a formula rendered as pills.
fn chips_strip(ui: &mut Ui, source: &str, ctx: &FieldCtx) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S01;
        for seg in segment_formula(source) {
            match seg {
                FormulaSegment::Text { start, end } => {
                    let t = source[start..end].trim();
                    if !t.is_empty() {
                        ui.label(theme::text(&font::MONO_SMALL, t, color::TEXT_SECONDARY));
                    }
                }
                FormulaSegment::Chip { chip, .. } => {
                    // A broken reference warns but keeps its source.
                    let valid = is_formula_chip_valid(ctx.catalog, &chip);
                    let kind = if valid {
                        c::TagKind::Accent
                    } else {
                        c::TagKind::Red
                    };
                    c::tag(ui, kind, &chip.label).on_hover_text(if valid {
                        source.to_string()
                    } else {
                        format!("{source}\nThis reference does not match the model.")
                    });
                }
            }
        }
    });
}

fn caret_byte(ctx: &egui::Context, id: Id, buf: &str) -> usize {
    let char_idx = TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0)
        .unwrap_or_else(|| buf.chars().count());
    buf.char_indices()
        .nth(char_idx)
        .map_or(buf.len(), |(b, _)| b)
}

/// True when the field's text selection is just a caret.
fn selection_is_empty(ctx: &egui::Context, id: Id) -> bool {
    TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .is_none_or(|r| r.primary == r.secondary)
}

fn set_caret(ctx: &egui::Context, id: Id, buf: &str, byte: usize) {
    let char_idx = buf[..byte.min(buf.len())].chars().count();
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(char_idx),
        )));
    state.store(ctx, id);
}

fn suggestion_popup(
    ctx: &egui::Context,
    id: Id,
    field: egui::Rect,
    completion: &crate::state::formula_completion::FormulaCompletion,
    selected: usize,
    clicked: &mut Option<usize>,
) -> egui::Rect {
    egui::Area::new(id.with("suggest"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom() + egui::vec2(0.0, space::S01))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(SUGGESTION_WIDTH);
                egui::ScrollArea::vertical()
                    .max_height(size::MENU_MAX_HEIGHT)
                    .show(ui, |ui| {
                        for (i, s) in completion.suggestions.iter().enumerate() {
                            let kind = match s.kind {
                                SuggestionKind::Accessor => "ref",
                                SuggestionKind::Helper => "fn",
                                SuggestionKind::Builtin => "fn",
                                SuggestionKind::Id => "id",
                                SuggestionKind::Property => "prop",
                            };
                            let text = font::MONO.rich(format!("{}  ", s.label));
                            let r = ui
                                .selectable_label(i == selected, text)
                                .on_hover_text(&s.detail);
                            r.clone().on_hover_text(kind);
                            if r.clicked() {
                                *clicked = Some(i);
                            }
                        }
                    });
                ui.label(theme::text(
                    &font::LABEL,
                    "Tab / Enter accepts · Esc closes",
                    color::TEXT_HELPER,
                ));
            });
        })
        .response
        .rect
}

/// The open `f(x)` browser: which field it inserts into and where it anchors.
#[derive(Debug, Clone)]
struct BrowserOpen {
    field: Id,
    label: String,
    anchor: egui::Rect,
    /// A fresh window id per opening, so each opening is anchored again.
    nonce: u64,
}

/// The `f(x)` model browser ("Build a formula").  Opened by [`param_field`]'s
/// button through a context slot; clicking a value inserts a complete reference
/// into that field and closes the browser.  Placed under its field (flipping
/// above it when there is no room, see `formula_browser_layout`) and draggable;
/// the "Model values" tab lists entities per accessor with their properties,
/// the "Functions" tab the geometry helpers and math.
pub fn formula_browser(ctx: &egui::Context, fc: &FieldCtx) {
    let slot = Id::unique("formula-browser");
    let Some(open_state): Option<BrowserOpen> = ctx.data_mut(|d| d.get_temp(slot)) else {
        return;
    };
    let screen = ctx.content_rect();
    let placement: BrowserPlacement = anchored_placement(
        AnchorRect {
            top: open_state.anchor.top() as f64,
            bottom: open_state.anchor.bottom() as f64,
            right: open_state.anchor.right() as f64,
        },
        Viewport {
            width: screen.width() as f64,
            height: screen.height() as f64,
        },
    );
    let mut open = true;
    let mut picked: Option<String> = None;
    let mut window = egui::Window::new("Build a formula")
        .frame(crate::ui::theme::window_frame(ctx))
        .id(Id::unique(("formula-browser-window", open_state.nonce)))
        .open(&mut open)
        .default_width(placement.width as f32)
        .max_height(placement.max_height as f32)
        .constrain(true);
    window = match (placement.top, placement.bottom) {
        (Some(top), _) => window.default_pos(egui::pos2(placement.left as f32, top as f32)),
        (None, Some(bottom)) => window
            .pivot(egui::Align2::LEFT_BOTTOM)
            .default_pos(egui::pos2(
                placement.left as f32,
                screen.height() - bottom as f32,
            )),
        _ => window,
    };
    window.show(ctx, |ui| {
        ui.label(theme::text(
            &font::HELPER,
            format!(
                "Inserting into: {}. Choose an option; the syntax is added for you.",
                open_state.label
            ),
            color::TEXT_HELPER,
        ));
        let tab_id = Id::unique("formula-browser-tab");
        let mut functions: bool = ui.data_mut(|d| d.get_temp(tab_id)).unwrap_or(false);
        c::segmented(
            ui,
            &mut functions,
            &[(false, "Model values"), (true, "Functions")],
        );
        ui.data_mut(|d| d.insert_temp(tab_id, functions));
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            if !functions {
                for info in &fc.catalog.accessors {
                    let Some(accessor) = ACCESSORS_BY_NAME.iter().find(|a| a.as_str() == info.name)
                    else {
                        continue;
                    };
                    let entities = fc.catalog.entities_of(*accessor);
                    if entities.is_empty() {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(theme::text(
                            &font::HEADING_01,
                            accessor_label(*accessor),
                            color::TEXT_PRIMARY,
                        ));
                        ui.label(theme::text(
                            &font::MONO_SMALL,
                            &info.signature,
                            color::TEXT_HELPER,
                        ));
                    });
                    for e in entities {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(theme::text(&font::MONO, &e.id, color::TEXT_PRIMARY));
                            ui.label(theme::text(&font::LABEL, &e.detail, color::TEXT_HELPER));
                        });
                        ui.horizontal_wrapped(|ui| {
                            if e.properties.is_empty()
                                && ui
                                    .small_button("value")
                                    .on_hover_text(reference_source(*accessor, &e.id, &[], '\''))
                                    .clicked()
                            {
                                picked = Some(reference_source(*accessor, &e.id, &[], '\''));
                            }
                            for p in &e.properties {
                                let path: Vec<&str> = p.path.iter().map(String::as_str).collect();
                                let source = reference_source(*accessor, &e.id, &path, '\'');
                                let shown = match p.value {
                                    Some(v) => format!(
                                        "{}  {}",
                                        p.path.join("."),
                                        format_sig(v, DEFAULT_SIG_FIGS)
                                    ),
                                    None => p.path.join("."),
                                };
                                if ui
                                    .small_button(shown)
                                    .on_hover_text(format!("{}\n{source}", p.detail))
                                    .clicked()
                                {
                                    picked = Some(source);
                                }
                            }
                        });
                        ui.add_space(space::S01);
                    }
                    ui.separator();
                }
            } else {
                ui.label(theme::text(
                    &font::HEADING_01,
                    "Geometry helpers",
                    color::TEXT_PRIMARY,
                ));
                for h in &fc.catalog.helpers {
                    if ui.button(&h.signature).on_hover_text(&h.detail).clicked() {
                        picked = Some(format!("{}()", h.name));
                    }
                }
                ui.add_space(space::S02);
                ui.label(theme::text(&font::HEADING_01, "Math", color::TEXT_PRIMARY));
                for b in &fc.catalog.builtins {
                    if ui.button(&b.signature).on_hover_text(&b.detail).clicked() {
                        picked = Some(if b.signature == b.name {
                            b.name.clone()
                        } else {
                            format!("{}()", b.name)
                        });
                    }
                }
            }
        });
        ui.separator();
        hint(ui, FORMULA_SEMANTICS_HELP);
        egui::CollapsingHeader::new("Scope")
            .icon(c::disclosure_icon)
            .show(ui, |ui| hint(ui, FORMULA_SCOPE_HELP));
    });
    if let Some(text) = picked {
        ctx.data_mut(|d| d.insert_temp(Id::unique("formula-insert"), (open_state.field, text)));
        ctx.memory_mut(|m| m.request_focus(open_state.field));
        open = false;
    }
    if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
        ctx.data_mut(|d| d.remove::<BrowserOpen>(slot));
    }
}

/// Width of the `f(x)` button beside a formula-capable field (an XS ghost
/// button around its text).
const FX_BUTTON_WIDTH: f32 = 2.0 * space::S03 + space::S06;
/// Width of the formula suggestion list.
const SUGGESTION_WIDTH: f32 = 300.0;
/// Width of a schedule grid cell.
pub(crate) const GRID_CELL_WIDTH: f32 = 84.0;

const ACCESSORS_BY_NAME: [FormulaAccessor; 8] = crate::state::formula_completion::ACCESSOR_ORDER;

/// A select over `options` (value, label); returns the picked value.
pub fn select<T: Clone + PartialEq>(
    ui: &mut Ui,
    id: Id,
    label: &str,
    current: &T,
    options: &[(T, &str)],
) -> Option<T> {
    let mut out = None;
    labelled(ui, label, |ui| {
        let shown = options
            .iter()
            .find(|(v, _)| v == current)
            .map_or("—", |(_, l)| *l);
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt(id)
                .selected_text(font::BODY.rich(shown))
                .width(ui.available_width().min(size::FORM_CONTROL_WIDTH))
                .truncate()
                .icon(c::caret_icon),
            |ui| {
                for (value, text) in options {
                    if ui.selectable_label(value == current, *text).clicked() && value != current {
                        out = Some(value.clone());
                    }
                }
            },
        );
    });
    out
}

pub fn checkbox(ui: &mut Ui, label: &str, checked: bool) -> Option<bool> {
    let mut v = checked;
    c::checkbox(ui, &mut v, label).changed().then_some(v)
}

/// Result of a schedule-grid edit.
pub type Rows = Vec<[f64; 2]>;

/// Two-column grid for schedules and curves (pump curve, tables, boundary
/// schedules).  Cells are typed in display units and stored in SI.  Offers
/// add / remove row, sort by x, a paste box (TSV / CSV from a spreadsheet), the
/// monotonic / duplicate-x warnings and a sparkline.
pub fn schedule_editor(
    ui: &mut Ui,
    id: Id,
    ctx: &FieldCtx,
    rows: &[[f64; 2]],
    left: (&str, QuantityKind),
    right: (&str, QuantityKind),
) -> Option<Rows> {
    let (lu, ru) = (
        ctx.prefs.get(left.1).to_string(),
        ctx.prefs.get(right.1).to_string(),
    );
    let (lsym, rsym) = (
        ctx.prefs.unit(left.1).symbol,
        ctx.prefs.unit(right.1).symbol,
    );
    let mut next: Option<Rows> = None;
    let mut working: Rows = rows.to_vec();
    egui::Grid::new(id.with("grid"))
        .num_columns(3)
        .spacing([space::S02, space::S02])
        .show(ui, |ui| {
            ui.label(theme::text(
                &font::LABEL,
                format!("{} ({})", left.0, lsym),
                color::TEXT_SECONDARY,
            ));
            ui.label(theme::text(
                &font::LABEL,
                format!("{} ({})", right.0, rsym),
                color::TEXT_SECONDARY,
            ));
            ui.end_row();
            let mut remove = None;
            for (i, row) in rows.iter().enumerate() {
                for (col, (kind, unit)) in [(left.1, &lu), (right.1, &ru)].into_iter().enumerate() {
                    let model = display_text(row[col], kind, unit);
                    if let Some(text) =
                        number_commit(ui, id.with(("cell", i, col)), &model, GRID_CELL_WIDTH)
                        && let Some(si) = parse_literal(&text, kind, unit)
                    {
                        working[i][col] = si;
                        next = Some(working.clone());
                    }
                }
                if icon_button_small(ui, Icon::Delete, &format!("Remove row {}", i + 1)).clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
            if let Some(i) = remove {
                working.remove(i);
                next = Some(working.clone());
            }
        });
    ui.horizontal(|ui| {
        if icon_text_button(ui, Icon::Add, "Add row").clicked() {
            let last = working.last().copied().unwrap_or([0.0, 0.0]);
            let step = if working.len() >= 2 {
                last[0] - working[working.len() - 2][0]
            } else {
                1.0
            };
            working.push([
                last[0]
                    + if step.is_finite() && step > 0.0 {
                        step
                    } else {
                        1.0
                    },
                last[1],
            ]);
            next = Some(working.clone());
        }
        if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, "Sort by x").clicked() {
            working.sort_by(|a, b| a[0].total_cmp(&b[0]));
            next = Some(working.clone());
        }
        let paste_id = id.with("paste-open");
        let open: bool = ui.data_mut(|d| d.get_temp(paste_id)).unwrap_or(false);
        if icon_text_button(ui, Icon::Paste, "Paste…")
            .on_hover_text("Paste two-column TSV / CSV in the display units")
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(paste_id, !open));
        }
    });
    let paste_id = id.with("paste-open");
    if ui
        .data_mut(|d| d.get_temp::<bool>(paste_id))
        .unwrap_or(false)
    {
        let text_id = id.with("paste-text");
        let mut text: String = ui.data_mut(|d| d.get_temp(text_id)).unwrap_or_default();
        crate::ui::components::text_edit(
            ui,
            TextEdit::multiline(&mut text)
                .desired_rows(4)
                .hint_text("Paste schedule data (Ctrl/Cmd+V)"),
            f32::INFINITY,
        );
        ui.horizontal(|ui| {
            if c::button(ui, ButtonKind::Ghost, ControlSize::Xs, None, "Replace rows").clicked() {
                let parsed = parse_schedule_text(&text, left.1, right.1, &lu, &ru);
                if !parsed.rows.is_empty() {
                    next = Some(parsed.rows);
                }
                if parsed.skipped > 0 {
                    ui.label(theme::text(
                        &font::HELPER,
                        format!("{} line(s) skipped", parsed.skipped),
                        color::SUPPORT_WARNING,
                    ));
                }
                text.clear();
                ui.data_mut(|d| d.insert_temp(paste_id, false));
            }
        });
        ui.data_mut(|d| d.insert_temp(text_id, text));
    }
    if first_monotonic_violation(rows).is_some() {
        ui.label(theme::text(
            &font::HELPER,
            format!("{}  x is not monotonic", Icon::Warning.glyph()),
            color::SUPPORT_WARNING,
        ));
    }
    if has_duplicate_x(rows) {
        ui.label(theme::text(
            &font::HELPER,
            format!("{}  duplicate x values", Icon::Warning.glyph()),
            color::SUPPORT_WARNING,
        ));
    }
    sparkline(ui, rows);
    next
}

fn sparkline(ui: &mut Ui, rows: &[[f64; 2]]) {
    if rows.len() < 2 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(
            ui.available_width().min(size::FORM_HELP_MAX_WIDTH),
            space::S08,
        ),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, radius::CONTROL, color::FIELD);
    let pad = space::S02;
    let (xmin, xmax) = rows
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[0]), b.max(r[0])));
    let (ymin, ymax) = rows
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[1]), b.max(r[1])));
    let sx = |x: f64| {
        rect.left()
            + pad
            + ((x - xmin) / (xmax - xmin).max(f64::MIN_POSITIVE)) as f32
                * (rect.width() - 2.0 * pad)
    };
    let sy = |y: f64| {
        rect.bottom()
            - pad
            - ((y - ymin) / (ymax - ymin).max(f64::MIN_POSITIVE)) as f32
                * (rect.height() - 2.0 * pad)
    };
    let pts: Vec<egui::Pos2> = rows
        .iter()
        .filter(|r| r[0].is_finite() && r[1].is_finite())
        .map(|r| egui::pos2(sx(r[0]), sy(r[1])))
        .collect();
    painter.add(egui::Shape::line(
        pts,
        stroke::focus(crate::ui::tokens::colormap::series(0)),
    ));
}

/// A status word as a tag: the support role picks the tag's colour
/// family (success green, error red, info accent, anything else gray).
pub fn pill(ui: &mut Ui, text: &str, tone: Color32) -> egui::Response {
    let kind = if tone == color::SUPPORT_SUCCESS {
        c::TagKind::Green
    } else if tone == color::SUPPORT_ERROR || tone == color::TEXT_ERROR {
        c::TagKind::Red
    } else if tone == color::SUPPORT_INFO || tone == color::LINK_PRIMARY {
        c::TagKind::Accent
    } else {
        c::TagKind::Gray
    };
    c::tag(ui, kind, text)
}

pub fn right_aligned(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}
