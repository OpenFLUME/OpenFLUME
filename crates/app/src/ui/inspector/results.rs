//! The inspector's Results section: every result value of the selection at the
//! displayed time step, at the top of the inspector.  It replaces the canvas's
//! old Inspect mode: selecting an element is enough to read its results.

use egui::{RichText, Ui};

use crate::state::channel_explorer::format_channel_value;
use crate::state::channels::{field_meta, resolve_channel_at};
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
            // One element: rows are its quantities.  Several: each element's
            // name heads its rows.
            let several = channels.windows(2).any(|w| {
                w[0].channel.entity != w[1].channel.entity || w[0].channel.id != w[1].channel.id
            });
            egui::Grid::new("inspector-results-grid")
                .num_columns(2)
                .striped(true)
                .show(ui, |ui| {
                    let mut last: Option<(&_, &str)> = None;
                    for d in &channels {
                        if several && last != Some((&d.channel.entity, d.channel.id.as_str())) {
                            ui.add(
                                egui::Label::new(RichText::new(&d.element_label).small().strong())
                                    .truncate(),
                            );
                            ui.label("");
                            ui.end_row();
                        }
                        last = Some((&d.channel.entity, d.channel.id.as_str()));
                        let quantity = field_meta(d.channel.entity, d.channel.field)
                            .map_or(d.label.as_str(), |m| m.label);
                        let v = resolve_channel_at(result.as_deref(), &d.channel, ti);
                        // The quantity names are short: never cut them.
                        ui.add(
                            egui::Label::new(RichText::new(quantity).small().color(theme::TEXT_2))
                                .extend(),
                        );
                        ui.label(
                            RichText::new(v.map_or("—".to_string(), |v| {
                                format_channel_value(v, d.quantity, Some(units), sig)
                            }))
                            .small(),
                        );
                        ui.end_row();
                    }
                });
        });
    ui.separator();
}
