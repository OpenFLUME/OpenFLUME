//! Structural form components for the Setup pages: sections, field rows,
//! callouts and advanced groups.  Every colour, size and gap comes from the
//! `theme::form_*` / `theme::FORM_*` placeholders, which the design-system
//! work repoints; no page uses these components yet.
//!
//! Layout rules (docs/dev/setup-forms-design.md):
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

use egui::text::LayoutJob;
use egui::{Align, FontSelection, Id, Label, Layout, Margin, RichText, Ui, vec2};

use crate::state::units::{
    QuantityKind, UnitPreferences, convert_from_si, convert_to_si, format_number,
};
use crate::ui::icons::Icon;
use crate::ui::inspector::widgets::text_commit;
use crate::ui::theme;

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
    let width = ui
        .available_width()
        .min(theme::FORM_LABEL_WIDTH + theme::FORM_HELP_MAX_WIDTH + 60.0);
    let shown = egui::Frame::new()
        .fill(theme::with_alpha(color, theme::FORM_CALLOUT_TINT_ALPHA))
        .corner_radius(egui::CornerRadius::same(theme::FORM_CALLOUT_RADIUS))
        .inner_margin(Margin::same(m))
        .show(ui, |ui| {
            ui.set_width(width - 2.0 * f32::from(m));
            ui.spacing_mut().item_spacing.y = theme::FORM_GAP_HELP;
            add(ui)
        });
    let r = shown.response.rect;
    ui.painter().rect_filled(
        egui::Rect::from_min_max(r.left_top(), egui::pos2(r.left() + 3.0, r.bottom())),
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
    gap(ui, theme::FORM_GAP_SECTION);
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
        }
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
        let enabled = self.no_effect.is_none();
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
        let enabled = self.no_effect.is_none();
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
        } else if let Some(h) = self.help {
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
            let r = egui::ComboBox::from_id_salt(id)
                .selected_text(shown)
                .width(theme::FORM_CONTROL_WIDTH)
                .show_ui(ui, |ui| {
                    for (value, text) in options {
                        if ui.selectable_label(value == current, *text).clicked()
                            && value != current
                        {
                            out = Some(value.clone());
                        }
                    }
                });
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
        let enabled = self.no_effect.is_none();
        self.show(ui, |ui, _| {
            let mut v = checked;
            let text = if enabled {
                RichText::new(text)
            } else {
                theme::form_label_inactive(text)
            };
            ui.checkbox(&mut v, text).changed().then_some(v)
        })
    }

    /// A number field (see [`Number`]).  Returns `Some(Some(si))` for an
    /// accepted value, `Some(None)` when an optional field was cleared;
    /// a rejected entry keeps the stored value and shows why under the field.
    pub fn number(mut self, ui: &mut Ui, id: Id, n: Number<'_>) -> Option<Option<f64>> {
        let err_id = id.with("form-error");
        self.error = ui.data(|d| d.get_temp::<String>(err_id));
        let unit_id = n.quantity.map(|(k, p)| (k, p.get(k).to_string()));
        if let Some((k, p)) = n.quantity
            && k != QuantityKind::Dimensionless
            && self.unit.is_none()
        {
            self.unit = Some(p.unit(k).symbol.to_string());
        }
        let to_display = |si: f64| match &unit_id {
            Some((k, u)) => convert_from_si(*k, si, u),
            None => si,
        };
        let to_si = |v: f64| match &unit_id {
            Some((k, u)) => convert_to_si(*k, v, u),
            None => v,
        };
        let model = n
            .value
            .map(|v| format_number(to_display(v)))
            .unwrap_or_default();
        let committed = self.show(ui, |ui, label| {
            let r = text_commit(ui, id, &model, theme::FORM_NUMBER_WIDTH, n.placeholder);
            if let (Some(l), Some(resp)) = (label, ui.ctx().read_response(id)) {
                let _ = resp.labelled_by(l);
            }
            r
        })?;
        let verdict = if committed.trim().is_empty() {
            if n.optional {
                Ok(None)
            } else {
                Err("A value is required.")
            }
        } else {
            match committed.trim().parse::<f64>() {
                Ok(v) if v.is_finite() => {
                    let si = to_si(v);
                    (n.check)(si).map(|()| Some(si))
                }
                _ => Err("Enter a number."),
            }
        };
        match verdict {
            Ok(v) => {
                ui.data_mut(|d| d.remove::<String>(err_id));
                Some(v)
            }
            Err(e) => {
                ui.data_mut(|d| d.insert_temp(err_id, format!("“{}”: {e}", committed.trim())));
                None
            }
        }
    }

    /// A committed single-line text field.
    pub fn text(self, ui: &mut Ui, id: Id, model: &str, hint: &str) -> Option<String> {
        self.show(ui, |ui, _| {
            text_commit(ui, id, model, theme::FORM_CONTROL_WIDTH, hint)
        })
    }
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
    let w = (ui.available_width() - indent).min(theme::FORM_HELP_MAX_WIDTH);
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
