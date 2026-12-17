//! The inspector's Results section: every result value of the selection at the
//! displayed time step, at the top of the inspector.  It replaces the canvas's
//! old Inspect mode: selecting an element is enough to read its results.

use egui::Ui;

use crate::state::channel_explorer::format_channel_value;
use crate::state::channels::{ChannelDescriptor, field_meta, resolve_channel_at};
use crate::state::selection_inspect::{channels_for_selection_in, has_inspectable_result};
use crate::state::store::Store;
use crate::ui::components as c;
use crate::ui::icons::{Icon, icon_button};
use crate::ui::theme;
use crate::ui::tokens::{color, font, size};

/// Draw the section when a converged result covers the selection; a stale
/// result says so in the heading.
/// `inventory` is the channel inventory of the current config and result
/// (`None` without a result).
pub fn show(ui: &mut Ui, store: &Store, inventory: Option<&[ChannelDescriptor]>) {
    let result = store.results().result.clone();
    let Some(inventory) = inventory.filter(|_| has_inspectable_result(result.as_deref())) else {
        return;
    };
    let channels = channels_for_selection_in(
        inventory,
        store.config(),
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
    // A section like the others, which the caret folds (remembered).
    let open_id = egui::Id::unique("inspector-results-open");
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(open_id, true));
    c::section_header_with(ui, &title, |ui| {
        let (icon, tip) = if open {
            (Icon::CaretDown, "Fold the results")
        } else {
            (Icon::CaretRight, "Unfold the results")
        };
        if icon_button(ui, icon, tip).clicked() {
            open = !open;
        }
    });
    ui.data_mut(|d| d.insert_persisted(open_id, open));
    if !open {
        return;
    }
    // One element: rows are its quantities.  Several: each element's name
    // heads its rows.
    let several = channels
        .windows(2)
        .any(|w| w[0].channel.entity != w[1].channel.entity || w[0].channel.id != w[1].channel.id);
    let mut last: Option<(&_, &str)> = None;
    for d in &channels {
        if several && last != Some((&d.channel.entity, d.channel.id.as_str())) {
            c::row(ui, size::CONTROL_XS, |ui| {
                ui.add(
                    egui::Label::new(theme::text(
                        &font::HEADING_01,
                        &d.element_label,
                        color::TEXT_SECONDARY,
                    ))
                    .truncate(),
                );
            });
        }
        last = Some((&d.channel.entity, d.channel.id.as_str()));
        let quantity =
            field_meta(d.channel.entity, d.channel.field).map_or(d.label.as_str(), |m| m.label);
        let v = resolve_channel_at(result.as_deref(), &d.channel, ti);
        let value = v.map_or("—".to_string(), |v| {
            format_channel_value(v, d.quantity, Some(units), sig)
        });
        // Read-only values: the number right-aligned in its cell (tabular
        // figures), the unit after it, so the column lines up.
        let lw = size::INSPECTOR_LABEL_WIDTH.min(ui.available_width() * 0.5);
        c::property_row(ui, quantity, lw, |ui| {
            c::value(ui, &value, color::TEXT_PRIMARY);
        });
    }
}
