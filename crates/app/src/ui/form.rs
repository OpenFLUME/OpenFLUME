//! Structural form components for the Setup pages: sections, field rows,
//! callouts and advanced groups.  Every color, size and gap comes from the
//! `theme::form_*` / `theme::FORM_*` items, which point at the design
//! tokens; the Setup pages are built from them.
//!
//! Layout rules (docs/dev/design-system.md, section 8):
//!
//! * a section is a title, an optional one-line description and its rows;
//!   sections are separated by space, never by rules;
//! * a row is `label | control [unit]` with the help under the control, when
//!   the form is at least `FORM_STACK_BELOW` wide, and stacks the label above
//!   the control on narrower pages, so labels always sit nearest their own
//!   control;
//! * a checkbox puts its label on the box and indents its help to the label
//!   text;
//! * help wraps at `FORM_HELP_MAX_WIDTH` (the line-length cap);
//! * a control that has no effect in the current configuration is disabled,
//!   its label dimmed, and the reason replaces its help.
//!
//! On the design system: the token bans apply here whether or not the
//! `design-lint` feature is on (see `ui/setup`).
#![deny(clippy::disallowed_methods)]

use egui::text::LayoutJob;
use egui::{Align, FontSelection, Id, Label, Layout, Margin, RichText, Ui, vec2};

use crate::state::units::{
    QuantityKind, UnitPreferences, convert_from_si, convert_to_si, format_number,
};
use crate::ui::components;
use crate::ui::icons::Icon;
use crate::ui::theme;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// Whether the form lays rows out as `label | control` (else stacked).
pub fn is_wide(ui: &Ui) -> bool {
    ui.available_width() >= theme::FORM_STACK_BELOW
}

/// Add vertical space so the visible gap is `px`, net of item spacing.
pub fn gap(ui: &mut Ui, px: f32) {
    let s = ui.spacing().item_spacing.y;
    ui.add_space((px - s).max(0.0));
}

/// The colour of a callout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// What the current settings mean (the page summaries).
    Info,
    /// A recommendation the user can act on (suggested settings).
    Suggest,
}

/// A callout: a tinted box with a coloured left edge.  Its content is as
/// wide as the form's rows; text inside should use [`wrapped`].
pub fn callout<R>(ui: &mut Ui, tone: Tone, add: impl FnOnce(&mut Ui) -> R) -> R {
    let color = match tone {
        Tone::Info => theme::FORM_CALLOUT_ACCENT,
        Tone::Suggest => theme::FORM_SUGGEST_ACCENT,
    };
    let m = theme::FORM_CALLOUT_MARGIN;
    let width = ui.available_width().min(row_width());
    let shown = egui::Frame::new()
        .fill(theme::with_alpha(color, theme::FORM_CALLOUT_TINT_ALPHA))
        .corner_radius(radius::SURFACE)
        .inner_margin(Margin::same(m))
        .show(ui, |ui| {
            ui.set_width(width - 2.0 * f32::from(m));
            ui.spacing_mut().item_spacing.y = theme::FORM_GAP_HELP;
            add(ui)
        });
    let r = shown.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(
            r.left_top(),
            egui::pos2(r.left() + stroke::NOTIFICATION_BAR, r.bottom()),
        ),
        egui::CornerRadius {
            nw: theme::FORM_CALLOUT_RADIUS,
            sw: theme::FORM_CALLOUT_RADIUS,
            ne: 0,
            se: 0,
        },
        color,
    );
    shown.inner
}

/// The width of a wide row: the label column plus a help line.  Callouts
/// and tables span it, so the page has one right edge.
pub fn row_width() -> f32 {
    theme::FORM_LABEL_WIDTH + theme::FORM_HELP_MAX_WIDTH
}

/// One suggestion of [`suggestions`]: the setting's label, the suggested
/// value and the rule's reason.
pub struct Suggestion<'a> {
    pub label: &'a str,
    pub value: &'a str,
    pub reason: &'a str,
}

