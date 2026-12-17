//! The design system's components: thin widgets that consume only
//! [`super::tokens`].  Which one to use when is in `docs/dev/design-system.md`
//! ("Components").  Every widget here allocates its own rect (no nested `Ui`),
//! so they are wrap-safe in `horizontal_wrapped` toolbars, and each sets its
//! accessible label so tests and screen readers find it by what it says.
//!
//! The states are the same everywhere: rest, hover, pressed (active),
//! keyboard focus (a [`FOCUS`](color::FOCUS) ring; egui gives buttons focus
//! only from the keyboard, so a click never leaves a ring behind), selected,
//! disabled, and for fields, error.

use egui::{
    Align, Align2, Color32, CornerRadius, Id, Margin, Rect, Response, RichText, Role, Sense, Shape,
    StrokeKind, TextWrapMode, Ui, Vec2, WidgetInfo, WidgetText, vec2,
};

use super::icons::Icon;
use super::surface::Level;
use super::tokens::{color, font, radius, size, space, stroke};

/// The two control heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSize {
    /// 32 px: toolbar, primary actions, tabs, headers.
    Sm,
    /// 24 px: inspector fields, rows, chips, plot toolbar, menus.
    Xs,
}

impl ControlSize {
    pub fn height(self) -> f32 {
        match self {
            ControlSize::Sm => size::CONTROL_SM,
            ControlSize::Xs => size::CONTROL_XS,
        }
    }

    /// Horizontal padding of a text control (Carbon: 16 at `sm`, 8 at `xs`).
    pub fn padding_x(self) -> f32 {
        match self {
            ControlSize::Sm => space::S05,
            ControlSize::Xs => space::S03,
        }
    }
}

/// The button kinds (see the spec for when to use which).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The one main action of a view or dialog (Run, Create, Save).
    Primary,
    /// The alternatives beside a primary (Cancel, Export…).
    Secondary,
    /// Toolbar, row and inline actions; the default in dense UI.
    Ghost,
    /// A destructive action that a confirmation dialog is about.
    Danger,
    /// A destructive inline action (Discard, Delete in a row).
    DangerGhost,
}

/// The fill, border and text of a control in one state.
#[derive(Debug, Clone, Copy)]
struct Look {
    fill: Color32,
    border: Color32,
    text: Color32,
}

/// The interaction state a control is drawn in.  Widgets derive it from
/// their response; the specimen forces it ([`button_preview`] etc.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Rest,
    Hover,
    Active,
    Focus,
    Selected,
    Disabled,
    Error,
}

impl State {
    pub const ALL: [State; 7] = [
        State::Rest,
        State::Hover,
        State::Active,
        State::Focus,
        State::Selected,
        State::Disabled,
        State::Error,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            State::Rest => "default",
            State::Hover => "hover",
            State::Active => "active",
            State::Focus => "focus",
            State::Selected => "selected",
            State::Disabled => "disabled",
            State::Error => "error",
        }
    }

    /// The state of a live widget.
    pub fn of(r: &Response, selected: bool) -> State {
        if !r.enabled() {
            State::Disabled
        } else if r.is_pointer_button_down_on() {
            State::Active
        } else if r.hovered() {
            State::Hover
        } else if selected {
            State::Selected
        } else if r.has_focus() {
            State::Focus
        } else {
            State::Rest
        }
    }
}

fn button_look(kind: ButtonKind, state: State, level: Level) -> Look {
    let none = color::TRANSPARENT;
    if state == State::Disabled {
        let fill = match kind {
            ButtonKind::Ghost | ButtonKind::DangerGhost => none,
            _ => color::BUTTON_DISABLED,
        };
        return Look {
            fill,
            border: none,
            text: color::TEXT_DISABLED,
        };
    }
    let pick = |rest, hov, act| match state {
        State::Active => act,
        State::Hover => hov,
        _ => rest,
    };
    let lit = matches!(state, State::Hover | State::Active);
    match kind {
        ButtonKind::Primary => Look {
            fill: pick(
                color::BUTTON_PRIMARY,
                color::BUTTON_PRIMARY_HOVER,
                color::BUTTON_PRIMARY_ACTIVE,
            ),
            border: none,
            text: color::TEXT_ON_COLOR,
        },
        ButtonKind::Secondary => Look {
            fill: pick(
                color::BUTTON_SECONDARY,
                color::BUTTON_SECONDARY_HOVER,
                color::BUTTON_SECONDARY_ACTIVE,
            ),
            border: none,
            text: color::TEXT_PRIMARY,
        },
        ButtonKind::Ghost if state == State::Selected => Look {
            fill: color::HIGHLIGHT,
            border: none,
            text: color::TEXT_ON_HIGHLIGHT,
        },
        ButtonKind::Ghost => Look {
            fill: pick(none, color::BACKGROUND_HOVER, color::BACKGROUND_ACTIVE),
            border: none,
            text: color::TEXT_PRIMARY,
        },
        ButtonKind::Danger => Look {
            fill: pick(
                color::BUTTON_DANGER,
                color::BUTTON_DANGER_HOVER,
                color::BUTTON_DANGER_ACTIVE,
            ),
            border: none,
            text: color::TEXT_ON_COLOR,
        },
        ButtonKind::DangerGhost => Look {
            fill: pick(none, color::BUTTON_DANGER, color::BUTTON_DANGER_ACTIVE),
            border: none,
            text: if lit {
                color::TEXT_ON_COLOR
            } else {
                // The red step of the surface it sits on (a menu's is lighter).
                level.error_text()
            },
        },
    }
}

/// The keyboard focus ring: 2 px [`color::FOCUS`] inside the control's edge
/// with a 1 px [`color::FOCUS_INSET`] gap, Carbon's double ring.
pub fn focus_ring(ui: &Ui, r: &Response, rect: Rect, corner: CornerRadius) {
    paint_focus(ui, r.has_focus(), rect, corner);
}

fn paint_focus(ui: &Ui, on: bool, rect: Rect, corner: CornerRadius) {
    if on {
        let p = ui.painter();
        p.rect_stroke(
            rect,
            corner,
            stroke::focus(color::FOCUS),
            StrokeKind::Inside,
        );
        p.rect_stroke(
            rect.shrink(stroke::FOCUS),
            corner,
            stroke::border(color::FOCUS_INSET),
            StrokeKind::Inside,
        );
    }
}

fn paint_look(ui: &Ui, rect: Rect, look: Look) {
    let p = ui.painter();
    p.rect_filled(rect, radius::CONTROL, look.fill);
    if look.border != color::TRANSPARENT {
        p.rect_stroke(
            rect,
            radius::CONTROL,
            stroke::border(look.border),
            StrokeKind::Inside,
        );
    }
}

