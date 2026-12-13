use egui::{Id, RichText, Ui};

use crate::state::store::Store;
use crate::state::units::{ALL_QUANTITIES, PRESET_NAMES, active_unit_preset, units};
use crate::ui::inspector::widgets::section;
use crate::ui::theme;

pub fn show(ui: &mut Ui, store: &mut Store) {
    section(ui, "Presets");
    ui.horizontal(|ui| {
        let active = active_unit_preset(&store.prefs.units);
        for name in PRESET_NAMES {
            if ui.selectable_label(active == name, name).clicked() {
                store.set_unit_preset(name);
            }
        }
        if active == "Custom" {
            ui.label(RichText::new("Custom").color(theme::TEXT_3));
        }
    });
    ui.label(
        RichText::new("Display only: the stored model is always SI. Inputs convert on commit.")
            .small()
            .color(theme::TEXT_3),
    );
    section(ui, "Per-quantity units");
    egui::Grid::new("unit-grid")
        .num_columns(2)
        .spacing([16.0, 6.0])
        .show(ui, |ui| {
            for kind in ALL_QUANTITIES {
                ui.label(kind.label());
                let current = store.prefs.units.get(kind).to_string();
                let shown = units(kind)
                    .iter()
                    .find(|u| u.id == current)
                    .map_or(current.clone(), |u| u.symbol.to_string());
                egui::ComboBox::from_id_salt(Id::new(("unit-select", kind as u8)))
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        for u in units(kind) {
                            if ui.selectable_label(u.id == current, u.symbol).clicked()
                                && u.id != current
                            {
                                store.set_unit_preference(kind, u.id);
                            }
                        }
                    });
                ui.end_row();
            }
        });
}
