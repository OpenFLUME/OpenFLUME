//! Field widgets of the property inspector: committed text fields, unit-aware
//! numeric inputs, formula-capable parameter fields, selects and schedule grids.
//!
//! Commit rules (all fields): Enter or leaving the field commits, Escape
//! reverts, nothing is written while typing, so one gesture is one undo step.

use egui::{Align, Color32, Id, Key, Layout, RichText, TextEdit, Ui};
use openflume_core::schema::Param;
use openflume_core::usercode::formula_tokens::{FormulaSegment, segment_formula};

use crate::state::fields::{FieldDef, FieldKind};
use crate::state::format::{DEFAULT_SIG_FIGS, format_sig};
use crate::state::formula_binding::{
    FORMULA_SCOPE_HELP, FORMULA_SEMANTICS_HELP, FormulaInputParse, FormulaPreview,
    expression_parse_error, parse_formula_input, preview_bound_field,
};
use crate::state::formula_completion::{
    CompletionKind, FormulaAccessor, SuggestionKind, apply_formula_completion, completion_context,
    reference_source,
};
use crate::state::schedule_parse::{
    first_monotonic_violation, has_duplicate_x, parse_schedule_text,
};
use crate::state::units::{QuantityKind, convert_from_si, convert_to_si, format_number};
use crate::ui::ctx::FieldCtx;
use crate::ui::theme;

/// A labelled row: a small caption above the control (the inspector's grammar).
pub fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).small().color(theme::TEXT_2));
        add(ui);
    });
    ui.add_space(2.0);
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::TEXT_3));
}

pub fn error_line(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(theme::DANGER));
}

