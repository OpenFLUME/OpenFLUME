//! Result overlays of the canvas: the colour quantity chips with the inline
//! legend and its colour-range editor (§2.11).  The time control (§2.12) lives in the
//! results dock (`ui::results::time_control`), and the inspect panel of §2.13
//! became the inspector's Results section.  All state lives in the store
//! (`results()`).

use egui::{Area, Frame, Id, Order, Rect, Ui, vec2};

use crate::state::channels::ChannelField;
use crate::state::color_data::{
    ColorBy, ColorData, ColorQuantity, DataMode, Ramp, color_by_groups, commit_legend_bound,
    composition_color_options, move_slider_edge, nudge_slider_edge, primary_color_fields,
    ramp_color_at, ramp_end_colors, slider_fraction, slider_value_from_fraction,
};
use crate::state::format::{format_sig, resolve_scale};
use crate::state::store::Store;
use crate::state::units::convert_to_si;
use crate::ui::components as c;
use crate::ui::icons::{Icon, icon_toggle, relabel};
use crate::ui::theme;
use crate::ui::tokens::colormap::rgb;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// The short chip label of a colour quantity ("ΔP" for the pressure drop).
fn chip_label(field: ChannelField) -> &'static str {
    match field {
        ChannelField::DP => "ΔP",
        f => crate::state::channels::channel_field_info(f.as_str()).map_or("—", |i| i.label),
    }
}

/// The picker label of a colour quantity: the chip label of a field, the
/// field and component of a composition ("Mass fraction (he)").
fn quantity_label(q: &ColorQuantity) -> String {
    match q.plain_field() {
        Some(f) => chip_label(f).to_string(),
        None => q.label(),
    }
}

/// The "Color by" group of the composition quantities.
const COMPOSITION_GROUP: &str = "Composition";

/// Gradient bar of the legend: full, and the short form for a tight header.
const BAR_FULL: f32 = 130.0;
const BAR_SHORT: f32 = 56.0;
/// Width of the "More" picker, full and abbreviated ("+").
const MORE_FULL: f32 = 86.0;
const MORE_SHORT: f32 = 58.0;
/// Width of the one-picker form ("Colour: Pressure ▾"), and the narrowest
/// it gets.
const PICKER_W: f32 = 150.0;
const PICKER_MIN: f32 = 90.0;
/// The shortest gradient bar.
const BAR_MIN: f32 = 24.0;
/// The most the strip's width estimate is corrected by (see `slack_id`).
const SLACK_MAX: f32 = 64.0;

/// The colour quantity controls.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Controls {
    /// The chips and "More ▾".
    Chips,
    /// The chips and an abbreviated "+ ▾".
    ChipsShortMore,
    /// One "Colour: … ▾" picker.
    Picker,
}

/// How the colour controls sit in the canvas header: on its first row
/// beside Fluid, Mode and the next step, or on a second row of their own.
/// The legend is always in the header, never over the canvas.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct HeaderFit {
    controls: Controls,
    /// The legend's bar width (`None`: no legend to show).
    bar: Option<f32>,
    /// 1 or 2.
    pub rows: u8,
    width: f32,
    /// Width of the one-picker form.
    picker: f32,
    /// Too narrow for any gradient: the legend keeps only its range toggle.
    toggle_only: bool,
}

/// The rows the canvas header needs for its colour controls, remembered
/// from the previous frame (the header is laid out before the controls).
pub(super) fn header_rows(ui: &Ui, group_tab: Option<&str>) -> u8 {
    ui.data(|d| d.get_temp::<u8>(rows_id(group_tab)).unwrap_or(1))
}

fn rows_id(group_tab: Option<&str>) -> Id {
    Id::unique(("canvas-header-rows", group_tab))
}

