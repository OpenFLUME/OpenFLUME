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

/// Width of the inline legend: min, the bar, max, unit and the ⇔ toggle.
const LEGEND_W: f32 = 300.0;

/// How the colour controls fit the free right side of the canvas header.
#[derive(Clone, Copy, PartialEq)]
enum Fit {
    /// Chips and the legend in the header.
    Full,
    /// Chips in the header, the legend just below it.
    Chips,
    /// One "Colour" picker in the header, the legend below.
    Compact,
}

/// The colour controls on the right of the canvas header: the chips
/// Pressure · Temperature · Mass flow · ΔP (+ Quality for a two-phase result)
/// and More ▾ for every other quantity (and None), with the legend inline and
/// its range sliders behind ⇔.  On a narrow canvas the chips fold into one
/// picker and the legend drops just below the header.  A click is the user's
/// choice, which Run then keeps for the session.  `used_right` is where the
/// header's own content (Fluid, Mode, next step) ends.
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
    }) + 50.0
        + 86.0;
    let has_legend = color.is_some_and(|c| c.has_data);
    let avail = header.right() - 8.0 - used_right - 12.0;
    let fit = if avail >= chips_w + if has_legend { LEGEND_W } else { 0.0 } {
        Fit::Full
    } else if avail >= chips_w {
        Fit::Chips
    } else {
        Fit::Compact
    };
    let width = match fit {
        Fit::Full => chips_w + if has_legend { LEGEND_W } else { 0.0 },
        Fit::Chips => chips_w,
        Fit::Compact => avail.clamp(60.0, 150.0),
    };
    let strip = Rect::from_min_max(
        egui::pos2(header.right() - 8.0 - width, header.top()),
        egui::pos2(header.right() - 8.0, header.bottom()),
    );
    let mut chosen: Option<Option<ChannelField>> = None;
    let mut show_ranges = ui.data(|d| d.get_temp::<bool>(ranges_id).unwrap_or(false));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(strip)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(strip);
    child.spacing_mut().item_spacing = vec2(4.0, 4.0);
    if fit == Fit::Compact {
        compact_picker(&mut child, current, &primary, group_tab, &mut chosen);
    } else {
        chips(&mut child, current, &primary, group_tab, &mut chosen);
    }
    if fit == Fit::Full
        && let Some(cd) = color
    {
        child.add_space(6.0);
        legend_row(&mut child, store, cd, &mut show_ranges);
    }
    // What does not fit the header hangs just below it, on the right.
    let below_legend = fit != Fit::Full && has_legend;
    let initial = color.is_some_and(|c| c.data_mode == DataMode::Initial && c.has_data);
    if below_legend || show_ranges || initial {
        Area::new(Id::new(("canvas-colour-legend", group_tab)))
            .order(Order::Foreground)
            .fixed_pos(header.right_bottom() + vec2(-8.0, 6.0))
            .pivot(egui::Align2::RIGHT_TOP)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                    ui.set_max_width(LEGEND_W + 20.0);
                    if let Some(cd) = color {
                        if below_legend {
                            ui.horizontal(|ui| legend_row(ui, store, cd, &mut show_ranges));
                        }
                        if show_ranges {
                            ranges(ui, store, cd);
                        }
                        if initial {
                            ui.label(
                                RichText::new(
                                    "Showing initial values; run the model to colour by results.",
                                )
                                .small()
                                .color(theme::TEXT_3),
                            );
                        }
                    }
                });
            });
    }
    ui.data_mut(|d| d.insert_temp(ranges_id, show_ranges));
    if let Some(c) = chosen {
        store.choose_color_by(c);
    }
}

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
    let more = other.map_or("More".to_string(), |f| chip_label(f).to_string());
    let r = egui::ComboBox::from_id_salt(("color-by-more", group_tab))
        .selected_text(RichText::new(more).color(if other.is_some() {
            theme::ACCENT_HOVER
        } else {
            theme::TEXT_1
        }))
        .width(70.0)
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
    chosen: &mut Option<Option<ChannelField>>,
) {
    let text = current.map_or("None", chip_label);
    let r = egui::ComboBox::from_id_salt(("color-by-compact", group_tab))
        .selected_text(format!("Colour: {text}"))
        .width(ui.available_width() - 8.0)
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

/// The inline legend: min, the gradient bar, max, unit, and the ⇔ toggle of
/// the range sliders.
fn legend_row(ui: &mut Ui, store: &Store, cd: &ColorData, show_ranges: &mut bool) {
    let units = store.prefs.units.clone();
    let sig = store.prefs.sig_figs;
    let scale = resolve_scale(
        &[cd.domain.0, cd.domain.1],
        cd.unit_kind,
        Some(units.get(cd.unit_kind)),
    );
    if !cd.has_data {
        return;
    }
    ui.spacing_mut().item_spacing.x = 4.0;
    ui.label(RichText::new(format_sig(scale.convert(cd.domain.0), sig)).small());
    let bar = ui
        .allocate_exact_size(vec2(130.0, 10.0), egui::Sense::hover())
        .0;
    gradient(ui, cd, bar);
    ui.label(RichText::new(format_sig(scale.convert(cd.domain.1), sig)).small());
    if scale.unit_label() != "-" {
        ui.label(
            RichText::new(scale.unit_label())
                .small()
                .color(theme::TEXT_3),
        );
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