/// The "Suggested for this model" callout: each suggestion as
/// `Label → value` with its reason, and one action that applies them all.
/// Returns true when the action was clicked.  Draws nothing for an empty
/// list (the advisor never nags).
pub fn suggestions(ui: &mut Ui, items: &[Suggestion<'_>], action: &str) -> bool {
    if items.is_empty() {
        return false;
    }
    gap(ui, theme::FORM_GAP_ROW);
    callout(ui, Tone::Suggest, |ui| {
        ui.label(theme::form_callout_title("Suggested for this model"));
        for s in items {
            gap(ui, theme::FORM_GAP_HELP);
            let mut job = LayoutJob::default();
            for rich in [
                theme::form_label(s.label).color(color::TEXT_PRIMARY),
                theme::form_caption("  →  "),
                theme::form_label(s.value).color(color::TEXT_PRIMARY),
            ] {
                rich.append_to(&mut job, ui.style(), FontSelection::Default, Align::Center);
            }
            ui.label(job);
            wrapped(ui, theme::form_help(s.reason));
        }
        gap(ui, theme::FORM_GAP_ROW);
        components::button(
            ui,
            components::ButtonKind::Secondary,
            components::ControlSize::Xs,
            Some(Icon::Check),
            action,
        )
        .clicked()
    })
}

/// A "No effect now" line in the control column, for a group of rows that
/// share one reason (each row then uses [`Row::inactive`]).
pub fn inactive_note(ui: &mut Ui, reason: &str) {
    aligned(ui, |ui| {
        wrapped(
            ui,
            theme::form_help(&Icon::Info.with(&format!("No effect now: {reason}"))),
        )
    });
    gap(ui, theme::FORM_GAP_ROW);
}

/// A page summary: the current configuration in one bold line and its
/// consequence in a sentence.
pub fn summary(ui: &mut Ui, headline: &str, detail: &str) {
    callout(ui, Tone::Info, |ui| {
        ui.label(theme::form_callout_title(headline));
        wrapped(ui, theme::form_help(detail));
    });
}

/// Text that wraps at the help line length (or the available width).
pub fn wrapped(ui: &mut Ui, text: RichText) -> egui::Response {
    let w = ui.available_width().min(theme::FORM_HELP_MAX_WIDTH);
    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_max_width(w);
        ui.add(Label::new(text).wrap())
    })
    .inner
}

/// A form section: title, optional one-line description, then its rows.
/// The id scope is the title, so two sections never clash.
pub fn section<R>(
    ui: &mut Ui,
    title: &str,
    description: Option<&str>,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    gap(ui, theme::FORM_GAP_SECTION);
    section_header(ui, title, description);
    ui.push_id(("form-section", title), add).inner
}

fn section_header(ui: &mut Ui, title: &str, description: Option<&str>) {
    ui.label(theme::form_section_title(title));
    if let Some(d) = description {
        gap(ui, theme::FORM_GAP_HELP);
        wrapped(ui, theme::form_help(d));
    }
    gap(ui, theme::FORM_GAP_HEADER);
}

/// A collapsible group for settings most users never change.  The header
/// shows `status` (for example "All published values" or "2 changed") so
/// the collapsed group still says whether anything inside differs from the
/// defaults.  The body is not indented: its rows keep the page's label
/// column.
pub fn advanced<R>(
    ui: &mut Ui,
    id_salt: &str,
    title: &str,
    status: &str,
    default_open: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    gap(ui, theme::FORM_GAP_SECTION);
    let mut job = LayoutJob::default();
    theme::form_section_title(title).append_to(
        &mut job,
        ui.style(),
        FontSelection::Default,
        Align::Center,
    );
    theme::form_caption(&format!("    {status}")).append_to(
        &mut job,
        ui.style(),
        FontSelection::Default,
        Align::Center,
    );
    let out = egui::CollapsingHeader::new(job)
        .icon(super::components::disclosure_icon)
        .id_salt(id_salt)
        .default_open(default_open)
        .show_unindented(ui, |ui| {
            gap(ui, theme::FORM_GAP_HELP);
            ui.push_id(("form-advanced", id_salt), add).inner
        });
    out.body_returned
}

