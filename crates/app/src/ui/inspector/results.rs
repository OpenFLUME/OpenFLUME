//! The inspector's Results section: every result value of the selection at the
//! displayed time step, at the top of the inspector.  It replaces the canvas's
//! old Inspect mode: selecting an element is enough to read its results.

use egui::{RichText, Ui};

use crate::state::channel_explorer::format_channel_value;
use crate::state::channels::resolve_channel_at;
use crate::state::selection_inspect::{channels_for_selection, has_inspectable_result};
use crate::state::store::Store;
use crate::ui::theme;

/// Draw the section when a converged result covers the selection; a stale
/// result says so in the heading.
pub fn show(ui: &mut Ui, store: &Store) {
    let result = store.results().result.clone();
    if !has_inspectable_result(result.as_deref()) {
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
    let units = &store.prefs.units;
    let sig = store.prefs.sig_figs;
    let ti = store.results().time_index;
    let title = if store.result_stale() {
        format!("Results ({}) · stale", channels.len())
    } else {
        format!("Results ({})", channels.len())
    };
    egui::CollapsingHeader::new(RichText::new(title).strong())
        .id_salt("inspector-results")
        .default_open(true)
        .show(ui, |ui| {
            egui::Grid::new("inspector-results-grid")
                .num_columns(2)
                .striped(true)
                .show(ui, |ui| {
                    for d in &channels {
                        let v = resolve_channel_at(result.as_deref(), &d.channel, ti);
                        ui.label(RichText::new(&d.label).small());
                        ui.label(
                            RichText::new(v.map_or("—".to_string(), |v| {
                                format_channel_value(v, d.quantity, Some(units), sig)
                            }))
                            .small()
                            .color(theme::TEXT_2),
                        );
                        ui.end_row();
                    }
                });
        });
    ui.separator();
}