/// The first arrangement that fits, trying the roomiest first: chips and the
/// full legend, a shorter gradient, an abbreviated "More", one picker; on the
/// header's first row if it fits there, else on a second row.
fn fit(row1: f32, row2: f32, chips_w: f32, legend_w: Option<(f32, f32)>) -> HeaderFit {
    let controls_w = |c: Controls| match c {
        Controls::Chips => chips_w + MORE_FULL,
        Controls::ChipsShortMore => chips_w + MORE_SHORT,
        Controls::Picker => PICKER_W,
    };
    let options: Vec<(Controls, Option<f32>, f32)> = match legend_w {
        Some((full, short)) => vec![
            (Controls::Chips, Some(BAR_FULL), full),
            (Controls::Chips, Some(BAR_SHORT), short),
            (Controls::ChipsShortMore, Some(BAR_SHORT), short),
            (Controls::Picker, Some(BAR_FULL), full),
            (Controls::Picker, Some(BAR_SHORT), short),
        ],
        None => vec![
            (Controls::Chips, None, 0.0),
            (Controls::ChipsShortMore, None, 0.0),
            (Controls::Picker, None, 0.0),
        ],
    };
    for (rows, avail) in [(1u8, row1), (2, row2)] {
        for &(controls, bar, lw) in &options {
            let width = controls_w(controls) + lw;
            if width <= avail {
                return HeaderFit {
                    controls,
                    bar,
                    rows,
                    width,
                    picker: PICKER_W,
                    toggle_only: false,
                };
            }
        }
    }
    // A very narrow canvas: a narrower picker, then a shorter gradient.
    let short = legend_w.map(|(_, short)| short);
    let picker = (row2 - short.unwrap_or(0.0)).clamp(PICKER_MIN, PICKER_W);
    let bar = short.map(|lw| (BAR_SHORT - (picker + lw - row2).max(0.0)).max(BAR_MIN));
    let legend = match (short, bar) {
        (Some(lw), Some(b)) => lw - BAR_SHORT + b,
        _ => 0.0,
    };
    if short.is_some() && picker + legend > row2 {
        // Narrower still: the picker and the range toggle (the range editor
        // shows the numbers).
        let toggle = size::CONTROL_XS + space::S03;
        let picker = (row2 - toggle).clamp(PICKER_MIN / 2.0, PICKER_W);
        return HeaderFit {
            controls: Controls::Picker,
            bar,
            rows: 2,
            width: picker + toggle,
            picker,
            toggle_only: true,
        };
    }
    HeaderFit {
        controls: Controls::Picker,
        bar,
        rows: 2,
        width: picker + legend,
        picker,
        toggle_only: false,
    }
}