/// A sub-heading inside a section (one correlation of the closure group,
/// one reaction): label-sized, bright, with an optional note.
pub fn subheading(ui: &mut Ui, title: &str, note: Option<&str>) {
    gap(ui, space::S05);
    ui.label(theme::form_label(title).strong());
    if let Some(n) = note {
        wrapped(ui, theme::form_help(n));
    }
    gap(ui, theme::FORM_GAP_HEADER);
}

/// A left-aligned explanatory paragraph (the intro of a group).
pub fn description(ui: &mut Ui, text: &str) {
    wrapped(ui, theme::form_help(text));
    gap(ui, theme::FORM_GAP_ROW);
}

/// A note in the control column: help-styled, aligned with the controls.
pub fn note(ui: &mut Ui, text: &str) {
    aligned(ui, |ui| wrapped(ui, theme::form_help(text)));
    gap(ui, theme::FORM_GAP_ROW);
}

/// An error in the control column.
pub fn error(ui: &mut Ui, text: &str) {
    aligned(ui, |ui| wrapped(ui, theme::form_error(text)));
    gap(ui, theme::FORM_GAP_ROW);
}

/// Content placed in the control column (indented past the label column on
/// a wide form), for buttons and tables that belong to a section's rows.
pub fn aligned<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if is_wide(ui) {
        ui.horizontal_top(|ui| {
            ui.add_space(theme::FORM_LABEL_WIDTH);
            ui.vertical(add).inner
        })
        .inner
    } else {
        add(ui)
    }
}

/// A plain number typed in display units and stored in SI.
pub struct Number<'a> {
    /// The stored (SI) value; `None` shows the placeholder.
    pub value: Option<f64>,
    pub placeholder: &'a str,
    /// Display units for a dimensional value; `None` for plain numbers.
    pub quantity: Option<(QuantityKind, &'a UnitPreferences)>,
    /// Whether clearing the field is allowed (it commits `None`).
    pub optional: bool,
    /// The accepted range, checked on the SI value; the message says why a
    /// value was rejected (the field keeps its stored value).
    pub check: fn(f64) -> Result<(), &'static str>,
}

impl<'a> Number<'a> {
    /// An optional dimensionless number with no range check.
    pub fn plain(value: Option<f64>, placeholder: &'a str) -> Self {
        Self {
            value,
            placeholder,
            quantity: None,
            optional: true,
            check: |_| Ok(()),
        }
    }

    pub fn required(mut self) -> Self {
        self.optional = false;
        self
    }

    pub fn check(mut self, check: fn(f64) -> Result<(), &'static str>) -> Self {
        self.check = check;
        self
    }

    pub fn quantity(mut self, kind: QuantityKind, prefs: &'a UnitPreferences) -> Self {
        self.quantity = Some((kind, prefs));
        self
    }
}

/// Accepts strictly positive values.
pub fn positive(v: f64) -> Result<(), &'static str> {
    if v > 0.0 {
        Ok(())
    } else {
        Err("Must be greater than zero.")
    }
}

/// One labelled field row.  Build it, then call one of the control methods
/// (`select`, `checkbox`, `number`, `text`) or `show` for a custom control.
#[must_use = "a Row draws nothing until a control method is called"]
pub struct Row<'a> {
    label: &'a str,
    help: Option<&'a str>,
    no_effect: Option<&'a str>,
    error: Option<String>,
    unit: Option<String>,
    help_indent: f32,
    inactive: bool,
}