fn galley(ui: &Ui, text: &str, style: &font::TypeStyle) -> std::sync::Arc<egui::Galley> {
    WidgetText::from(style.rich(text)).into_galley(
        ui,
        Some(TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    )
}

/// A button: `kind` × `size`, an optional leading icon, a text label.
pub fn button(
    ui: &mut Ui,
    kind: ButtonKind,
    size: ControlSize,
    icon: Option<Icon>,
    label: &str,
) -> Response {
    button_impl(ui, kind, size, icon, label, true, None)
}

/// A selectable chip: an XS ghost button that is highlighted while
/// `selected` (one view among several, where the views also carry their own
/// actions, so they cannot be one [`segmented`] control).  Its role is a
/// selectable label, so tests and screen readers read its state.
pub fn chip(ui: &mut Ui, selected: bool, icon: Option<Icon>, label: &str) -> Response {
    let text = galley(ui, label, &font::BODY);
    let icon_w = if icon.is_some() {
        size::ICON + space::S03
    } else {
        0.0
    };
    let pad = ControlSize::Xs.padding_x();
    let (rect, r) = ui.allocate_exact_size(
        vec2(pad + icon_w + text.size().x + pad, size::CONTROL_XS),
        Sense::click(),
    );
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    if ui.is_rect_visible(rect) {
        let mut state = State::of(&r, selected);
        if selected && state == State::Hover {
            state = State::Selected;
        }
        let look = button_look(ButtonKind::Ghost, state, super::surface::level_of(ui));
        paint_look(ui, rect, look);
        let mut x = rect.left() + pad;
        if let Some(i) = icon {
            paint_icon(
                ui,
                egui::pos2(x + size::ICON / 2.0, rect.center().y),
                i,
                look.text,
            );
            x += icon_w;
        }
        ui.painter().galley(
            egui::pos2(x, rect.center().y - text.size().y / 2.0),
            text,
            look.text,
        );
        focus_ring(ui, &r, rect, radius::CONTROL);
    }
    r
}

/// [`button`] that can be switched off without a nested `Ui`.
pub fn button_enabled(
    ui: &mut Ui,
    kind: ButtonKind,
    size: ControlSize,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
) -> Response {
    button_impl(ui, kind, size, icon, label, enabled, None)
}

/// A non-interactive [`button`] drawn in `state` (the specimen).
pub fn button_preview(
    ui: &mut Ui,
    kind: ButtonKind,
    size: ControlSize,
    icon: Option<Icon>,
    label: &str,
    state: State,
) -> Response {
    button_impl(
        ui,
        kind,
        size,
        icon,
        label,
        state != State::Disabled,
        Some(state),
    )
}

fn button_impl(
    ui: &mut Ui,
    kind: ButtonKind,
    size: ControlSize,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    force: Option<State>,
) -> Response {
    let text = galley(ui, label, &font::BODY);
    let icon_w = if icon.is_some() {
        size::ICON + space::S03
    } else {
        0.0
    };
    let pad = size.padding_x();
    let desired = vec2(pad + icon_w + text.size().x + pad, size.height());
    let sense = if enabled && force.is_none() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut r) = ui.allocate_exact_size(desired, sense);
    if !enabled {
        r.flags.remove(egui::response::Flags::ENABLED);
    }
    r.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let state = force.unwrap_or_else(|| State::of(&r, false));
        let look = button_look(kind, state, super::surface::level_of(ui));
        paint_look(ui, rect, look);
        let mut x = rect.left() + pad;
        if let Some(i) = icon {
            paint_icon(
                ui,
                egui::pos2(x + size::ICON / 2.0, rect.center().y),
                i,
                look.text,
            );
            x += icon_w;
        }
        let y = rect.center().y - text.size().y / 2.0;
        ui.painter().galley(egui::pos2(x, y), text, look.text);
        paint_focus(
            ui,
            state == State::Focus || r.has_focus(),
            rect,
            radius::CONTROL,
        );
    }
    r
}

fn paint_icon(ui: &Ui, center: egui::Pos2, icon: Icon, c: Color32) {
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        icon.glyph(),
        font::icon(size::ICON),
        c,
    );
}

/// A square ghost icon button.  `tooltip` is the hover text and the
/// accessible label (see `icons::accessible_label`).
pub fn icon_button(ui: &mut Ui, size: ControlSize, icon: Icon, tooltip: &str) -> Response {
    icon_button_impl(ui, size, icon, tooltip, None, true, None)
}

/// [`icon_button`] for a destructive inline action (`DangerGhost`: the
/// glyph in the danger text role, a danger fill on hover).
pub fn icon_button_danger(ui: &mut Ui, size: ControlSize, icon: Icon, tooltip: &str) -> Response {
    icon_button_kind(
        ui,
        ButtonKind::DangerGhost,
        size,
        icon,
        tooltip,
        None,
        true,
        None,
    )
}

/// A non-interactive [`icon_button`] drawn in `state` (the specimen).
pub fn icon_button_preview(ui: &mut Ui, size: ControlSize, icon: Icon, state: State) -> Response {
    let on = (state == State::Selected).then_some(true);
    icon_button_impl(
        ui,
        size,
        icon,
        state.as_str(),
        on,
        state != State::Disabled,
        Some(state),
    )
}

/// [`icon_button`] with a pressed state (a tool, a view toggle).
pub fn icon_toggle(
    ui: &mut Ui,
    size: ControlSize,
    icon: Icon,
    on: bool,
    tooltip: &str,
) -> Response {
    icon_button_impl(ui, size, icon, tooltip, Some(on), true, None)
}

/// [`icon_button`] that can be switched off without a nested `Ui`.
pub fn icon_button_enabled(
    ui: &mut Ui,
    size: ControlSize,
    icon: Icon,
    tooltip: &str,
    enabled: bool,
) -> Response {
    icon_button_impl(ui, size, icon, tooltip, None, enabled, None)
}

fn icon_button_impl(
    ui: &mut Ui,
    size: ControlSize,
    icon: Icon,
    tooltip: &str,
    on: Option<bool>,
    enabled: bool,
    force: Option<State>,
) -> Response {
    icon_button_kind(
        ui,
        ButtonKind::Ghost,
        size,
        icon,
        tooltip,
        on,
        enabled,
        force,
    )
}