/// The colour controls of the canvas header: the chips Pressure ·
/// Temperature · Mass flow · ΔP (+ Quality for a two-phase result) and
/// More ▾ for every other quantity (and None), with the legend inline and its
/// range editor behind ⇔.  When the header's first row is too short they
/// compress (a shorter gradient, an abbreviated More, one picker) and then
/// move to a second header row: the legend never floats over the canvas.  A
/// click is the user's choice, which Run then keeps for the session.
/// `used_right` is where the header's own content (Fluid, Mode, next step)
/// ends.
pub fn color_panel(
    ui: &mut Ui,
    store: &mut Store,
    color: Option<&ColorData>,
    header: Rect,
    used_right: f32,
    group_tab: Option<&str>,
) {
    let ranges_id = Id::unique(("canvas-colour-ranges", group_tab));
    let current = store.results().color_by.clone();
    let primary = primary_color_fields(store.results().result.as_deref());
    let composition = composition_color_options(store.results().result.as_deref());
    let font = font::BODY.font_id();
    let small = font::LABEL.font_id();
    // A chip is its text and the XS padding on both sides; then the
    // "Color" label and the strip's gaps.
    let chip_pad = 2.0 * c::ControlSize::Xs.padding_x();
    let chips_w: f32 = ui.fonts_mut(|f| {
        primary
            .iter()
            .map(|p| {
                f.layout_no_wrap(
                    chip_label(*p).to_string(),
                    font.clone(),
                    color::TEXT_PRIMARY,
                )
                .size()
                .x + chip_pad
            })
            .sum::<f32>()
    }) + space::S08
        + space::S03;
    // The widths above are estimates; when the laid-out strip overran them
    // the overrun is remembered and added, so the fit converges on the real
    // width whatever the type and padding tokens are.
    let slack_id = Id::unique(("canvas-header-slack", group_tab));
    let slack = ui.data(|d| d.get_temp::<f32>(slack_id).unwrap_or(0.0));
    let has_legend = color.is_some_and(|c| c.has_data);
    let legend_w = color.filter(|_| has_legend).map(|cd| {
        let texts = legend_texts(store, cd);
        let text_w: f32 = ui.fonts_mut(|f| {
            texts
                .iter()
                .map(|t| {
                    f.layout_no_wrap(t.clone(), small.clone(), color::TEXT_PRIMARY)
                        .size()
                        .x
                        + space::S02
                })
                .sum()
        });
        // the texts, the ⇔ toggle, the gaps around the bar, and what the
        // estimate missed last frame (see `slack_id` below)
        let rest = space::S03 + text_w + size::CONTROL_XS + space::S03 + slack;
        (rest + BAR_FULL, rest + BAR_SHORT)
    });
    let row1 = header.right() - space::S03 - used_right - space::S04;
    let row2 = header.width() - 2.0 * space::S03;
    let plan = fit(row1, row2, chips_w, legend_w);
    let row_h = super::header::HEADER_HEIGHT;
    let top = header.top() + row_h * f32::from(plan.rows - 1);
    let strip = Rect::from_min_max(
        egui::pos2(
            (header.right() - space::S03 - plan.width).max(header.left() + space::S03),
            top,
        ),
        egui::pos2(header.right() - space::S03, top + row_h),
    );
    let prev_rows = header_rows(ui, group_tab);
    if prev_rows != plan.rows {
        ui.data_mut(|d| d.insert_temp(rows_id(group_tab), plan.rows));
        ui.ctx()
            .request_discard("the canvas header changed its row count");
    }
    let mut chosen: Option<ColorBy> = None;
    let mut show_ranges = ui.data(|d| d.get_temp::<bool>(ranges_id).unwrap_or(false));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(strip);
    child.spacing_mut().item_spacing = vec2(space::S02, space::S02);
    match plan.controls {
        Controls::Picker => compact_picker(
            &mut child,
            current.as_ref(),
            &primary,
            &composition,
            group_tab,
            plan.picker,
            &mut chosen,
        ),
        Controls::Chips | Controls::ChipsShortMore => chips(
            &mut child,
            current.as_ref(),
            &primary,
            &composition,
            group_tab,
            plan.controls == Controls::ChipsShortMore,
            &mut chosen,
        ),
    }
    if let (Some(cd), Some(bar)) = (color, plan.bar) {
        child.add_space(space::S03);
        legend_row(
            &mut child,
            store,
            cd,
            bar,
            plan.toggle_only,
            &mut show_ranges,
        );
    }
    let over = child.min_rect().right() - strip.right();
    // The narrowest plan has nothing left to give: no more estimates.
    if over > 0.5 && !plan.toggle_only && slack < SLACK_MAX {
        ui.data_mut(|d| d.insert_temp(slack_id, slack + over.ceil()));
        ui.ctx()
            .request_discard("the canvas header's color strip overran its estimate");
    }
    // The range editor is a popover the user opened with ⇔.
    if show_ranges && let Some(cd) = color {
        Area::new(Id::unique(("canvas-colour-legend", group_tab)))
            .order(Order::Foreground)
            .fixed_pos(egui::pos2(
                header.right() - space::S03,
                strip.bottom() + space::S02,
            ))
            .pivot(egui::Align2::RIGHT_TOP)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ranges(ui, store, cd);
                });
            });
    }
    ui.data_mut(|d| d.insert_temp(ranges_id, show_ranges));
    if let Some(c) = chosen {
        store.choose_color_by(c);
    }
}

