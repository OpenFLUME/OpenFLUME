//! Result overlays of the canvas: the colour quantity chips with the inline
//! legend and its range sliders (§2.11), the transient time scrubber (§2.12) and the inspect panel
//! (§2.13).  All state lives in the store (`results()`) except the inspect toggle
//! and the play head, which are canvas session state.

use egui::{Area, Color32, Frame, Id, Order, Rect, RichText, Ui, vec2};

use super::CanvasState;
use crate::state::channel_explorer::format_channel_value;
use crate::state::channels::{ChannelField, resolve_channel_at};
use crate::state::color_data::{
    ColorData, DataMode, color_by_groups, color_for_value, move_slider_edge, primary_color_fields,
    ramp_gradient_stops,
};
use crate::state::format::{format_sig, resolve_scale};
use crate::state::selection_inspect::{channels_for_selection, has_inspectable_result};
use crate::state::solve::SolveOutput;
use crate::state::store::Store;
use crate::ui::icons::{
    Icon, icon_button, icon_button_small, icon_text_button, icon_toggle, relabel,
};
use crate::ui::theme;

/// Frames of the time scrubber per second of playback: a whole run plays in ~6 s.
const PLAY_SECONDS: f32 = 6.0;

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

/// The colour quantity chips (top right): Pressure · Temperature · Mass flow ·
/// ΔP (+ Quality for a two-phase result) and More ▾ for every other quantity
/// (and None), with the legend inline and its range sliders behind ⇔.  A
/// click is the user's choice, which Run then keeps for the session.
pub fn color_panel(
    ui: &mut Ui,
    store: &mut Store,
    color: Option<&ColorData>,
    rect: Rect,
    group_tab: Option<&str>,
) {
    let ranges_id = Id::new(("canvas-colour-ranges", group_tab));
    let max_w = (rect.width() * 0.55).clamp(240.0, 430.0);
    Area::new(Id::new(("canvas-colorby", group_tab)))
        .order(Order::Foreground)
        .fixed_pos(rect.right_top() + vec2(-8.0, 8.0))
        .pivot(egui::Align2::RIGHT_TOP)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                ui.set_max_width(max_w);
                let current = store.results().color_by;
                let primary = primary_color_fields(store.results().result.as_deref());
                let mut chosen: Option<Option<ChannelField>> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    ui.label(RichText::new("Colour").size(11.0).color(theme::TEXT_3));
                    for f in &primary {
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
                            chosen = Some(Some(*f));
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
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(current.is_none(), "None").clicked() {
                                chosen = Some(None);
                            }
                            for (label, options) in color_by_groups() {
                                ui.label(RichText::new(label).small().color(theme::TEXT_3));
                                for o in options {
                                    if ui
                                        .selectable_label(current == Some(o.field), o.label)
                                        .clicked()
                                    {
                                        chosen = Some(Some(o.field));
                                    }
                                }
                            }
                        })
                        .response;
                    relabel(
                        &r,
                        egui::WidgetType::ComboBox,
                        "More colour quantities",
                        None,
                    );
                });
                if let Some(c) = chosen {
                    store.choose_color_by(c);
                }
                if let Some(cd) = color {
                    legend(ui, store, cd, ranges_id);
                }
            });
        });
}