#[allow(clippy::too_many_arguments)]
fn icon_button_kind(
    ui: &mut Ui,
    kind: ButtonKind,
    size: ControlSize,
    icon: Icon,
    tooltip: &str,
    on: Option<bool>,
    enabled: bool,
    force: Option<State>,
) -> Response {
    let h = size.height();
    let sense = if enabled && force.is_none() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut r) = ui.allocate_exact_size(Vec2::splat(h), sense);
    if !enabled {
        r.flags.remove(egui::response::Flags::ENABLED);
    }
    let label = super::icons::accessible_label(tooltip);
    r.widget_info(|| match on {
        Some(s) => WidgetInfo::selected(Role::Button, enabled, s, label),
        None => WidgetInfo::labeled(Role::Button, enabled, label),
    });
    if ui.is_rect_visible(rect) {
        let state = force.unwrap_or_else(|| State::of(&r, on == Some(true)));
        let mut look = button_look(kind, state, super::surface::level_of(ui));
        if on == Some(false) && enabled {
            look.text = color::ICON_SECONDARY;
        }
        paint_look(ui, rect, look);
        paint_icon(ui, rect.center(), icon, look.text);
        paint_focus(
            ui,
            state == State::Focus || r.has_focus(),
            rect,
            radius::CONTROL,
        );
    }
    if enabled {
        r.on_hover_text(tooltip)
    } else {
        r.on_disabled_hover_text(tooltip)
    }
}

/// Show / hide a series, layer or overlay: an eye that never changes the
/// model.  (A checkbox is for a setting; see the spec.)
pub fn eye_toggle(ui: &mut Ui, visible: &mut bool, what: &str) -> Response {
    let icon = if *visible { Icon::Eye } else { Icon::EyeOff };
    let tip = if *visible {
        format!("Hide {what}")
    } else {
        format!("Show {what}")
    };
    let r = icon_button_impl(ui, ControlSize::Xs, icon, &tip, None, true, None);
    if r.clicked() {
        *visible = !*visible;
    }
    r
}

/// A checkbox with a label: an XS row, the box [`size::INDICATOR`] with a
/// [`color::BORDER_STRONG_01`] edge, filled with [`color::INTERACTIVE`] when
/// checked.  The label is part of the target.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    checkbox_enabled(ui, checked, label, true)
}

/// [`checkbox`] that can be switched off without a nested `Ui`.
pub fn checkbox_enabled(ui: &mut Ui, checked: &mut bool, label: &str, enabled: bool) -> Response {
    checkbox_impl(ui, checked, label, enabled, None)
}

/// A non-interactive [`checkbox`] drawn in `state` (the specimen).
pub fn checkbox_preview(ui: &mut Ui, checked: bool, label: &str, state: State) -> Response {
    let mut c = checked;
    checkbox_impl(ui, &mut c, label, state != State::Disabled, Some(state))
}

fn checkbox_impl(
    ui: &mut Ui,
    checked: &mut bool,
    label: &str,
    enabled: bool,
    force: Option<State>,
) -> Response {
    let text = galley(ui, label, &font::BODY);
    let desired = vec2(
        size::INDICATOR + space::S03 + text.size().x,
        size::CONTROL_XS,
    );
    let sense = if enabled && force.is_none() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut r) = ui.allocate_exact_size(desired, sense);
    if !enabled {
        r.flags.remove(egui::response::Flags::ENABLED);
    }
    if r.clicked() {
        *checked = !*checked;
        r.mark_changed();
    }
    let on = *checked;
    r.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, on, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let b = Rect::from_center_size(
            egui::pos2(rect.left() + size::INDICATOR / 2.0, rect.center().y),
            Vec2::splat(size::INDICATOR),
        );
        let state = force.unwrap_or_else(|| State::of(&r, false));
        let lit = matches!(state, State::Hover | State::Active);
        let (fill, edge) = match (state, on, lit) {
            (State::Disabled, _, _) => (color::TRANSPARENT, color::BORDER_DISABLED),
            (State::Error, false, _) => (color::FIELD, color::SUPPORT_ERROR),
            (_, true, _) => (color::INTERACTIVE, color::INTERACTIVE),
            (_, false, true) => (color::FIELD_HOVER, color::BORDER_STRONG_02),
            (_, false, false) => (color::FIELD, color::BORDER_STRONG_01),
        };
        let corner = radius::CONTROL;
        p.rect_filled(b, corner, fill);
        p.rect_stroke(b, corner, stroke::border(edge), StrokeKind::Inside);
        if on {
            let s = b.shrink(space::S01 + stroke::BORDER);
            let c = if enabled {
                color::TEXT_ON_COLOR
            } else {
                color::TEXT_DISABLED
            };
            p.add(Shape::line(
                vec![
                    egui::pos2(s.left(), s.center().y),
                    egui::pos2(s.left() + s.width() * 0.38, s.bottom() - s.height() * 0.18),
                    egui::pos2(s.right(), s.top() + s.height() * 0.15),
                ],
                stroke::focus(c),
            ));
        }
        let tc = if enabled {
            color::TEXT_PRIMARY
        } else {
            color::TEXT_DISABLED
        };
        let x = b.right() + space::S03;
        p.galley(
            egui::pos2(x, rect.center().y - text.size().y / 2.0),
            text,
            tc,
        );
        paint_focus(
            ui,
            state == State::Focus || r.has_focus(),
            b.expand(space::S01),
            radius::CONTROL,
        );
    }
    r
}

/// Segmented chips: one choice among a few views of the same content
/// (quantity, mode).  XS tall, joined, the selected one highlighted.  Returns
/// the response of the chip that was clicked, if any.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
) -> Option<Response> {
    let labelled: Vec<(T, &str, &str)> = options.iter().map(|(v, l)| (*v, *l, *l)).collect();
    segmented_labelled(ui, current, &labelled)
}

/// [`segmented`] whose chips carry their own accessible label and tooltip
/// (`(value, shown text, label)`): "Color by Pressure" for the chip that
/// says "Pressure".
pub fn segmented_labelled<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str, &str)],
) -> Option<Response> {
    let texts: Vec<_> = options
        .iter()
        .map(|(_, l, _)| galley(ui, l, &font::BODY))
        .collect();
    let pad = ControlSize::Xs.padding_x();
    let widths: Vec<f32> = texts.iter().map(|t| t.size().x + 2.0 * pad).collect();
    let total = widths.iter().sum::<f32>();
    let (outer, _) = ui.allocate_exact_size(vec2(total, size::CONTROL_XS), Sense::hover());
    let mut clicked = None;
    let mut x = outer.left();
    let p = ui.painter().clone();
    // The track: a sunken fill (iOS's segmented control), no outline.
    p.rect_filled(outer, radius::CONTROL, color::FIELD);
    for (i, ((value, shown, label), text)) in options.iter().zip(texts).enumerate() {
        let rect = Rect::from_min_size(egui::pos2(x, outer.top()), vec2(widths[i], outer.height()));
        x += widths[i];
        let id = ui.scope_id().with(("segmented", shown, i));
        let mut r = ui.interact(rect, id, Sense::click());
        let selected = *current == *value;
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, *label));
        if label != shown {
            r = r.on_hover_text(*label);
        }
        let look = button_look(
            ButtonKind::Ghost,
            State::of(&r, selected),
            super::surface::level_of(ui),
        );
        let corner = match (i == 0, i + 1 == options.len()) {
            (true, true) => radius::CONTROL,
            (true, false) => CornerRadius {
                ne: 0,
                se: 0,
                ..radius::CONTROL
            },
            (false, true) => CornerRadius {
                nw: 0,
                sw: 0,
                ..radius::CONTROL
            },
            (false, false) => radius::NONE,
        };
        p.rect_filled(rect, corner, look.fill);
        p.galley(
            egui::pos2(rect.left() + pad, rect.center().y - text.size().y / 2.0),
            text,
            look.text,
        );
        if i > 0 && !selected && *current != options[i - 1].0 {
            p.vline(
                rect.left(),
                rect.y_range().shrink(space::S02),
                stroke::border(color::BORDER_SUBTLE_01),
            );
        }
        focus_ring(ui, &r, rect, corner);
        if r.clicked() {
            *current = *value;
            clicked = Some(r);
        }
    }
    clicked
}

