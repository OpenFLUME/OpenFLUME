//! Result overlays of the canvas: the colour quantity chips with the inline
//! legend and its range sliders (§2.11).  The time control (§2.12) lives in the
//! results dock (`ui::results::time_control`), and the inspect panel of §2.13
//! became the inspector's Results section.  All state lives in the store
//! (`results()`).

use egui::{Area, Color32, Frame, Id, Order, Rect, RichText, Ui, vec2};

use crate::state::channels::ChannelField;
use crate::state::color_data::{
    ColorData, DataMode, color_by_groups, color_for_value, move_slider_edge, primary_color_fields,
    ramp_gradient_stops,
};
use crate::state::format::{format_sig, resolve_scale};
use crate::state::store::Store;
use crate::ui::icons::{Icon, icon_text_button, icon_toggle, relabel};
use crate::ui::theme;

fn rgb(c: crate::state::color_data::Rgb) -> Color32 {
    Color32::from_rgb(c.0, c.1, c.2)
}

/// The short chip label of a colour quantity ("ΔP" for the pressure drop).
fn chip_label(field: ChannelField) -> &'static str {
    match field {
        ChannelField::DP => "ΔP",
        f => crate::state::channels::channel_field_info(f.as_str()).map_or("—", |i| i.label),
    }
}

/// Gradient bar of the legend: full, and the short form for a tight header.
const BAR_FULL: f32 = 130.0;
const BAR_SHORT: f32 = 56.0;
/// Width of the "More" picker, full and abbreviated ("+").
const MORE_FULL: f32 = 86.0;
const MORE_SHORT: f32 = 58.0;
/// Width of the one-picker form ("Colour: Pressure ▾").
const PICKER_W: f32 = 150.0;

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
}

/// The rows the canvas header needs for its colour controls, remembered
/// from the previous frame (the header is laid out before the controls).
pub(super) fn header_rows(ui: &Ui, group_tab: Option<&str>) -> u8 {
    ui.data(|d| d.get_temp::<u8>(rows_id(group_tab)).unwrap_or(1))
}

fn rows_id(group_tab: Option<&str>) -> Id {
    Id::new(("canvas-header-rows", group_tab))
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
                };
            }
        }
    }
    // A very narrow canvas: a narrower picker, then a shorter gradient.
    let short = legend_w.map(|(_, short)| short);
    let picker = (row2 - short.unwrap_or(0.0)).clamp(90.0, PICKER_W);
    let bar = short.map(|lw| (BAR_SHORT - (picker + lw - row2).max(0.0)).max(24.0));
    let legend = match (short, bar) {
        (Some(lw), Some(b)) => lw - BAR_SHORT + b,
        _ => 0.0,
    };
    HeaderFit {
        controls: Controls::Picker,
        bar,
        rows: 2,
        width: picker + legend,
        picker,
    }
}

