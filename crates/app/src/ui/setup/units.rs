//! Setup → Units: the display preset and the per-quantity units.  Display
//! only: the model is stored and solved in SI.

use egui::{Id, Ui};

use crate::state::store::Store;
use crate::state::units::{ALL_QUANTITIES, PRESET_NAMES, active_unit_preset, units};
use crate::ui::components::{self, TagKind};
use crate::ui::form::{self, Row};

pub fn show(ui: &mut Ui, store: &mut Store) {
    form::section(
        ui,
        "Preset",
        Some("Display only: the model is always stored and solved in SI."),
        |ui| {
            let active = active_unit_preset(&store.prefs.units);
            Row::new("Units")
                .help("Inputs convert to SI on commit. Changing one quantity below makes the preset Custom.")
                .show(ui, |ui, _| {
                    let mut picked = active;
                    let options: Vec<(&str, &str)> =
                        PRESET_NAMES.iter().map(|n| (*n, *n)).collect();
                    if components::segmented(ui, &mut picked, &options).is_some()
                        && picked != active
                    {
                        store.set_unit_preset(picked);
                    }
                    if active == "Custom" {
                        components::tag(ui, TagKind::Gray, "Custom");
                    }
                });
        },
    );
    form::section(ui, "Per-quantity units", None, |ui| {
        for kind in ALL_QUANTITIES {
            let current = store.prefs.units.get(kind).to_string();
            let options: Vec<(&str, &str)> = units(kind).iter().map(|u| (u.id, u.symbol)).collect();
            if let Some(id) = Row::new(kind.label()).select(
                ui,
                Id::unique(("unit-select", kind as u8)),
                &current.as_str(),
                &options,
            ) {
                store.set_unit_preference(kind, id);
            }
        }
    });
}