/// The legend's texts: (initial-values tag,) minimum, maximum, unit.
fn legend_texts(store: &Store, cd: &ColorData) -> Vec<String> {
    let units = &store.prefs.units;
    let sig = store.prefs.sig_figs;
    let scale = resolve_scale(
        &[cd.domain.0, cd.domain.1],
        cd.unit_kind,
        Some(units.get(cd.unit_kind)),
    );
    let mut out = Vec::with_capacity(4);
    if cd.data_mode == DataMode::Initial {
        out.push(INITIAL_TAG.to_string());
    }
    out.push(format_sig(scale.convert(cd.domain.0), sig));
    out.push(format_sig(scale.convert(cd.domain.1), sig));
    if scale.unit_label() != "-" {
        out.push(scale.unit_label().to_string());
    }
    out
}

/// The legend's tag while it shows initial values (before any run).
const INITIAL_TAG: &str = "initial";

/// Every colour quantity, grouped by element kind, then the result's
/// composition quantities under "Composition".
fn more_list(
    ui: &mut Ui,
    current: Option<&ColorQuantity>,
    composition: &[ColorQuantity],
    chosen: &mut Option<ColorBy>,
) {
    if ui.selectable_label(current.is_none(), "None").clicked() {
        *chosen = Some(None);
    }
    let current_field = current.and_then(ColorQuantity::plain_field);
    for (label, options) in color_by_groups() {
        ui.label(theme::text(&font::LABEL, label, color::TEXT_HELPER));
        for o in options {
            if ui
                .selectable_label(current_field == Some(o.field), o.label)
                .clicked()
            {
                *chosen = Some(Some(o.field.into()));
            }
        }
    }
    if !composition.is_empty() {
        ui.label(theme::text(
            &font::LABEL,
            COMPOSITION_GROUP,
            color::TEXT_HELPER,
        ));
        for q in composition {
            if ui.selectable_label(current == Some(q), q.label()).clicked() {
                *chosen = Some(Some(q.clone()));
            }
        }
    }
}

fn chips(
    ui: &mut Ui,
    current: Option<&ColorQuantity>,
    primary: &[ChannelField],
    composition: &[ColorQuantity],
    group_tab: Option<&str>,
    short_more: bool,
    chosen: &mut Option<ColorBy>,
) {
    ui.label(theme::text(&font::LABEL, "Color", color::TEXT_HELPER));
    let labels: Vec<String> = primary
        .iter()
        .map(|f| format!("Color by {}", chip_label(*f)))
        .collect();
    let options: Vec<(Option<ChannelField>, &str, &str)> = primary
        .iter()
        .zip(&labels)
        .map(|(f, l)| (Some(*f), chip_label(*f), l.as_str()))
        .collect();
    // A composition quantity is no chip: none is selected.
    let mut pick = current.and_then(ColorQuantity::plain_field);
    ui.push_id(("color-by-chips", group_tab), |ui| {
        if c::segmented_labelled(ui, &mut pick, &options).is_some() {
            *chosen = Some(pick.map(ColorQuantity::from));
        }
    });
    let other = current.filter(|q| q.plain_field().is_none_or(|f| !primary.contains(&f)));
    let more = match (other, short_more) {
        (Some(q), _) => quantity_label(q),
        (None, false) => "More".to_string(),
        (None, true) => "+".to_string(),
    };
    let (r, _) = ui
        .push_id(("color-by-more", group_tab), |ui| {
            egui::containers::menu::MenuButton::from_button(c::select_button(&more)).ui(ui, |ui| {
                // The list outgrows a short window: it scrolls, as the
                // other long menus do.
                egui::ScrollArea::vertical()
                    .max_height(size::MENU_MAX_HEIGHT)
                    .show(ui, |ui| more_list(ui, current, composition, chosen))
            })
        })
        .inner;
    // Named as the chips are: "Color by …" and selected while it holds a
    // quantity of its list, "More color quantities" otherwise.
    match other {
        Some(q) => relabel(
            &r,
            egui::Role::ComboBox,
            &format!("Color by {}", quantity_label(q)),
            Some(true),
        ),
        None => relabel(&r, egui::Role::ComboBox, MORE_LABEL, None),
    }
}

/// The accessible name of the More menu while it holds no quantity.
const MORE_LABEL: &str = "More color quantities";