pub fn section(ui: &mut Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(10.0)
            .color(theme::TEXT_3),
    );
    ui.separator();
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
    let buf_id = id.with("buf");
    let mut buf: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| model.to_string());
    if !ui.memory(|m| m.has_focus(id)) {
        buf = model.to_string();
    }
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    let resp = ui.add(
        TextEdit::singleline(&mut buf)
            .id(id)
            .desired_width(width)
            .hint_text(hint_text),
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
    let resp = ui.add(
        TextEdit::multiline(&mut buf)
            .id(id)
            .desired_rows(rows)
            .desired_width(f32::INFINITY),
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

fn parse_literal(text: &str, quantity: QuantityKind, unit_id: &str) -> Option<f64> {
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
        ui.horizontal(|ui| {
            if let Some(text) = text_commit(
                ui,
                id,
                &model,
                120.0,
                if optional { "optional" } else { "" },
            ) {
                out = if text.trim().is_empty() {
                    optional.then_some(NumberChange::Clear)
                } else {
                    parse_literal(&text, quantity, &unit_id).map(NumberChange::Set)
                };
            }
            if !symbol.is_empty() {
                ui.label(RichText::new(symbol).small().color(theme::TEXT_3));
            }
        });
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
        if let Some(text) = text_commit(ui, id, &model, 120.0, hint_text) {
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
                ui.data_mut(|d| d.get_temp(Id::new("formula-insert")));
            if let Some((target, text)) = inserted
                && target == id
            {
                ui.data_mut(|d| d.remove::<(Id, String)>(Id::new("formula-insert")));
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

            let escape = ui.input(|i| i.key_pressed(Key::Escape));
            let width = if matches!(value, Some(Param::Expr { .. })) || focused {
                200.0
            } else {
                120.0
            };
            let resp = ui.add(
                TextEdit::singleline(&mut buf)
                    .id(id)
                    .desired_width(width)
                    .hint_text(if def.optional { "optional" } else { "" }),
            );
            if resp.has_focus() && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Space)) {
                state.selected = 0;
            }
            if resp.has_focus() && escape {
                buf = model.clone();
                resp.surrender_focus();
            } else if resp.lost_focus() && buf != model {
                change = commit_param_text(&buf, def, &unit_id, degrees);
            }
            if !symbol.is_empty() && !matches!(value, Some(Param::Expr { .. })) {
                ui.label(RichText::new(&symbol).small().color(theme::TEXT_3));
            }
            if ui
                .small_button("f(x)")
                .on_hover_text(
                    "Browse model values and functions; formula syntax is inserted automatically",
                )
                .clicked()
            {
                ui.data_mut(|d| {
                    d.insert_temp(Id::new("formula-browser"), (id, def.label.to_string()))
                });
            }
            if let Some((_, c)) = completion
                .as_ref()
                .filter(|_| popup_open && resp.has_focus())
            {
                let mut clicked = None;
                suggestion_popup(ui.ctx(), id, resp.rect, c, state.selected, &mut clicked);
                if let Some(i) = clicked {
                    let (text, caret) = apply_formula_completion(&buf, c, &c.suggestions[i]);
                    buf = text;
                    set_caret(ui.ctx(), id, &buf, caret);
                    ui.memory_mut(|m| m.request_focus(id));
                }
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
    if let Some(Param::Expr { expr }) = value {
        chips_strip(ui, expr);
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
                    ui.label(
                        RichText::new(format!("→ {shown} {symbol}"))
                            .small()
                            .color(theme::OK),
                    );
                    if ui.small_button("Use resolved value").clicked() {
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
fn chips_strip(ui: &mut Ui, source: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        for seg in segment_formula(source) {
            match seg {
                FormulaSegment::Text { start, end } => {
                    let t = source[start..end].trim();
                    if !t.is_empty() {
                        ui.label(RichText::new(t).small().monospace().color(theme::TEXT_2));
                    }
                }
                FormulaSegment::Chip { chip, .. } => {
                    ui.label(
                        RichText::new(chip.label.clone())
                            .small()
                            .color(theme::TEXT_1)
                            .background_color(theme::with_alpha(theme::ACCENT, 70)),
                    )
                    .on_hover_text(source);
                }
            }
        }
    });
}

fn caret_byte(ctx: &egui::Context, id: Id, buf: &str) -> usize {
    let char_idx = TextEdit::load_state(ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index)
        .unwrap_or_else(|| buf.chars().count());
    buf.char_indices()
        .nth(char_idx)
        .map_or(buf.len(), |(b, _)| b)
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
) {
    egui::Area::new(id.with("suggest"))
        .order(egui::Order::Foreground)
        .fixed_pos(field.left_bottom() + egui::vec2(0.0, 2.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(300.0);
                egui::ScrollArea::vertical()
                    .max_height(264.0)
                    .show(ui, |ui| {
                        for (i, s) in completion.suggestions.iter().enumerate() {
                            let kind = match s.kind {
                                SuggestionKind::Accessor => "ref",
                                SuggestionKind::Helper => "fn",
                                SuggestionKind::Builtin => "fn",
                                SuggestionKind::Id => "id",
                                SuggestionKind::Property => "prop",
                            };
                            let text = RichText::new(format!("{}  ", s.label)).monospace();
                            let r = ui
                                .selectable_label(i == selected, text)
                                .on_hover_text(&s.detail);
                            r.clone().on_hover_text(kind);
                            if r.clicked() {
                                *clicked = Some(i);
                            }
                        }
                    });
                ui.label(
                    RichText::new("Tab / Enter accepts · Esc closes")
                        .small()
                        .color(theme::TEXT_3),
                );
            });
        });
}

/// The `f(x)` model browser.  Opened by [`param_field`]'s button through a
/// context slot; clicking a row inserts a complete reference into that field.
pub fn formula_browser(ctx: &egui::Context, fc: &FieldCtx) {
    let slot = Id::new("formula-browser");
    let Some((field_id, label)): Option<(Id, String)> = ctx.data_mut(|d| d.get_temp(slot)) else {
        return;
    };
    let mut open = true;
    let mut picked: Option<String> = None;
    egui::Window::new("Build a formula")
        .id(Id::new("formula-browser-window"))
        .open(&mut open)
        .default_width(320.0)
        .default_height(420.0)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!("Inserting into: {label}"))
                    .small()
                    .color(theme::TEXT_3),
            );
            ui.label(
                RichText::new("Click a value to insert its complete reference.")
                    .small()
                    .color(theme::TEXT_3),
            );
            let search_id = Id::new("formula-browser-search");
            let mut search: String = ui.data_mut(|d| d.get_temp(search_id)).unwrap_or_default();
            ui.add(
                TextEdit::singleline(&mut search)
                    .hint_text("Filter…")
                    .desired_width(f32::INFINITY),
            );
            ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
            let q = search.to_lowercase();
            egui::ScrollArea::vertical().show(ui, |ui| {
                let groups = [
                    ("Nodes", FormulaAccessor::Node),
                    ("Branches", FormulaAccessor::Branch),
                    ("Pipes", FormulaAccessor::Pipe),
                    ("Heated pipes", FormulaAccessor::HeatedPipe),
                    ("Bends", FormulaAccessor::Bend),
                    ("Conductors", FormulaAccessor::Conductor),
                    ("Solid nodes", FormulaAccessor::Solid),
                    ("Registers", FormulaAccessor::Reg),
                ];
                for (title, accessor) in groups {
                    let entities = fc.catalog.entities_of(accessor);
                    if entities.is_empty() {
                        continue;
                    }
                    egui::CollapsingHeader::new(format!("{title} ({})", entities.len()))
                        .id_salt(("fb", title))
                        .default_open(!q.is_empty())
                        .show(ui, |ui| {
                            for e in entities {
                                if !q.is_empty()
                                    && !e.id.to_lowercase().contains(&q)
                                    && !title.to_lowercase().contains(&q)
                                {
                                    continue;
                                }
                                if accessor == FormulaAccessor::Reg {
                                    if ui
                                        .button(format!("reg('{}')  {}", e.id, e.detail))
                                        .clicked()
                                    {
                                        picked = Some(reference_source(accessor, &e.id, &[], '\''));
                                    }
                                    continue;
                                }
                                egui::CollapsingHeader::new(format!("{} — {}", e.id, e.detail))
                                    .id_salt(("fbe", title, &e.id))
                                    .show(ui, |ui| {
                                        for p in &e.properties {
                                            let value = p
                                                .value
                                                .map(|v| {
                                                    format!("  {}", format_sig(v, DEFAULT_SIG_FIGS))
                                                })
                                                .unwrap_or_default();
                                            if ui
                                                .button(format!("{}{value}", p.path.join(".")))
                                                .on_hover_text(&p.detail)
                                                .clicked()
                                            {
                                                let path: Vec<&str> =
                                                    p.path.iter().map(String::as_str).collect();
                                                picked = Some(reference_source(
                                                    accessor, &e.id, &path, '\'',
                                                ));
                                            }
                                        }
                                    });
                            }
                        });
                }
                egui::CollapsingHeader::new("Geometry helpers")
                    .id_salt("fb-helpers")
                    .show(ui, |ui| {
                        for h in &fc.catalog.helpers {
                            if ui.button(&h.signature).on_hover_text(&h.detail).clicked() {
                                picked = Some(format!("{}()", h.name));
                            }
                        }
                    });
                egui::CollapsingHeader::new("Math")
                    .id_salt("fb-math")
                    .show(ui, |ui| {
                        for b in &fc.catalog.builtins {
                            if ui.button(&b.signature).on_hover_text(&b.detail).clicked() {
                                picked = Some(if b.signature == b.name {
                                    b.name.clone()
                                } else {
                                    format!("{}()", b.name)
                                });
                            }
                        }
                    });
            });
            ui.separator();
            hint(ui, FORMULA_SEMANTICS_HELP);
            ui.collapsing("Scope", |ui| hint(ui, FORMULA_SCOPE_HELP));
        });
    if let Some(text) = picked {
        ctx.data_mut(|d| d.insert_temp(Id::new("formula-insert"), (field_id, text)));
        ctx.memory_mut(|m| m.request_focus(field_id));
    }
    if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
        ctx.data_mut(|d| d.remove::<(Id, String)>(slot));
    }
}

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
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .width(190.0)
            .show_ui(ui, |ui| {
                for (value, text) in options {
                    if ui.selectable_label(value == current, *text).clicked() && value != current {
                        out = Some(value.clone());
                    }
                }
            });
    });
    out
}