impl<'a> Row<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            help: None,
            no_effect: None,
            error: None,
            unit: None,
            help_indent: 0.0,
            inactive: false,
        }
    }

    /// Disabled with a dimmed label but no reason of its own: the reason
    /// is shared by its group ([`inactive_note`]), and its help is left out
    /// (it describes a setting that does nothing now).
    pub fn inactive(mut self, inactive: bool) -> Self {
        self.inactive = inactive;
        self
    }

    fn enabled(&self) -> bool {
        self.no_effect.is_none() && !self.inactive
    }

    /// Help under the control.
    pub fn help(mut self, help: &'a str) -> Self {
        self.help = Some(help);
        self
    }

    /// The control has no effect in the current configuration: it is drawn
    /// disabled and `reason` replaces the help.
    pub fn no_effect(mut self, reason: Option<&'a str>) -> Self {
        self.no_effect = reason;
        self
    }

    /// A unit or short note after the control.
    pub fn unit(mut self, unit: impl Into<String>) -> Self {
        let u = unit.into();
        self.unit = (!u.is_empty()).then_some(u);
        self
    }

    /// Draw the row around a custom control.  `add` receives the label's id
    /// (for `Response::labelled_by`) when there is a label.
    pub fn show<R>(self, ui: &mut Ui, add: impl FnOnce(&mut Ui, Option<Id>) -> R) -> R {
        let enabled = self.enabled();
        let label_text = if enabled {
            theme::form_label(self.label)
        } else {
            theme::form_label_inactive(self.label)
        };
        let out = if is_wide(ui) {
            ui.horizontal_top(|ui| {
                let w = theme::FORM_LABEL_WIDTH - ui.spacing().item_spacing.x;
                let label_id = ui
                    .allocate_ui_with_layout(
                        vec2(w, ui.spacing().interact_size.y),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(w);
                            if self.label.is_empty() {
                                return None;
                            }
                            // centre the first label line on the control's first line
                            ui.add_space(label_top_pad(ui));
                            Some(ui.add(Label::new(label_text).wrap()).id)
                        },
                    )
                    .inner;
                ui.vertical(|ui| self.body(ui, label_id, add)).inner
            })
            .inner
        } else {
            ui.vertical(|ui| {
                let label_id = (!self.label.is_empty()).then(|| {
                    let id = ui.add(Label::new(label_text).wrap()).id;
                    gap(ui, theme::FORM_GAP_HELP);
                    id
                });
                self.body(ui, label_id, add)
            })
            .inner
        };
        gap(ui, theme::FORM_GAP_ROW);
        out
    }

    fn body<R>(
        &self,
        ui: &mut Ui,
        label_id: Option<Id>,
        add: impl FnOnce(&mut Ui, Option<Id>) -> R,
    ) -> R {
        let enabled = self.enabled();
        ui.spacing_mut().item_spacing.y = theme::FORM_GAP_HELP;
        let out = ui
            .add_enabled_ui(enabled, |ui| {
                ui.horizontal(|ui| {
                    let out = add(ui, label_id);
                    if let Some(u) = &self.unit {
                        ui.label(theme::form_caption(u));
                    }
                    out
                })
                .inner
            })
            .inner;
        let indent = self.help_indent;
        if let Some(reason) = self.no_effect {
            help_line(
                ui,
                indent,
                theme::form_help(&Icon::Info.with(&format!("No effect now: {reason}"))),
            );
        } else if let Some(h) = self.help.filter(|_| !self.inactive) {
            help_line(ui, indent, theme::form_help(h));
        }
        if let Some(e) = &self.error {
            help_line(ui, indent, theme::form_error(e));
        }
        out
    }

    /// A select over `options` (value, label); returns the picked value.
    pub fn select<T: Clone + PartialEq>(
        self,
        ui: &mut Ui,
        id: Id,
        current: &T,
        options: &[(T, &str)],
    ) -> Option<T> {
        self.show(ui, |ui, label| {
            let shown = options
                .iter()
                .find(|(v, _)| v == current)
                .map_or("—", |(_, l)| *l);
            let mut out = None;
            let r = crate::ui::components::combo(
                ui,
                egui::ComboBox::from_id_salt(id)
                    .selected_text(shown)
                    .width(theme::FORM_CONTROL_WIDTH)
                    .truncate()
                    .icon(components::caret_icon),
                |ui| {
                    for (value, text) in options {
                        if ui.selectable_label(value == current, *text).clicked()
                            && value != current
                        {
                            out = Some(value.clone());
                        }
                    }
                },
            );
            if let Some(l) = label {
                let _ = r.response.labelled_by(l);
            }
            out
        })
    }

    /// A checkbox whose text is `text`; the help aligns with that text.  The
    /// row's own label (often empty) names the group in the label column.
    pub fn checkbox(mut self, ui: &mut Ui, text: &str, checked: bool) -> Option<bool> {
        self.help_indent = ui.spacing().icon_width + ui.spacing().icon_spacing;
        let enabled = self.enabled();
        self.show(ui, |ui, _| {
            let mut v = checked;
            components::checkbox_enabled(ui, &mut v, text, enabled && ui.is_enabled())
                .changed()
                .then_some(v)
        })
    }

    /// A number field (see [`Number`]).  Returns `Some(Some(si))` for an
    /// accepted value, `Some(None)` when an optional field was cleared;
    /// a rejected entry keeps the stored value and shows why under the field.
    pub fn number(mut self, ui: &mut Ui, id: Id, n: Number<'_>) -> Option<Option<f64>> {
        self.error = number_error(ui, id);
        if let Some((k, p)) = n.quantity
            && k != QuantityKind::Dimensionless
            && self.unit.is_none()
        {
            self.unit = Some(p.unit(k).symbol.to_string());
        }
        self.show(ui, |ui, label| {
            let r = number_input(ui, id, &n, theme::FORM_NUMBER_WIDTH);
            if let (Some(l), Some(resp)) = (label, ui.ctx().read_response(id)) {
                let _ = resp.labelled_by(l);
            }
            r
        })
    }

    /// A read-only value (`MONO`), centred in a control-height row so it
    /// lines up with the label like a control would.
    pub fn value(self, ui: &mut Ui, text: &str) {
        self.show(ui, |ui, _| {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), size::CONTROL_XS),
                Layout::left_to_right(Align::Center),
                |ui| {
                    // as wide as a number field, so units line up
                    ui.set_min_size(vec2(theme::FORM_NUMBER_WIDTH, size::CONTROL_XS));
                    ui.label(font::BODY.rich(text).color(color::TEXT_PRIMARY))
                },
            );
        });
    }

    /// A committed single-line text field.
    pub fn text(self, ui: &mut Ui, id: Id, model: &str, hint: &str) -> Option<String> {
        self.show(ui, |ui, label| {
            let out = text_input(ui, id, model, theme::FORM_CONTROL_WIDTH, hint);
            if let (Some(l), Some(resp)) = (label, ui.ctx().read_response(id)) {
                let _ = resp.labelled_by(l);
            }
            out
        })
    }
}