/// The colour controls of the canvas header: the chips Pressure ·
/// Temperature · Mass flow · ΔP (+ Quality for a two-phase result) and
/// More ▾ for every other quantity (and None), with the legend inline and its
/// range sliders behind ⇔.  When the header's first row is too short they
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
    let ranges_id = Id::new(("canvas-colour-ranges", group_tab));
    let current = store.results().color_by;
    let primary = primary_color_fields(store.results().result.as_deref());
    let font = egui::TextStyle::Button.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let chips_w: f32 = ui.fonts_mut(|f| {
        primary
            .iter()
            .map(|p| {
                f.layout_no_wrap(chip_label(*p).to_string(), font.clone(), Color32::WHITE)
                    .size()
                    .x
                    + 12.0
            })
            .sum::<f32>()
    }) + 50.0;
    let has_legend = color.is_some_and(|c| c.has_data);
    let legend_w = color.filter(|_| has_legend).map(|cd| {
        let texts = legend_texts(store, cd);
        let text_w: f32 = ui.fonts_mut(|f| {
            texts
                .iter()
                .map(|t| {
                    f.layout_no_wrap(t.clone(), small.clone(), Color32::WHITE)
                        .size()
                        .x
                        + 4.0
                })
                .sum()
        });
        // the texts, the ⇔ toggle, the gaps around the bar
        let rest = 6.0 + text_w + 26.0 + 8.0;
        (rest + BAR_FULL, rest + BAR_SHORT)
    });
    let row1 = header.right() - 8.0 - used_right - 12.0;
    let row2 = header.width() - 16.0;
    let plan = fit(row1, row2, chips_w, legend_w);
    let row_h = super::header::HEADER_HEIGHT;
    let top = header.top() + row_h * f32::from(plan.rows - 1);
    let strip = Rect::from_min_max(
        egui::pos2(
            (header.right() - 8.0 - plan.width).max(header.left() + 8.0),
            top,
        ),
        egui::pos2(header.right() - 8.0, top + row_h),
    );
    let prev_rows = header_rows(ui, group_tab);
    if prev_rows != plan.rows {
        ui.data_mut(|d| d.insert_temp(rows_id(group_tab), plan.rows));
        ui.ctx()
            .request_discard("the canvas header changed its row count");
    }
    let mut chosen: Option<Option<ChannelField>> = None;
    let mut show_ranges = ui.data(|d| d.get_temp::<bool>(ranges_id).unwrap_or(false));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(strip);
    child.spacing_mut().item_spacing = vec2(4.0, 4.0);
    match plan.controls {
        Controls::Picker => compact_picker(
            &mut child,
            current,
            &primary,
            group_tab,
            plan.picker,
            &mut chosen,
        ),
        Controls::Chips | Controls::ChipsShortMore => chips(
            &mut child,
            current,
            &primary,
            group_tab,
            plan.controls == Controls::ChipsShortMore,
            &mut chosen,
        ),
    }
    if let (Some(cd), Some(bar)) = (color, plan.bar) {
        child.add_space(6.0);
        legend_row(&mut child, store, cd, bar, &mut show_ranges);
    }
    // The range sliders are a popover the user opened with ⇔.
    if show_ranges && let Some(cd) = color {
        Area::new(Id::new(("canvas-colour-legend", group_tab)))
            .order(Order::Foreground)
            .fixed_pos(egui::pos2(header.right() - 8.0, strip.bottom() + 6.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                    ui.set_max_width(320.0);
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

fn more_list(
    ui: &mut Ui,
    current: Option<ChannelField>,
    chosen: &mut Option<Option<ChannelField>>,
) {
    if ui.selectable_label(current.is_none(), "None").clicked() {
        *chosen = Some(None);
    }
    for (label, options) in color_by_groups() {
        ui.label(RichText::new(label).small().color(theme::TEXT_3));
        for o in options {
            if ui
                .selectable_label(current == Some(o.field), o.label)
                .clicked()
            {
                *chosen = Some(Some(o.field));
            }
        }
    }
}

fn chips(
    ui: &mut Ui,
    current: Option<ChannelField>,
    primary: &[ChannelField],
    group_tab: Option<&str>,
    short_more: bool,
    chosen: &mut Option<Option<ChannelField>>,
) {
    ui.label(RichText::new("Colour").size(11.0).color(theme::TEXT_3));
    for f in primary {
        let on = current == Some(*f);
        let r = ui.selectable_label(on, chip_label(*f));
        relabel(
            &r,
            egui::WidgetType::SelectableLabel,
            &format!("Colour by {}", chip_label(*f)),
            Some(on),
        );
        if r.on_hover_text(format!("Colour the network by {}", chip_label(*f)))
            .clicked()
        {
            *chosen = Some(Some(*f));
        }
    }
    let other = current.filter(|f| !primary.contains(f));
    let more = match (other, short_more) {
        (Some(f), _) => chip_label(f).to_string(),
        (None, false) => "More".to_string(),
        (None, true) => "+".to_string(),
    };
    let r = egui::ComboBox::from_id_salt(("color-by-more", group_tab))
        .selected_text(RichText::new(more).color(if other.is_some() {
            theme::ACCENT_HOVER
        } else {
            theme::TEXT_1
        }))
        .width(if short_more { 28.0 } else { 70.0 })
        .show_ui(ui, |ui| more_list(ui, current, chosen))
        .response;
    relabel(
        &r,
        egui::WidgetType::ComboBox,
        "More colour quantities",
        None,
    );
}

/// The narrow-canvas form: one picker with the chips' quantities first.
fn compact_picker(
    ui: &mut Ui,
    current: Option<ChannelField>,
    primary: &[ChannelField],
    group_tab: Option<&str>,
    width: f32,
    chosen: &mut Option<Option<ChannelField>>,
) {
    let text = current.map_or("None", chip_label);
    let r = egui::ComboBox::from_id_salt(("color-by-compact", group_tab))
        .selected_text(if width < PICKER_W {
            text.to_string()
        } else {
            format!("Colour: {text}")
        })
        .width(width - 8.0)
        .truncate()
        .show_ui(ui, |ui| {
            for f in primary {
                let on = current == Some(*f);
                let r = ui.selectable_label(on, chip_label(*f));
                relabel(
                    &r,
                    egui::WidgetType::SelectableLabel,
                    &format!("Colour by {}", chip_label(*f)),
                    Some(on),
                );
                if r.clicked() {
                    *chosen = Some(Some(*f));
                }
            }
            ui.separator();
            more_list(ui, current, chosen);
        })
        .response;
    relabel(&r, egui::WidgetType::ComboBox, "Colour quantity", None);
}

/// The inline legend: min, the gradient bar (`bar` px), max, unit, and the
/// ⇔ toggle of the range sliders; before a run an "initial" tag says the
/// colours are the initial values.
fn legend_row(ui: &mut Ui, store: &Store, cd: &ColorData, bar: f32, show_ranges: &mut bool) {
    if !cd.has_data {
        return;
    }
    ui.spacing_mut().item_spacing.x = 4.0;
    let mut texts = legend_texts(store, cd).into_iter();
    if cd.data_mode == DataMode::Initial {
        let tag = texts.next().unwrap_or_default();
        ui.label(RichText::new(tag).small().color(theme::WARN))
            .on_hover_text("Showing initial values; run the model to colour by results.");
    }
    let lo = texts.next().unwrap_or_default();
    let hi = texts.next().unwrap_or_default();
    ui.label(RichText::new(lo).small());
    let rect = ui
        .allocate_exact_size(vec2(bar, 10.0), egui::Sense::hover())
        .0;
    gradient(ui, cd, rect);
    ui.label(RichText::new(hi).small());
    if let Some(unit) = texts.next() {
        ui.label(RichText::new(unit).small().color(theme::TEXT_3));
    }
    if icon_toggle(
        ui,
        Icon::Axes,
        *show_ranges,
        "Colour range: pin the legend minimum and maximum",
    )
    .clicked()
    {
        *show_ranges = !*show_ranges;
    }
}

/// The legend's gradient bar in `rect`.
fn gradient(ui: &Ui, cd: &ColorData, rect: Rect) {
    let stops = ramp_gradient_stops(cd.signed);
    let n = 48;
    for i in 0..n {
        let t = i as f32 / n as f32;
        let x0 = rect.left() + rect.width() * t;
        let x1 = rect.left() + rect.width() * (i + 1) as f32 / n as f32;
        // Colour of the ramp at fraction t, found from the stops.
        let tt = (i as f64 + 0.5) / f64::from(n);
        let value = cd.domain.0 + tt * (cd.domain.1 - cd.domain.0);
        let color = if cd.signed {
            // The diverging ramp is symmetric about 0; sample the gradient stops directly.
            let m = cd.domain.0.abs().max(cd.domain.1.abs());
            let v = if m == 0.0 { 0.0 } else { (tt * 2.0 - 1.0) * m };
            rgb(color_for_value(Some(v), cd.domain, true))
        } else {
            rgb(color_for_value(Some(value), cd.domain, false))
        };
        ui.painter().rect_filled(
            Rect::from_min_max(
                egui::pos2(x0, rect.top()),
                egui::pos2(x1 + 0.5, rect.bottom()),
            ),
            0.0,
            color,
        );
    }
    let _ = stops;
}

/// Range sliders: pin a sub-range of the natural domain.
fn ranges(ui: &mut Ui, store: &mut Store, cd: &ColorData) {
    let (lo, hi) = cd.natural_domain;
    if hi > lo {
        let mut dom = cd.domain;
        let mut changed = false;
        for (is_min, name) in [(true, "Scale minimum"), (false, "Scale maximum")] {
            let mut v = if is_min { dom.0 } else { dom.1 };
            let r = ui.add(
                egui::Slider::new(&mut v, lo..=hi)
                    .show_value(false)
                    .text(RichText::new(if is_min { "min" } else { "max" }).small()),
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, name));
            if r.changed() {
                dom = move_slider_edge(dom, is_min, v);
                changed = true;
            }
        }
        if changed {
            let field = store.results().color_by;
            store.set_color_domain_override(field, Some(dom));
        }
        if cd.domain_is_override
            && icon_text_button(ui, Icon::Refresh, "Reset to automatic range").clicked()
        {
            let field = store.results().color_by;
            store.set_color_domain_override(field, None);
        }
    }
}