/// The narrow-canvas form: one picker with the chips' quantities first.
fn compact_picker(
    ui: &mut Ui,
    current: Option<&ColorQuantity>,
    primary: &[ChannelField],
    composition: &[ColorQuantity],
    group_tab: Option<&str>,
    width: f32,
    chosen: &mut Option<ColorBy>,
) {
    let text = current.map_or_else(|| "None".to_string(), quantity_label);
    let r = crate::ui::components::combo(
        ui,
        egui::ComboBox::from_id_salt(("color-by-compact", group_tab))
            .selected_text(if width < PICKER_W {
                text.to_string()
            } else {
                format!("Color: {text}")
            })
            .width(width - space::S03)
            .truncate()
            .icon(c::caret_icon),
        |ui| {
            for f in primary {
                let on = current.and_then(ColorQuantity::plain_field) == Some(*f);
                let r = ui.selectable_label(on, chip_label(*f));
                relabel(
                    &r,
                    egui::Role::Button,
                    &format!("Color by {}", chip_label(*f)),
                    Some(on),
                );
                if r.clicked() {
                    *chosen = Some(Some((*f).into()));
                }
            }
            ui.separator();
            more_list(ui, current, composition, chosen);
        },
    )
    .response;
    relabel(&r, egui::Role::ComboBox, "Color quantity", None);
}

/// The inline legend: min, the gradient bar (`bar` px), max, unit, and the
/// ⇔ toggle of the range editor (a click on the bar opens it too); before a
/// run an "initial" tag says the colours are the initial values.  A pinned
/// range shows its readout in the accent colour.
fn legend_row(
    ui: &mut Ui,
    store: &Store,
    cd: &ColorData,
    bar: f32,
    toggle_only: bool,
    show_ranges: &mut bool,
) {
    if !cd.has_data {
        return;
    }
    if toggle_only {
        if icon_toggle(
            ui,
            Icon::Axes,
            *show_ranges,
            "Color range: pin the legend minimum and maximum",
        )
        .clicked()
        {
            *show_ranges = !*show_ranges;
        }
        return;
    }
    ui.spacing_mut().item_spacing.x = space::S02;
    let mut texts = legend_texts(store, cd).into_iter();
    if cd.data_mode == DataMode::Initial {
        let tag = texts.next().unwrap_or_default();
        ui.label(theme::text(&font::LABEL, tag, color::SUPPORT_WARNING))
            .on_hover_text("Showing initial values. Run the model to color by results.");
    }
    let readout = if cd.domain_is_override {
        color::LINK_PRIMARY
    } else {
        color::TEXT_PRIMARY
    };
    let lo = texts.next().unwrap_or_default();
    let hi = texts.next().unwrap_or_default();
    ui.label(theme::text(&font::LABEL, lo, readout));
    let (rect, bar_r) = ui.allocate_exact_size(vec2(bar, space::S03), egui::Sense::click());
    paint_ramp(ui, cd.ramp(), rect);
    if bar_r
        .on_hover_text(if cd.domain_is_override {
            "Color range pinned: click to edit"
        } else {
            "Color range: click to pin a minimum and maximum"
        })
        .clicked()
    {
        *show_ranges = !*show_ranges;
    }
    ui.label(theme::text(&font::LABEL, hi, readout));
    if let Some(unit) = texts.next() {
        ui.label(theme::text(&font::LABEL, unit, color::TEXT_HELPER));
    }
    if icon_toggle(
        ui,
        Icon::Axes,
        *show_ranges,
        "Color range: pin the legend minimum and maximum",
    )
    .clicked()
    {
        *show_ranges = !*show_ranges;
    }
}

/// The whole ramp stretched over `rect`.
fn paint_ramp(ui: &Ui, ramp: Ramp, rect: Rect) {
    let n = 48;
    for i in 0..n {
        let x0 = rect.left() + rect.width() * i as f32 / n as f32;
        let x1 = rect.left() + rect.width() * (i + 1) as f32 / n as f32;
        let t = (f64::from(i) + 0.5) / f64::from(n);
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(x0, rect.top()),
                egui::pos2(x1 + stroke::BORDER / 2.0, rect.bottom()),
            ),
            radius::NONE,
            rgb(ramp_color_at(ramp, t)),
        );
    }
}

