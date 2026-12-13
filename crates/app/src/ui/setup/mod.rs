//! The Setup workspace tab: solver, physics, fluids, species, units and
//! extensibility.  Edits belong to the active variant (recorded as a patch).

mod extensibility;
mod fluids;
mod physics;
mod solver;
mod species;
mod units;

use egui::{RichText, Ui};

use crate::state::store::Store;
use crate::state::workspace::SETTINGS_TABS;
use crate::ui::theme;

pub fn show(ui: &mut Ui, store: &mut Store) {
    ui.horizontal(|ui| {
        for t in SETTINGS_TABS {
            let selected = store.view.settings_tab == t.id;
            if ui
                .selectable_label(selected, t.label)
                .on_hover_text(t.title)
                .clicked()
            {
                store.set_settings_tab(t.id);
            }
        }
    });
    ui.separator();
    if let Some(v) = store.active_variant() {
        ui.label(
            RichText::new(format!(
                "Editing variant {v}: setup edits are recorded in its patch."
            ))
            .small()
            .color(theme::INFO),
        );
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(640.0);
            match store.view.settings_tab {
                crate::state::workspace::SettingsTab::Solver => solver::show(ui, store),
                crate::state::workspace::SettingsTab::Physics => physics::show(ui, store),
                crate::state::workspace::SettingsTab::Fluids => fluids::show(ui, store),
                crate::state::workspace::SettingsTab::Species => species::show(ui, store),
                crate::state::workspace::SettingsTab::Units => units::show(ui, store),
                crate::state::workspace::SettingsTab::Extensibility => {
                    extensibility::show(ui, store)
                }
            }
        });
}