/// A single-line text field that commits on Enter or blur and reverts on
/// Escape, `CONTROL_XS` tall like every other control (also for table
/// cells, where a stock field would shrink to its text).
pub fn text_input(ui: &mut Ui, id: Id, model: &str, width: f32, hint: &str) -> Option<String> {
    let buf_id = id.with("buf");
    let mut buf: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| model.to_string());
    if !ui.memory(|m| m.has_focus(id)) {
        buf = model.to_string();
    }
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let resp = crate::ui::components::text_edit(
        ui,
        egui::TextEdit::singleline(&mut buf)
            .id(id)
            .min_size(vec2(width, size::CONTROL_XS))
            .align(egui::Align2::LEFT_CENTER)
            .hint_text(hint),
        width,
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

/// Text typed into a number field that the model does not hold: an entry
/// that failed its check, kept so the user can correct it.
#[derive(Clone)]
struct Draft {
    text: String,
    error: String,
    /// The model text when the entry was rejected: if the model changes
    /// underneath (undo, another editor), the draft is dropped.
    model: String,
}

fn draft_id(id: Id) -> Id {
    id.with("number-draft")
}

impl Number<'_> {
    fn unit_id(&self) -> Option<(QuantityKind, String)> {
        self.quantity.map(|(k, p)| (k, p.get(k).to_string()))
    }

    /// The model value as text in the display unit.
    pub fn model_text(&self) -> String {
        let unit = self.unit_id();
        self.value
            .map(|si| {
                format_number(match &unit {
                    Some((k, u)) => convert_from_si(*k, si, u),
                    None => si,
                })
            })
            .unwrap_or_default()
    }

    /// Parse and check typed text: `Ok(None)` clears an optional field,
    /// `Ok(Some(si))` is an accepted value, `Err` says why it is rejected.
    pub fn parse(&self, text: &str) -> Result<Option<f64>, &'static str> {
        let t = text.trim();
        if t.is_empty() {
            return if self.optional {
                Ok(None)
            } else {
                Err("A value is required.")
            };
        }
        match t.parse::<f64>() {
            Ok(v) if v.is_finite() => {
                let si = match self.unit_id() {
                    Some((k, u)) => convert_to_si(k, v, &u),
                    None => v,
                };
                (self.check)(si).map(|()| Some(si))
            }
            _ => Err("Enter a number."),
        }
    }
}