pub fn checkbox(ui: &mut Ui, label: &str, checked: bool) -> Option<bool> {
    let mut v = checked;
    ui.checkbox(&mut v, label).changed().then_some(v)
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
        .spacing([6.0, 3.0])
        .show(ui, |ui| {
            ui.label(
                RichText::new(format!("{} ({})", left.0, lsym))
                    .small()
                    .color(theme::TEXT_2),
            );
            ui.label(
                RichText::new(format!("{} ({})", right.0, rsym))
                    .small()
                    .color(theme::TEXT_2),
            );
            ui.end_row();
            let mut remove = None;
            for (i, row) in rows.iter().enumerate() {
                for (col, (kind, unit)) in [(left.1, &lu), (right.1, &ru)].into_iter().enumerate() {
                    let model = display_text(row[col], kind, unit);
                    if let Some(text) = text_commit(ui, id.with(("cell", i, col)), &model, 84.0, "")
                        && let Some(si) = parse_literal(&text, kind, unit)
                    {
                        working[i][col] = si;
                        next = Some(working.clone());
                    }
                }
                if ui
                    .small_button("×")
                    .on_hover_text(format!("Remove row {}", i + 1))
                    .clicked()
                {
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
        if ui.small_button("+ add row").clicked() {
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
        if ui.small_button("Sort by x").clicked() {
            working.sort_by(|a, b| a[0].total_cmp(&b[0]));
            next = Some(working.clone());
        }
        let paste_id = id.with("paste-open");
        let open: bool = ui.data_mut(|d| d.get_temp(paste_id)).unwrap_or(false);
        if ui
            .small_button("Paste…")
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
        ui.add(
            TextEdit::multiline(&mut text)
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .hint_text("Paste schedule data (Ctrl/Cmd+V)"),
        );
        ui.horizontal(|ui| {
            if ui.small_button("Replace rows").clicked() {
                let parsed = parse_schedule_text(&text, left.1, right.1, &lu, &ru);
                if !parsed.rows.is_empty() {
                    next = Some(parsed.rows);
                }
                if parsed.skipped > 0 {
                    ui.label(
                        RichText::new(format!("{} line(s) skipped", parsed.skipped))
                            .small()
                            .color(theme::WARN),
                    );
                }
                text.clear();
                ui.data_mut(|d| d.insert_temp(paste_id, false));
            }
        });
        ui.data_mut(|d| d.insert_temp(text_id, text));
    }
    if first_monotonic_violation(rows).is_some() {
        ui.label(
            RichText::new("⚠ x is not monotonic")
                .small()
                .color(theme::WARN),
        );
    }
    if has_duplicate_x(rows) {
        ui.label(
            RichText::new("⚠ duplicate x values")
                .small()
                .color(theme::WARN),
        );
    }
    sparkline(ui, rows);
    next
}

fn sparkline(ui: &mut Ui, rows: &[[f64; 2]]) {
    if rows.len() < 2 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().min(240.0), 36.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, theme::BG_INPUT);
    let (xmin, xmax) = rows
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[0]), b.max(r[0])));
    let (ymin, ymax) = rows
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), r| (a.min(r[1]), b.max(r[1])));
    let sx = |x: f64| {
        rect.left()
            + 3.0
            + ((x - xmin) / (xmax - xmin).max(f64::MIN_POSITIVE)) as f32 * (rect.width() - 6.0)
    };
    let sy = |y: f64| {
        rect.bottom()
            - 3.0
            - ((y - ymin) / (ymax - ymin).max(f64::MIN_POSITIVE)) as f32 * (rect.height() - 6.0)
    };
    let pts: Vec<egui::Pos2> = rows
        .iter()
        .filter(|r| r[0].is_finite() && r[1].is_finite())
        .map(|r| egui::pos2(sx(r[0]), sy(r[1])))
        .collect();
    painter.add(egui::Shape::line(pts, theme::stroke(1.5, theme::INFO)));
}

/// A small coloured status pill.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> egui::Response {
    ui.label(
        RichText::new(text)
            .small()
            .color(color)
            .background_color(theme::with_alpha(color, 36)),
    )
}

pub fn right_aligned(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}