/// Editor-style tabs: SM tall, the selected tab on the content's layer with a
/// 2 px [`color::INTERACTIVE`] indicator on top.  Returns the clicked tab.
pub fn tabs<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, Option<Icon>, &str)],
) -> Option<Response> {
    let mut clicked = None;
    for (value, icon, label) in options {
        let r = tab(ui, *current == *value, *icon, label);
        if r.clicked() {
            *current = *value;
            clicked = Some(r);
        }
    }
    clicked
}

/// One editor tab (see [`tabs`]): for strips whose tabs are not one enum
/// (the Model tab, open subnetworks, the pages).
pub fn tab(ui: &mut Ui, selected: bool, icon: Option<Icon>, label: &str) -> Response {
    tab_sized(ui, selected, icon, label, ControlSize::Sm)
}

/// [`tab`] with the padding of `pad` (`Xs`: a narrow strip; the height stays
/// `CONTROL_SM`).
pub fn tab_sized(
    ui: &mut Ui,
    selected: bool,
    icon: Option<Icon>,
    label: &str,
    pad: ControlSize,
) -> Response {
    let text = galley(ui, label, &font::BODY);
    let icon_w = if icon.is_some() {
        size::ICON + space::S03
    } else {
        0.0
    };
    let pad = pad.padding_x();
    let (rect, r) = ui.allocate_exact_size(
        vec2(pad + icon_w + text.size().x + pad, size::CONTROL_SM),
        Sense::click(),
    );
    r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let fill = if selected {
            color::BACKGROUND
        } else if r.hovered() {
            color::LAYER_HOVER_01
        } else {
            color::TRANSPARENT
        };
        p.rect_filled(rect, radius::NONE, fill);
        if selected {
            p.hline(
                rect.x_range(),
                rect.top() + stroke::FOCUS / 2.0,
                stroke::focus(color::INTERACTIVE),
            );
        }
        let tc = if selected {
            color::TEXT_PRIMARY
        } else {
            color::TEXT_SECONDARY
        };
        let mut x = rect.left() + pad;
        if let Some(i) = icon {
            paint_icon(ui, egui::pos2(x + size::ICON / 2.0, rect.center().y), i, tc);
            x += icon_w;
        }
        p.galley(
            egui::pos2(x, rect.center().y - text.size().y / 2.0),
            text,
            tc,
        );
        focus_ring(ui, &r, rect, radius::NONE);
    }
    r
}

/// The colour family of a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagKind {
    /// Neutral metadata (units, kinds, counts).
    Gray,
    /// "Active", "auto", the current item.
    Accent,
    /// Converged, OK.
    Green,
    /// Failed, error count.
    Red,
}

/// A tag: a non-interactive label with a background.  Its height is its
/// text's (`LABEL` line + `S01` padding), not a control height: a tag sits
/// inside an XS row.
pub fn tag(ui: &mut Ui, kind: TagKind, text: &str) -> Response {
    let (bg, fg) = tag_colors(kind);
    let g = galley(ui, text, &font::LABEL);
    let desired = vec2(
        g.size().x + 2.0 * space::S03,
        font::LABEL.line_height + 2.0 * space::S01,
    );
    let (rect, r) = ui.allocate_exact_size(desired, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let p = ui.painter();
    p.rect_filled(rect, radius::CONTROL, bg);
    p.galley(
        egui::pos2(rect.left() + space::S03, rect.center().y - g.size().y / 2.0),
        g,
        fg,
    );
    r
}

/// A clickable [`tag`] (the canvas's next-step tag): the tag's look, a
/// lighter fill on hover, truncated to `max_width`.  The accessible label is
/// `text`.
pub fn tag_button(ui: &mut Ui, kind: TagKind, text: &str, max_width: f32) -> Response {
    let (bg, fg) = tag_colors(kind);
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.to_owned(), font::LABEL.font_id(), fg);
    job.wrap =
        egui::text::TextWrapping::truncate_at_width((max_width - 2.0 * space::S03).max(space::S06));
    let g = ui.fonts_mut(|f| f.layout_job(job));
    let desired = vec2(
        g.size().x + 2.0 * space::S03,
        font::LABEL.line_height + 2.0 * space::S01,
    );
    let (rect, r) = ui.allocate_exact_size(desired, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, radius::CONTROL, bg);
        if r.is_pointer_button_down_on() {
            p.rect_filled(rect, radius::CONTROL, color::BACKGROUND_ACTIVE);
        } else if r.hovered() {
            p.rect_filled(rect, radius::CONTROL, color::BACKGROUND_HOVER);
        }
        p.galley(
            egui::pos2(rect.left() + space::S03, rect.center().y - g.size().y / 2.0),
            g,
            fg,
        );
        focus_ring(ui, &r, rect, radius::CONTROL);
    }
    r
}

fn tag_colors(kind: TagKind) -> (Color32, Color32) {
    match kind {
        TagKind::Gray => (color::TAG_GRAY_BG, color::TAG_GRAY_TEXT),
        TagKind::Accent => (color::TAG_ACCENT_BG, color::TAG_ACCENT_TEXT),
        TagKind::Green => (color::TAG_GREEN_BG, color::TAG_GREEN_TEXT),
        TagKind::Red => (color::TAG_RED_BG, color::TAG_RED_TEXT),
    }
}

/// The button of a select-like menu (the canvas header's Fluid and Mode): a
/// field's look (sunken fill, `CONTROL` radius, no edge) with the caret,
/// for `egui::containers::menu::MenuButton::from_button`.
pub fn select_button(text: &str) -> egui::Button<'static> {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::TextFormat::simple(font::BODY.font_id(), color::TEXT_PRIMARY),
    );
    job.append(
        Icon::CaretDown.glyph(),
        space::S03,
        egui::TextFormat::simple(font::icon(size::INDICATOR), color::ICON_PRIMARY),
    );
    egui::Button::new(job)
        .fill(color::FIELD)
        .stroke(egui::Stroke::NONE)
        .corner_radius(radius::CONTROL)
}

/// The kind of an inline notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationKind {
    Error,
    Warning,
    Success,
    Info,
}