/// The rejection message of the number field `id`, while its rejected
/// entry is kept.
pub fn number_error(ui: &Ui, id: Id) -> Option<String> {
    ui.data(|d| d.get_temp::<Draft>(draft_id(id)))
        .map(|d| d.error)
}

/// A number text field with the commit rules of every Setup number:
///
/// * Enter or leaving the field commits; nothing is written while typing;
/// * an entry that fails [`Number::parse`] is NOT written to the model: the
///   typed text stays in the field and [`number_error`] says why, until a
///   valid entry is committed, Escape reverts it, or the model changes;
/// * Escape reverts to the model value.
///
/// Returns `Some(Some(si))` / `Some(None)` (cleared) for an accepted commit.
pub fn number_input(ui: &mut Ui, id: Id, n: &Number<'_>, width: f32) -> Option<Option<f64>> {
    number_input_in(ui, id, n, width, Align::LEFT)
}

/// [`number_input`] in a table column: right-aligned, so the column lines
/// up (the numeric-column rule).
pub fn number_cell_input(ui: &mut Ui, id: Id, n: &Number<'_>, width: f32) -> Option<Option<f64>> {
    number_input_in(ui, id, n, width, Align::RIGHT)
}

fn number_input_in(
    ui: &mut Ui,
    id: Id,
    n: &Number<'_>,
    width: f32,
    align: Align,
) -> Option<Option<f64>> {
    let model = n.model_text();
    let buf_id = id.with("buf");
    let mut draft: Option<Draft> = ui
        .data(|d| d.get_temp::<Draft>(draft_id(id)))
        .filter(|d| d.model == model);
    let focused = ui.memory(|m| m.has_focus(id));
    let shown = draft
        .as_ref()
        .map_or_else(|| model.clone(), |d| d.text.clone());
    let mut buf = if focused {
        ui.data(|d| d.get_temp::<String>(buf_id)).unwrap_or(shown)
    } else {
        shown
    };
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let resp = crate::ui::components::text_edit(
        ui,
        egui::TextEdit::singleline(&mut buf)
            .id(id)
            .min_size(vec2(width, size::CONTROL_XS))
            .align(egui::Align2([align, Align::Center]))
            .hint_text(n.placeholder),
        width,
    );
    let mut out = None;
    if escape && (resp.has_focus() || resp.lost_focus()) {
        buf = model.clone();
        draft = None;
        resp.surrender_focus();
    } else if resp.lost_focus() {
        if buf == model {
            draft = None;
        } else {
            match n.parse(&buf) {
                Ok(v) => {
                    draft = None;
                    out = Some(v);
                }
                Err(e) => {
                    draft = Some(Draft {
                        text: buf.clone(),
                        error: e.to_string(),
                        model: model.clone(),
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
    }
    ui.data_mut(|d| {
        d.insert_temp(buf_id, buf);
        match draft {
            Some(dr) => {
                d.insert_temp(draft_id(id), dr);
            }
            None => d.remove::<Draft>(draft_id(id)),
        }
    });
    out
}

/// The padding that centres a label's first line on a control's first line.
fn label_top_pad(ui: &Ui) -> f32 {
    let style = ui.style().clone();
    let label_h = ui.fonts_mut(|f| theme::form_label("Ag").font_height(f, &style));
    let control_h = ui
        .spacing()
        .interact_size
        .y
        .max(label_h + 2.0 * ui.spacing().button_padding.y);
    ((control_h - label_h) / 2.0).max(0.0)
}

fn help_line(ui: &mut Ui, indent: f32, text: RichText) {
    let w = (ui.available_width() - indent).min(theme::FORM_HELP_MAX_WIDTH - indent);
    ui.horizontal_top(|ui| {
        if indent > 0.0 {
            ui.add_space(indent);
        }
        ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(w);
            ui.add(Label::new(text).wrap());
        });
    });
}
