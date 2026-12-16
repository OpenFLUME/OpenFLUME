//! The one time control of a transient result: play / pause, step, a slider
//! and the time readout, in the results dock's header (and at the top of the
//! Results tab, the maximised dock).
//!
//! It writes the store's `time_index`, which is the only time state there is:
//! the canvas colouring and labels, the inspector's values and the plot cursor
//! all read it, and dragging the plot cursor or pressing ←/→ over a plot moves
//! the same index.  Space plays or pauses while the pointer is over the dock.

use egui::{Key, RichText, Ui, vec2};

use crate::state::format::{format_sig, resolve_scale};
use crate::state::solve::SolveOutput;
use crate::state::store::Store;
use crate::ui::icons::{Icon, icon_button};

/// A whole run plays in about this many seconds, whatever its sample count.
const PLAY_SECONDS: f32 = 6.0;

/// Playback state (session only).
#[derive(Debug, Default)]
pub struct Playback {
    pub playing: bool,
    accum: f32,
    /// The result last shown (its `Arc` address): a new result starts paused.
    result: usize,
    /// `(unit, sig figs, width)` of the widest time label, so the control does
    /// not shift as the digits change.
    label: Option<(String, usize, f32)>,
}

/// The sample count of the displayed transient result (`None` when there is
/// nothing to scrub).  Also stops playback when the result went away or
/// changed.
fn samples(store: &Store, pb: &mut Playback) -> Option<(usize, Vec<f64>)> {
    let r = store.results().result.as_ref();
    let found = r.and_then(|r| match r.as_ref() {
        SolveOutput::Transient(t) if t.times.len() >= 2 => Some((
            std::sync::Arc::as_ptr(r) as *const () as usize,
            t.times.clone(),
        )),
        _ => None,
    });
    let Some((key, times)) = found else {
        pb.playing = false;
        return None;
    };
    if key != pb.result {
        pb.result = key;
        pb.playing = false;
        pb.accum = 0.0;
        pb.label = None;
    }
    Some((times.len(), times))
}

/// Advance the play head by this frame's share (call once per frame, before
/// anything reads the time index).
pub fn tick(ui: &Ui, store: &mut Store, pb: &mut Playback) {
    let Some((n, _)) = samples(store, pb) else {
        return;
    };
    if !pb.playing {
        return;
    }
    let mut idx = store.results().time_index.unwrap_or(n - 1).min(n - 1);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    pb.accum += dt * (n as f32 / PLAY_SECONDS);
    let steps = pb.accum.floor() as usize;
    if steps > 0 {
        pb.accum -= steps as f32;
        idx = (idx + steps).min(n - 1);
        if idx == n - 1 {
            pb.playing = false;
        }
        store.set_time_index(Some(idx));
    }
    if pb.playing {
        ui.ctx().request_repaint();
    }
}

/// Space over the dock toggles playback.
pub fn keys(ui: &Ui, store: &mut Store, pb: &mut Playback, hovered: bool) {
    if !hovered || !crate::ui::ctx::shortcuts_allowed(ui.ctx()) {
        return;
    }
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Space)) {
        toggle(store, pb);
    }
}

fn toggle(store: &mut Store, pb: &mut Playback) {
    let Some((n, _)) = samples(store, pb) else {
        return;
    };
    let idx = store.results().time_index.unwrap_or(n - 1).min(n - 1);
    if !pb.playing && idx == n - 1 {
        store.set_time_index(Some(0));
    }
    pb.playing = !pb.playing;
    pb.accum = 0.0;
}

/// The control itself (nothing for a steady result).
pub fn show(ui: &mut Ui, store: &mut Store, pb: &mut Playback, reserve_right: f32) {
    let Some((n, times)) = samples(store, pb) else {
        return;
    };
    let mut idx = store.results().time_index.unwrap_or(n - 1).min(n - 1);
    let initial = idx;
    let units = store.prefs.units.clone();
    let scale = resolve_scale(
        &times,
        crate::state::units::QuantityKind::Time,
        Some(units.get(crate::state::units::QuantityKind::Time)),
    );
    let sig = store.prefs.sig_figs;
    let end = times[n - 1];
    let time_text = |i: usize| {
        format!(
            "t = {} / {} {}",
            format_sig(scale.convert(times[i]), sig),
            format_sig(scale.convert(end), sig),
            scale.unit_label()
        )
    };
    let font = egui::TextStyle::Small.resolve(ui.style());
    let unit = scale.unit_label().to_string();
    let label_width = match &pb.label {
        Some((u, s, w)) if *u == unit && *s == sig => *w,
        _ => {
            let w = ui.fonts_mut(|f| {
                (0..n)
                    .map(|i| {
                        f.layout_no_wrap(
                            time_text(i),
                            font.clone(),
                            crate::ui::tokens::color::TEXT_PRIMARY,
                        )
                        .size()
                        .x
                    })
                    .fold(0.0_f32, f32::max)
            });
            let w = w.ceil();
            pb.label = Some((unit, sig, w));
            w
        }
    };
    if icon_button(
        ui,
        if pb.playing { Icon::Pause } else { Icon::Play },
        if pb.playing {
            "Pause (Space)"
        } else {
            "Play (Space): replay the run on the diagram and the plot"
        },
    )
    .clicked()
    {
        toggle(store, pb);
        idx = store.results().time_index.unwrap_or(n - 1).min(n - 1);
    }
    if icon_button(ui, Icon::StepBack, "Step back").clicked() {
        idx = idx.saturating_sub(1);
        pb.playing = false;
    }
    let mut f = idx as f64;
    // The slider takes what the step button, the time label and the
    // `reserve_right` px of controls after it leave, up to 180 px.
    let after = 28.0 + label_width + 3.0 * ui.spacing().item_spacing.x + reserve_right;
    // The room left on this line of the row (`available_width` in a
    // wrapping row is the whole row's, which pushed the slider past a
    // narrow page's edge and widened the page).
    let room = ui.max_rect().right() - ui.cursor().min.x;
    ui.spacing_mut().slider_width = (room - after).clamp(48.0, 180.0);
    let r = ui.add(
        egui::Slider::new(&mut f, 0.0..=(n - 1) as f64)
            .integer()
            .show_value(false),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, "Time index"));
    if r.changed() {
        idx = f.round() as usize;
        pb.playing = false;
    }
    if icon_button(ui, Icon::StepForward, "Step forward").clicked() {
        idx = (idx + 1).min(n - 1);
        pb.playing = false;
    }
    ui.allocate_ui_with_layout(
        vec2(label_width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(label_width);
            ui.label(RichText::new(time_text(idx)).small());
        },
    );
    if idx != initial {
        store.set_time_index(Some(idx));
    }
}