impl NotificationKind {
    fn look(self) -> (Color32, Icon) {
        match self {
            NotificationKind::Error => (color::SUPPORT_ERROR, Icon::Error),
            NotificationKind::Warning => (color::SUPPORT_WARNING, Icon::Warning),
            NotificationKind::Success => (color::SUPPORT_SUCCESS, Icon::Ok),
            NotificationKind::Info => (color::SUPPORT_INFO, Icon::Info),
        }
    }
}

/// An inline notification (Carbon low-contrast): a raised surface with a 3 px
/// status bar on the left, the status icon, a `HEADING_01` title, an optional
/// body and an optional ghost action.  Returns the action's response.
pub fn inline_notification(
    ui: &mut Ui,
    kind: NotificationKind,
    title: &str,
    body: Option<&str>,
    action: Option<&str>,
) -> Option<Response> {
    let (accent, icon) = kind.look();
    let inner = egui::Frame::new()
        .fill(color::LAYER_02)
        .corner_radius(radius::SURFACE)
        .inner_margin(Margin {
            left: space::m(space::S04 + stroke::NOTIFICATION_BAR),
            right: space::m(space::S03),
            top: space::m(space::S03),
            bottom: space::m(space::S03),
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut act = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::S03;
                ui.label(
                    RichText::new(icon.glyph())
                        .font(font::icon(size::ICON))
                        .color(accent),
                );
                ui.label(font::HEADING_01.rich(title).color(color::TEXT_PRIMARY));
                if let Some(b) = body {
                    ui.label(font::BODY.rich(b).color(color::TEXT_SECONDARY));
                }
                if let Some(a) = action {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        act = Some(button(ui, ButtonKind::Ghost, ControlSize::Xs, None, a));
                    });
                }
            });
            act
        });
    let rect = inner.response.rect;
    let bar = Rect::from_min_max(
        rect.left_top(),
        egui::pos2(rect.left() + stroke::NOTIFICATION_BAR, rect.bottom()),
    );
    ui.painter().rect_filled(
        bar,
        CornerRadius {
            nw: radius::SURFACE.nw,
            sw: radius::SURFACE.sw,
            ne: 0,
            se: 0,
        },
        accent,
    );
    inner.inner
}

/// A section header inside a tool window or form: `HEADING_01` title, a
/// hairline above.
pub fn section_header(ui: &mut Ui, title: &str) {
    section_header_with(ui, title, |_| {});
}

/// [`section_header`] with right-aligned actions (XS icon buttons).
pub fn section_header_with(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    ui.add_space(space::S03);
    let w = ui.available_width();
    let (line, _) = ui.allocate_exact_size(vec2(w, stroke::BORDER), Sense::hover());
    ui.painter()
        .rect_filled(line, radius::NONE, color::BORDER_SUBTLE_01);
    row(ui, size::CONTROL_XS, |ui| {
        ui.label(font::HEADING_01.rich(title).color(color::TEXT_PRIMARY));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), actions);
    });
}

/// A tool window's header row: SM tall, `HEADING_01` title, actions on the
/// right (the IDE pattern; see the spec).
pub fn tool_window_header(ui: &mut Ui, title: &str, actions: impl FnOnce(&mut Ui)) {
    row(ui, size::CONTROL_SM, |ui| {
        ui.label(font::HEADING_01.rich(title).color(color::TEXT_PRIMARY));
        ui.with_layout(egui::Layout::right_to_left(Align::Center), actions);
    });
}

/// A full-width row of a fixed height with its contents centred vertically.
pub fn row<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(w, height),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_min_size(vec2(w, height));
            add(ui)
        },
    )
    .inner
}

/// One inspector row (the JetBrains / Xcode property-sheet pattern): the label
/// in a fixed column, `LABEL` in `TEXT_SECONDARY`, centred on the first 24 px
/// line; the editor fills the rest and may be taller (a formula's preview, a
/// grid).  A label wider than its column goes above the editor instead of
/// being cut.  The label names the editor's inputs for assistive technology.
pub fn property_row<R>(
    ui: &mut Ui,
    label: &str,
    label_width: f32,
    editor: impl FnOnce(&mut Ui) -> R,
) -> R {
    let g = galley(ui, label, &font::LABEL);
    if g.size().x > label_width {
        return ui
            .vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::S01;
                let l = ui.label(font::LABEL.rich(label).color(color::TEXT_SECONDARY));
                ui.label_inputs_by(l.id, editor)
            })
            .inner;
    }
    ui.with_layout(egui::Layout::left_to_right(Align::Min), |ui| {
        let (rect, r) = ui.allocate_exact_size(vec2(label_width, size::CONTROL_XS), Sense::hover());
        r.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
        ui.painter().galley(
            egui::pos2(rect.left(), rect.center().y - g.size().y / 2.0),
            g,
            color::TEXT_SECONDARY,
        );
        ui.vertical(|ui| {
            ui.set_min_height(size::CONTROL_XS);
            ui.label_inputs_by(r.id, editor)
        })
        .inner
    })
    .inner
}

/// A read-only value with its unit (`"225.6 kPa"`): the number
/// right-aligned in a [`size::VALUE_NUMBER_WIDTH`] cell, the unit after it,
/// so a column of values lines up on the units digit (the figures are
/// tabular, `ui::fonts`) and the units start at one x.  Text that is not a
/// number keeps the cell's left edge.
pub fn value(ui: &mut Ui, text: &str, c: Color32) -> Response {
    let (number, unit) = split_value(text);
    let full = vec2(ui.available_width(), size::CONTROL_XS);
    let (rect, r) = ui.allocate_exact_size(full, Sense::hover());
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    let p = ui.painter_at(rect);
    let y = rect.center().y;
    // A missing value ("—") stands where its number would.
    let number = number.or((text == "—").then_some(text));
    let Some(number) = number else {
        let g = galley(ui, text, &font::BODY);
        p.galley(egui::pos2(rect.left(), y - g.size().y / 2.0), g, c);
        return r;
    };
    // The same cell on every row of a dock (its width is the dock's), with
    // room left for a unit on a narrow one.
    let ng = galley(ui, number, &font::BODY);
    let cell = size::VALUE_NUMBER_WIDTH
        .min(rect.width() - size::VALUE_UNIT_WIDTH)
        .max(ng.size().x);
    let right = rect.left() + cell;
    p.galley(
        egui::pos2(right - ng.size().x, y - ng.size().y / 2.0),
        ng,
        c,
    );
    if !unit.is_empty() {
        let ug = galley(ui, unit, &font::BODY);
        p.galley(
            egui::pos2(right + space::S02, y - ug.size().y / 2.0),
            ug,
            color::TEXT_SECONDARY,
        );
    }
    r
}