/// Width of the range editor's track.
const RANGE_TRACK_W: f32 = 210.0;

/// The range editor: the title with its unit and an "auto" link while a range
/// is pinned; one track spanning the whole range of the data now (the natural
/// domain at the displayed time step) with two knobs, the ramp between them and
/// its end colours outside them (what values out there are painted); and the
/// minimum, midpoint and maximum below, the ends editable. The pinned range is
/// SI, per quantity, for the session: it survives time scrubbing and new runs
/// until "auto" clears it.
fn ranges(ui: &mut Ui, store: &mut Store, cd: &ColorData) {
    let field = store.results().color_by.clone();
    let units = &store.prefs.units;
    let unit_id = units.get(cd.unit_kind).to_string();
    let scale = resolve_scale(&[cd.domain.0, cd.domain.1], cd.unit_kind, Some(&unit_id));
    let title = if cd.label.is_empty() {
        format!("{:?}", cd.unit_kind)
    } else {
        cd.label.clone()
    };
    let unit = scale.unit_label();
    let mut next: Option<Option<(f64, f64)>> = None;
    ui.set_width(RANGE_TRACK_W);
    ui.horizontal(|ui| {
        let head = if unit == "-" {
            title.to_uppercase()
        } else {
            format!("{} ({unit})", title.to_uppercase())
        };
        ui.label(theme::text(&font::HEADING_01, head, color::TEXT_PRIMARY));
        if cd.domain_is_override {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.link(font::LABEL.rich("auto"));
                relabel(&r, egui::Role::Link, "auto", None);
                if r.on_hover_text("Reset to automatic range").clicked() {
                    next = Some(None);
                }
            });
        }
    });
    if let Some(dom) = range_track(ui, cd) {
        next = Some(Some(dom));
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = space::S02;
        let bound = |ui: &mut Ui, is_min: bool| {
            let si = if is_min { cd.domain.0 } else { cd.domain.1 };
            let edge = if is_min { "minimum" } else { "maximum" };
            let id = ui.scope_id().with(("legend-bound", is_min));
            let label = if unit == "-" {
                format!("{title} scale {edge}")
            } else {
                format!("{title} scale {edge} ({unit})")
            };
            let typed = bound_field(ui, id, &format_sig(scale.convert(si), 3), &label);
            typed.and_then(|t| {
                let v: f64 = t.trim().parse().ok()?;
                commit_legend_bound(cd.domain, is_min, convert_to_si(cd.unit_kind, v, &unit_id))
            })
        };
        let lo = bound(ui, true);
        let mid = (cd.domain.0 + cd.domain.1) / 2.0;
        let mid_w =
            RANGE_TRACK_W - 2.0 * BOUND_W - 2.0 * space::S02 - 2.0 * ui.spacing().button_padding.x;
        ui.add_sized(
            vec2(mid_w.max(space::S06), size::CONTROL_XS),
            egui::Label::new(theme::text(
                &font::LABEL,
                format_sig(scale.convert(mid), 3),
                color::TEXT_SECONDARY,
            )),
        )
        .on_hover_text("Midpoint of the color range");
        let hi = bound(ui, false);
        if let Some(d) = lo.or(hi) {
            next = Some(Some(d));
        }
    });
    if let Some(n) = next {
        store.set_color_domain_override(field, n);
    }
}

/// One editable end of the range, in display units: commits on Enter or
/// focus loss when the text was edited, reverts on Escape (the contract of
/// `LegendBoundInput`).  Returns the committed text.
fn bound_field(ui: &mut Ui, id: Id, model: &str, label: &str) -> Option<String> {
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
            .align(egui::Align2::CENTER_CENTER)
            .font(font::LABEL.font_id()),
        BOUND_W,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
    let mut out = None;
    if resp.has_focus() && escape {
        buf = model.to_string();
        resp.surrender_focus();
    } else if resp.lost_focus() && buf != model {
        out = Some(buf.clone());
        buf = model.to_string();
    }
    ui.data_mut(|d| d.insert_temp(buf_id, buf));
    resp.on_hover_text(label);
    out
}