fn legend(ui: &mut Ui, store: &mut Store, cd: &ColorData, ranges_id: Id) {
    let units = store.prefs.units.clone();
    let sig = store.prefs.sig_figs;
    let scale = resolve_scale(
        &[cd.domain.0, cd.domain.1],
        cd.unit_kind,
        Some(units.get(cd.unit_kind)),
    );
    let unit = if scale.unit_label() == "-" {
        String::new()
    } else {
        format!(" ({})", scale.unit_label())
    };
    if !cd.has_data {
        ui.label(
            RichText::new(format!("{}{unit}: no values to show yet.", cd.label))
                .small()
                .color(theme::TEXT_3),
        );
        return;
    }
    let mut show_ranges = ui.data(|d| d.get_temp::<bool>(ranges_id).unwrap_or(false));
    let mut bar = Rect::NOTHING;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(format_sig(scale.convert(cd.domain.0), sig)).small());
        bar = ui
            .allocate_exact_size(vec2(150.0, 10.0), egui::Sense::hover())
            .0;
        ui.label(RichText::new(format_sig(scale.convert(cd.domain.1), sig)).small());
        if !unit.is_empty() {
            ui.label(
                RichText::new(scale.unit_label())
                    .small()
                    .color(theme::TEXT_3),
            );
        }
        if icon_toggle(
            ui,
            Icon::Axes,
            show_ranges,
            "Colour range: pin the legend minimum and maximum",
        )
        .clicked()
        {
            show_ranges = !show_ranges;
            ui.data_mut(|d| d.insert_temp(ranges_id, show_ranges));
        }
    });
    gradient(ui, cd, bar);
    if show_ranges {
        ranges(ui, store, cd);
    }
    if cd.data_mode == DataMode::Initial {
        ui.label(
            RichText::new("Showing initial values; run the model to colour by results.")
                .small()
                .color(theme::TEXT_3),
        );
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

/// The transient time scrubber (bottom centre).
pub fn scrubber(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    rect: Rect,
    group_tab: Option<&str>,
) {
    let (n, times, key) = match store.results().result.as_ref() {
        Some(r) => match r.as_ref() {
            SolveOutput::Transient(t) if t.times.len() >= 2 => (
                t.times.len(),
                t.times.clone(),
                std::sync::Arc::as_ptr(r) as *const () as usize,
            ),
            _ => {
                st.playing = false;
                return;
            }
        },
        None => {
            st.playing = false;
            return;
        }
    };
    if key != st.scrub_result {
        // A new result starts paused, with its own label width.
        st.scrub_result = key;
        st.playing = false;
        st.play_accum = 0.0;
        st.scrub_label = None;
    }
    let stored = store.results().time_index;
    let mut idx = stored.unwrap_or(n - 1).min(n - 1);
    // Compared with the index the frame started from, so the play head's
    // own advance below is written back too.
    let initial = idx;
    if st.playing {
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        st.play_accum += dt * (n as f32 / PLAY_SECONDS);
        let steps = st.play_accum.floor() as usize;
        if steps > 0 {
            st.play_accum -= steps as f32;
            idx = (idx + steps).min(n - 1);
            if idx == n - 1 {
                st.playing = false;
            }
        }
        ui.ctx().request_repaint();
    }
    let scale = resolve_scale(
        &times,
        crate::state::units::QuantityKind::Time,
        Some(
            store
                .prefs
                .units
                .get(crate::state::units::QuantityKind::Time),
        ),
    );
    let sig = store.prefs.sig_figs;
    let time_text = |i: usize| {
        format!(
            "t = {} {}",
            format_sig(scale.convert(times[i]), sig),
            scale.unit_label()
        )
    };
    let font = egui::TextStyle::Small.resolve(ui.style());
    // The label is as wide as the widest sample's, so the panel (pivoted on
    // its centre) does not shift under the pointer as the digits change.
    let unit = scale.unit_label().to_string();
    let label_width = match &st.scrub_label {
        Some((u, s, w)) if *u == unit && *s == sig => *w,
        _ => {
            let w = ui.fonts_mut(|f| {
                (0..n)
                    .map(|i| {
                        f.layout_no_wrap(time_text(i), font.clone(), Color32::WHITE)
                            .size()
                            .x
                    })
                    .fold(0.0_f32, f32::max)
            });
            let w = w.ceil();
            st.scrub_label = Some((unit, sig, w));
            w
        }
    };
    Area::new(Id::new(("canvas-scrubber", group_tab)))
        .order(Order::Foreground)
        .fixed_pos(rect.center_bottom() + vec2(0.0, -10.0))
        .pivot(egui::Align2::CENTER_BOTTOM)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icon_button(
                        ui,
                        if st.playing { Icon::Pause } else { Icon::Play },
                        if st.playing { "Pause" } else { "Play" },
                    )
                    .clicked()
                    {
                        if !st.playing && idx == n - 1 {
                            idx = 0;
                        }
                        st.playing = !st.playing;
                        st.play_accum = 0.0;
                    }
                    if icon_button(ui, Icon::StepBack, "Step back").clicked() {
                        idx = idx.saturating_sub(1);
                        st.playing = false;
                    }
                    let mut f = idx as f64;
                    let r = ui.add(
                        egui::Slider::new(&mut f, 0.0..=(n - 1) as f64)
                            .integer()
                            .show_value(false),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "Time index")
                    });
                    if r.changed() {
                        idx = f.round() as usize;
                        st.playing = false;
                    }
                    if icon_button(ui, Icon::StepForward, "Step forward").clicked() {
                        idx = (idx + 1).min(n - 1);
                        st.playing = false;
                    }
                    ui.allocate_ui_with_layout(
                        vec2(label_width, ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(label_width);
                            ui.label(RichText::new(time_text(idx)).small());
                        },
                    );
                });
            });
        });
    if idx != initial {
        store.set_time_index(Some(idx));
    }
}

/// "Selected properties": every result channel of the selection (inspect mode).
pub fn inspect_panel(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    rect: Rect,
    group_tab: Option<&str>,
) {
    let result = store.results().result.clone();
    if !st.inspect || !has_inspectable_result(result.as_deref()) {
        return;
    }
    let channels = channels_for_selection(
        store.config(),
        result.as_deref(),
        store.selection(),
        store.canvas_selection(),
    );
    if channels.is_empty() {
        return;
    }
    let units = store.prefs.units.clone();
    let sig = store.prefs.sig_figs;
    let ti = store.results().time_index;
    Area::new(Id::new(("canvas-inspect", group_tab)))
        .order(Order::Foreground)
        .fixed_pos(rect.left_bottom() + vec2(8.0, -10.0))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(8.0).show(ui, |ui| {
                ui.set_max_width(300.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Selected properties").strong());
                    if icon_button_small(ui, Icon::Close, "Close selected properties plot")
                        .clicked()
                    {
                        st.inspect = false;
                    }
                });
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for d in &channels {
                            let v = resolve_channel_at(result.as_deref(), &d.channel, ti);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&d.label).small());
                                ui.label(
                                    RichText::new(v.map_or("—".to_string(), |v| {
                                        format_channel_value(v, d.quantity, Some(&units), sig)
                                    }))
                                    .small()
                                    .color(theme::TEXT_2),
                                );
                            });
                        }
                    });
            });
        });
}