/// `"225.6 kPa"` → (`Some("225.6")`, `"kPa"`); `"—"` → (`None`, `""`).
pub fn split_value(text: &str) -> (Option<&str>, &str) {
    let (head, tail) = text.split_once(' ').unwrap_or((text, ""));
    let numeric = head
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit() || matches!(c, '-' | '−' | '+' | '.'))
        && head.chars().any(|c| c.is_ascii_digit());
    if numeric {
        (Some(head), tail)
    } else {
        (None, "")
    }
}

/// A text field (Carbon "text input" at XS): optional label above, an
/// inset [`color::FIELD`] box with a strong border, an optional unit inside
/// on the right, and helper or error text below.
#[derive(Debug, Clone, Copy)]
pub struct Field<'a> {
    /// The text edit's id (default: from the position), for callers that
    /// keep its focus or caret.
    pub id: Option<Id>,
    pub label: Option<&'a str>,
    pub unit: Option<&'a str>,
    pub helper: Option<&'a str>,
    pub error: Option<&'a str>,
    pub placeholder: Option<&'a str>,
    pub width: Option<f32>,
    pub enabled: bool,
    /// Draw in this state regardless of the pointer (the specimen).
    pub preview: Option<State>,
    /// A number in a table or grid column: right-aligned, so the column
    /// lines up (the numeric-column rule).
    pub numeric: bool,
}

impl Default for Field<'_> {
    fn default() -> Self {
        Field {
            id: None,
            label: None,
            unit: None,
            helper: None,
            error: None,
            placeholder: None,
            width: None,
            enabled: true,
            preview: None,
            numeric: false,
        }
    }
}

impl<'a> Field<'a> {
    /// Right-align the number (a table or grid cell).
    pub fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }

    pub fn new(label: &'a str) -> Self {
        Field {
            label: Some(label),
            ..Field::default()
        }
    }

    /// No label row (an inspector row supplies it).
    pub fn bare() -> Self {
        Field::default()
    }

    pub fn id(self, id: Id) -> Self {
        Field {
            id: Some(id),
            ..self
        }
    }

    pub fn unit(self, unit: &'a str) -> Self {
        Field {
            unit: Some(unit),
            ..self
        }
    }

    pub fn helper(self, helper: &'a str) -> Self {
        Field {
            helper: Some(helper),
            ..self
        }
    }

    pub fn error(self, error: Option<&'a str>) -> Self {
        Field { error, ..self }
    }

    pub fn placeholder(self, p: &'a str) -> Self {
        Field {
            placeholder: Some(p),
            ..self
        }
    }

    pub fn width(self, w: f32) -> Self {
        Field {
            width: Some(w),
            ..self
        }
    }

    pub fn enabled(self, enabled: bool) -> Self {
        Field { enabled, ..self }
    }

    pub fn preview(self, state: State) -> Self {
        Field {
            preview: Some(state),
            enabled: state != State::Disabled,
            ..self
        }
    }

    /// Draw the field; the response is the text edit's.
    pub fn show(self, ui: &mut Ui, value: &mut String) -> Response {
        let w = self.width.unwrap_or_else(|| ui.available_width());
        let r = ui
            .vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::S02;
                if let Some(l) = self.label {
                    let c = if self.enabled {
                        color::TEXT_SECONDARY
                    } else {
                        color::TEXT_DISABLED
                    };
                    ui.label(font::LABEL.rich(l).color(c));
                }
                let r = self.field_box(ui, w, value);
                if let Some(e) = self.error {
                    ui.label(
                        font::HELPER
                            .rich(format!("{}  {e}", Icon::Warning.glyph()))
                            .color(super::surface::level_of(ui).error_text()),
                    );
                } else if let Some(h) = self.helper {
                    ui.label(font::HELPER.rich(h).color(color::TEXT_HELPER));
                }
                r
            })
            .inner;
        if let Some(l) = self.label {
            r.widget_info(|| WidgetInfo::labeled(Role::TextInput, self.enabled, l));
        }
        r
    }

    fn field_box(&self, ui: &mut Ui, w: f32, value: &mut String) -> Response {
        let (rect, _) = ui.allocate_exact_size(vec2(w, size::CONTROL_XS), Sense::hover());
        let bg = ui.painter().add(Shape::Noop);
        let unit = self.unit.map(|u| galley(ui, u, &font::LABEL));
        let unit_w = unit.as_ref().map_or(0.0, |g| g.size().x + space::S03);
        let edit_rect =
            Rect::from_min_max(rect.min, egui::pos2(rect.right() - unit_w, rect.bottom()));
        let mut edit = egui::TextEdit::singleline(value)
            .frame(egui::Frame::new().inner_margin(Margin::symmetric(space::m(space::S03), 0)))
            .font(font::BODY.font_id())
            .align(egui::Align2::LEFT_CENTER)
            .min_size(edit_rect.size())
            .desired_width(edit_rect.width());
        if self.numeric {
            edit = edit.align(egui::Align2::RIGHT_CENTER);
        }
        if let Some(id) = self.id {
            edit = edit.id(id);
        }
        if let Some(p) = self.placeholder {
            edit = edit.hint_text(font::BODY.rich(p));
        }
        if !self.enabled {
            edit = edit.text_color(color::TEXT_DISABLED);
        }
        let r = ui.put(edit_rect, |ui: &mut Ui| {
            // egui paints a hint in the weak text colour, whatever its own.
            ui.visuals_mut().weak_text_color = Some(color::TEXT_PLACEHOLDER);
            ui.add_enabled(self.enabled, edit)
        });
        let state = self.preview.unwrap_or_else(|| State::of(&r, false));
        // The fill step of the level the field sits on (a raised level's is
        // lighter, so the unit inside stays readable).
        let (rest, hover) = super::surface::level_of(ui).field();
        let (fill, edge, width) = if !self.enabled {
            (rest, color::TRANSPARENT, stroke::BORDER)
        } else if state == State::Focus || r.has_focus() {
            (rest, color::FOCUS, stroke::FOCUS)
        } else if self.error.is_some() || state == State::Error {
            (rest, color::SUPPORT_ERROR, stroke::FOCUS)
        } else if matches!(state, State::Hover | State::Active) {
            (hover, color::TRANSPARENT, stroke::BORDER)
        } else {
            (rest, color::TRANSPARENT, stroke::BORDER)
        };
        ui.painter().set(
            bg,
            Shape::Vec(vec![
                Shape::rect_filled(rect, radius::CONTROL, fill),
                Shape::rect_stroke(
                    rect,
                    radius::CONTROL,
                    egui::Stroke::new(width, edge),
                    StrokeKind::Inside,
                ),
            ]),
        );
        if let Some(g) = unit {
            ui.painter().galley(
                egui::pos2(
                    rect.right() - space::S03 - g.size().x,
                    rect.center().y - g.size().y / 2.0,
                ),
                g,
                color::TEXT_HELPER,
            );
        }
        r
    }
}