/// Width of a range end field.
const BOUND_W: f32 = 58.0;

/// The two-knob track.  Returns the new domain while a knob is dragged or
/// nudged with the arrow keys.
fn range_track(ui: &mut Ui, cd: &ColorData) -> Option<(f64, f64)> {
    let natural = cd.natural_domain;
    let (rect, _) =
        ui.allocate_exact_size(vec2(RANGE_TRACK_W, size::CONTROL_XS), egui::Sense::hover());
    let half_knob = size::INDICATOR / 2.0;
    let track = Rect::from_min_max(
        egui::pos2(rect.left() + half_knob, rect.center().y - space::S02),
        egui::pos2(rect.right() - half_knob, rect.center().y + space::S02),
    );
    let x_of = |v: f64| track.left() + track.width() * slider_fraction(natural, v) as f32;
    let (x_min, x_max) = (x_of(cd.domain.0), x_of(cd.domain.1));
    // Outside the knobs every value is pegged to an end colour: paint it so.
    let (lo_c, hi_c) = ramp_end_colors(cd.ramp());
    let painter = ui.painter();
    painter.rect_filled(
        Rect::from_min_max(track.min, egui::pos2(x_min, track.bottom())),
        radius::NONE,
        rgb(lo_c),
    );
    painter.rect_filled(
        Rect::from_min_max(egui::pos2(x_max, track.top()), track.max),
        radius::NONE,
        rgb(hi_c),
    );
    if x_max > x_min {
        paint_ramp(
            ui,
            cd.ramp(),
            Rect::from_min_max(
                egui::pos2(x_min, track.top()),
                egui::pos2(x_max, track.bottom()),
            ),
        );
    }
    ui.painter().rect_stroke(
        track,
        radius::NONE,
        stroke::border(color::BORDER_SUBTLE_01),
        egui::StrokeKind::Outside,
    );
    // Two knobs that can meet: the one with room to move away is on top
    // (registered last), so a pair parked at either end can still be parted.
    let order: [bool; 2] = if slider_fraction(natural, cd.domain.0) > 0.5 {
        [false, true]
    } else {
        [true, false]
    };
    let mut out = None;
    for is_min in order {
        let x = if is_min { x_min } else { x_max };
        let id = ui.scope_id().with(("legend-knob", is_min));
        let knob = Rect::from_center_size(
            egui::pos2(x, rect.center().y),
            vec2(size::INDICATOR, size::CONTROL_XS),
        );
        let r = ui.interact(knob, id, egui::Sense::click_and_drag());
        let value = if is_min { cd.domain.0 } else { cd.domain.1 };
        let name = if is_min {
            "Scale minimum"
        } else {
            "Scale maximum"
        };
        r.widget_info(|| egui::WidgetInfo::slider(true, value, name));
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            let frac = if track.width() > 0.0 {
                f64::from((p.x - track.left()) / track.width())
            } else {
                0.0
            };
            let v = slider_value_from_fraction(natural, frac);
            out = Some(move_slider_edge(cd.domain, is_min, v));
        }
        if r.has_focus() {
            let dir = ui.input_mut(|i| {
                let up = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp);
                let down = i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown);
                f64::from(i8::from(up) - i8::from(down))
            });
            if dir != 0.0 {
                out = Some(nudge_slider_edge(cd.domain, natural, is_min, dir));
            }
        }
        // egui's slider knob: text-primary with the layer's edge, the
        // focus ring's colour and width while dragged or focused.
        let active = r.dragged() || r.has_focus();
        ui.painter().circle(
            knob.center(),
            size::INDICATOR / 2.0 - stroke::BORDER,
            color::TEXT_PRIMARY,
            if active {
                stroke::focus(color::FOCUS)
            } else {
                stroke::border(color::LAYER_02)
            },
        );
        r.on_hover_text(format!("{name}: drag, or focus and use the arrow keys"));
    }
    out
}