/// The text inset of a plain [`egui::TextEdit`] ([`text_edit`]).
pub const TEXT_EDIT_MARGIN: Margin = Margin::symmetric(space::m(space::S02), space::m(space::S01));

/// A plain egui text field: a [`TEXT_EDIT_MARGIN`] inset around a text area
/// `text_width` wide (`f32::INFINITY` fills the row), as tall as its text
/// rows unless the edit sets a `min_size`.  egui's theme would pad it like a
/// button and hold it at `interact_size` height.
pub fn text_edit(ui: &mut Ui, edit: egui::TextEdit<'_>, text_width: f32) -> Response {
    text_edit_output(ui, edit, text_width).response.response
}

/// [`text_edit`], returning egui's whole output (cursor and galley).
pub fn text_edit_output(
    ui: &mut Ui,
    edit: egui::TextEdit<'_>,
    text_width: f32,
) -> egui::text_edit::TextEditOutput {
    let floor = ui.spacing().interact_size.y;
    ui.spacing_mut().interact_size.y = 0.0;
    let out = edit
        .margin(TEXT_EDIT_MARGIN)
        .desired_width(text_width + TEXT_EDIT_MARGIN.sum().x)
        .show(ui);
    ui.spacing_mut().interact_size.y = floor;
    out
}

/// A select (Carbon "dropdown" at XS): egui's combo box with the field look,
/// a caret-down icon from the icon font at [`size::INDICATOR`], and the
/// selected text truncated, so a narrow select never clips its label.
pub fn select<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    width: f32,
    current: &mut T,
    options: &[(T, &str)],
) -> Response {
    let selected = options
        .iter()
        .find(|(v, _)| v == current)
        .map_or("—", |(_, l)| *l)
        .to_owned();
    let mut picked = None;
    let r = crate::ui::components::combo(
        ui,
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .truncate()
            .selected_text(font::BODY.rich(selected.clone())),
        |ui| {
            for (v, l) in options {
                if ui.selectable_label(v == current, *l).clicked() {
                    picked = Some(v.clone());
                }
            }
        },
    )
    .response;
    if let Some(v) = picked {
        *current = v;
    }
    r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, &selected));
    r
}

/// Every combo box (a select): the button takes the field's look of its
/// level (a sunken fill, so the edge-light pass gives it the inset shadow),
/// the icon font's caret, `BODY` text; the list is a popover.
pub fn combo<R>(
    ui: &mut Ui,
    combo: egui::ComboBox,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    ui.scope(|ui| {
        let (rest, hover) = super::surface::level_of(ui).field();
        let w = &mut ui.visuals_mut().widgets;
        w.inactive.weak_bg_fill = rest;
        for s in [&mut w.hovered, &mut w.active, &mut w.open] {
            s.weak_bg_fill = hover;
        }
        combo.icon(caret_icon).show_ui(ui, add)
    })
    .inner
}

/// The disclosure caret of a collapsing header (egui's default is a filled
/// triangle): the icon font's caret, right when closed and down when open,
/// in the header's text colour.  For `CollapsingHeader::icon`.
pub fn disclosure_icon(ui: &mut Ui, openness: f32, r: &Response) {
    let icon = if openness > 0.5 {
        Icon::CaretDown
    } else {
        Icon::CaretRight
    };
    ui.painter().text(
        r.rect.center(),
        Align2::CENTER_CENTER,
        icon.glyph(),
        font::icon(size::INDICATOR),
        ui.style().interact(r).fg_stroke.color,
    );
}

/// The select chevron: the icon font's caret at [`size::INDICATOR`] in the
/// state's text colour (egui's default triangle is drawn at 70 % of
/// `icon_width`, too heavy beside 14 px text).
pub fn caret_icon(ui: &Ui, rect: Rect, visuals: &egui::style::WidgetVisuals, _open: bool) {
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        Icon::CaretDown.glyph(),
        font::icon(size::INDICATOR),
        visuals.fg_stroke.color,
    );
}

/// The "no effect in the current configuration" state: the control is shown
/// (so it can be found) but disabled, with a helper line saying why.  Use it
/// instead of hiding an input that another setting makes irrelevant.
pub fn no_effect<R>(ui: &mut Ui, reason: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = ui.add_enabled_ui(false, add);
    ui.label(
        font::HELPER
            .rich(format!("{}  No effect: {reason}", Icon::Info.glyph()))
            .color(color::TEXT_HELPER),
    );
    r.response.on_disabled_hover_text(reason);
    r.inner
}

/// An empty state: an icon, a `HEADING_01` headline, one line of body text
/// and an optional primary action, centred in the available width.
pub fn empty_state(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    body: &str,
    action: Option<&str>,
) -> Option<Response> {
    ui.vertical_centered(|ui| {
        ui.add_space(space::S06);
        ui.label(
            RichText::new(icon.glyph())
                .font(font::icon(size::CONTROL_SM))
                .color(color::ICON_SECONDARY),
        );
        ui.add_space(space::S03);
        ui.label(font::HEADING_01.rich(title).color(color::TEXT_PRIMARY));
        ui.label(font::BODY.rich(body).color(color::TEXT_HELPER));
        action.map(|a| {
            ui.add_space(space::S04);
            button(ui, ButtonKind::Primary, ControlSize::Xs, None, a)
        })
    })
    .inner
}

/// A status-bar item: an optional icon and `LABEL` text in a role colour.
pub fn status_item(ui: &mut Ui, icon: Option<Icon>, text: &str, c: Color32) -> Response {
    let label = match icon {
        Some(i) => format!("{}  {text}", i.glyph()),
        None => text.to_owned(),
    };
    let r = ui.label(font::LABEL.rich(label).color(c));
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    r
}

/// A clickable status-bar item (it leads somewhere: the issues list, the
/// run's next step): [`status_item`]'s look, XS tall, with a ghost hover.
pub fn status_button(ui: &mut Ui, icon: Option<Icon>, text: &str, c: Color32) -> Response {
    let label = match icon {
        Some(i) => format!("{}  {text}", i.glyph()),
        None => text.to_owned(),
    };
    let g = galley(ui, &label, &font::LABEL);
    let (rect, r) = ui.allocate_exact_size(
        vec2(g.size().x + 2.0 * space::S02, size::CONTROL_XS),
        Sense::click(),
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    if ui.is_rect_visible(rect) {
        let state = State::of(&r, false);
        let look = button_look(ButtonKind::Ghost, state, super::surface::level_of(ui));
        ui.painter().rect_filled(rect, radius::CONTROL, look.fill);
        ui.painter().galley(
            egui::pos2(rect.left() + space::S02, rect.center().y - g.size().y / 2.0),
            g,
            c,
        );
        focus_ring(ui, &r, rect, radius::CONTROL);
    }
    r
}

/// A list / tree row: XS tall, full width, hover [`color::LAYER_HOVER_01`],
/// selected [`color::HIGHLIGHT`]; `depth` levels of indentation, each with a
/// [`color::BORDER_SUBTLE_01`] guide.  Returns the row's response.
pub fn list_row(
    ui: &mut Ui,
    id: Id,
    depth: usize,
    icon: Option<Icon>,
    label: &str,
    detail: Option<&str>,
    selected: bool,
) -> Response {
    ListRow {
        depth,
        icon,
        detail,
        selected,
        ..ListRow::new(label)
    }
    .show(ui, id, |_| {})
    .response
}

/// The full form of [`list_row`] (the outline): a disclosure caret, an icon
/// in its own colour or a cell for a custom glyph, an accessible label that
/// differs from the text, drag to reorder, and trailing row actions.
#[derive(Debug, Clone, Copy)]
pub struct ListRow<'a> {
    pub depth: usize,
    /// A disclosure caret (`Some(open)`): the row heads a section.
    pub caret: Option<bool>,
    pub icon: Option<Icon>,
    /// The icon's colour (a status icon); default: the label's.
    pub icon_color: Option<Color32>,
    /// Reserve the icon cell for a glyph the caller paints
    /// ([`ListRowResponse::glyph`]).
    pub glyph: bool,
    pub label: &'a str,
    pub detail: Option<&'a str>,
    pub selected: bool,
    /// What tests and screen readers find the row by (default: `label`).
    pub accessible: Option<&'a str>,
    /// The row can be dragged (reordering).
    pub draggable: bool,
}

/// What [`ListRow::show`] returns.
pub struct ListRowResponse {
    pub response: Response,
    /// The icon cell, for a custom glyph.
    pub glyph: Rect,
}

impl<'a> ListRow<'a> {
    pub fn new(label: &'a str) -> Self {
        ListRow {
            depth: 0,
            caret: None,
            icon: None,
            icon_color: None,
            glyph: false,
            label,
            detail: None,
            selected: false,
            accessible: None,
            draggable: false,
        }
    }

    /// Draw the row; `trailing` adds its actions right to left (XS icon
    /// buttons, markers), on top of the row so they take their own clicks.
    pub fn show(self, ui: &mut Ui, id: Id, trailing: impl FnOnce(&mut Ui)) -> ListRowResponse {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(w, size::CONTROL_XS), Sense::hover());
        let sense = if self.draggable {
            Sense::click_and_drag()
        } else {
            Sense::click()
        };
        let r = ui.interact(rect, id, sense);
        let a11y = self.accessible.unwrap_or(self.label);
        let selected = self.selected;
        r.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, a11y));
        let bg = ui.painter().add(Shape::Noop);
        // The trailing actions, right to left inside the row.
        let mut tail = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink2(vec2(space::S02, 0.0)))
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        tail.spacing_mut().item_spacing.x = space::S01;
        trailing(&mut tail);
        let tail_left = if tail.min_rect().width() > 0.0 {
            tail.min_rect().left() - space::S02
        } else {
            rect.right() - space::S02
        };
        let fill = if self.selected {
            color::HIGHLIGHT
        } else if r.hovered() {
            color::LAYER_HOVER_01
        } else {
            color::TRANSPARENT
        };
        ui.painter()
            .set(bg, Shape::rect_filled(rect, radius::CONTROL, fill));
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let indent = space::S05;
        let x0 = rect.left() + space::S02;
        for d in 0..self.depth {
            let x = x0 + indent * d as f32 + size::ICON / 2.0;
            p.vline(x, rect.y_range(), stroke::border(color::BORDER_SUBTLE_01));
        }
        let mut x = x0 + indent * self.depth as f32;
        let tc = if self.selected {
            color::TEXT_PRIMARY
        } else {
            color::TEXT_SECONDARY
        };
        if let Some(open) = self.caret {
            let caret = if open {
                Icon::CaretDown
            } else {
                Icon::CaretRight
            };
            p.text(
                egui::pos2(x + size::ICON / 2.0, rect.center().y),
                Align2::CENTER_CENTER,
                caret.glyph(),
                font::icon(size::INDICATOR),
                color::ICON_SECONDARY,
            );
            x += indent;
        }
        let glyph = Rect::from_center_size(
            egui::pos2(x + size::ICON / 2.0, rect.center().y),
            Vec2::splat(size::INDICATOR),
        );
        if let Some(i) = self.icon {
            p.text(
                glyph.center(),
                Align2::CENTER_CENTER,
                i.glyph(),
                font::icon(size::ICON),
                self.icon_color.unwrap_or(tc),
            );
        }
        if self.icon.is_some() || self.glyph {
            x += size::ICON + space::S03;
        }
        let room = (tail_left - x).max(0.0);
        let text_style = if self.caret.is_some() {
            &font::HEADING_01
        } else {
            &font::BODY
        };
        let g = truncated(ui, self.label, text_style, room);
        let gw = g.size().x;
        let label_color = if self.caret.is_some() {
            color::TEXT_PRIMARY
        } else {
            tc
        };
        p.galley(
            egui::pos2(x, rect.center().y - g.size().y / 2.0),
            g,
            label_color,
        );
        if let Some(d) = self.detail {
            let dx = x + gw + space::S03;
            let g = truncated(ui, d, &font::LABEL, (tail_left - dx).max(0.0));
            p.galley(
                egui::pos2(dx, rect.center().y - g.size().y / 2.0),
                g,
                color::TEXT_HELPER,
            );
        }
        focus_ring(ui, &r, rect, radius::CONTROL);
        ListRowResponse { response: r, glyph }
    }
}

/// `text` in `style`, cut with an ellipsis at `width`.
fn truncated(
    ui: &Ui,
    text: &str,
    style: &font::TypeStyle,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job =
        egui::text::LayoutJob::simple_singleline(text.to_owned(), style.font_id(), color::UNSET);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.fonts_mut(|f| f.layout_job(job))
}

/// A row of a tree that only explains (an empty section's hint): `LABEL`
/// in `TEXT_HELPER` at `depth`, beside the indentation guides.
pub fn list_hint(ui: &mut Ui, depth: usize, text: &str) -> Response {
    let w = ui.available_width();
    let (rect, r) = ui.allocate_exact_size(vec2(w, size::CONTROL_XS), Sense::hover());
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let indent = space::S05;
    let x0 = rect.left() + space::S02;
    for d in 0..depth {
        let x = x0 + indent * d as f32 + size::ICON / 2.0;
        p.vline(x, rect.y_range(), stroke::border(color::BORDER_SUBTLE_01));
    }
    let x = x0 + indent * depth as f32;
    let g = truncated(ui, text, &font::LABEL, (rect.right() - x).max(0.0));
    p.galley(
        egui::pos2(x, rect.center().y - g.size().y / 2.0),
        g,
        color::TEXT_HELPER,
    );
    r.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    r
}
