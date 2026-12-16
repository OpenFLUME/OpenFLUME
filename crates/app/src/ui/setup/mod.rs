//! The Setup workspace tab: solver, physics, fluids, species, units and
//! extensibility.  Edits belong to the active variant (recorded as a patch).

mod extensibility;
pub mod fluids;
mod physics;
mod solver;
mod species;
mod units;

use egui::Ui;

use crate::state::store::Store;
use crate::state::workspace::SETTINGS_TABS;
use crate::ui::components;
use crate::ui::form::{self, Number};
use crate::ui::inspector::widgets;
use crate::ui::theme;
use crate::ui::tokens::space;

/// A labelled Setup number, in the inspector's label-above layout, with
/// the form commit rules ([`form::number_input`]): a rejected entry is not
/// written to the model, it stays in the field with its reason underneath,
/// and Escape reverts it.
pub(crate) fn number(ui: &mut Ui, id: egui::Id, label: &str, n: Number<'_>) -> Option<Option<f64>> {
    let mut out = None;
    widgets::labelled(ui, label, |ui| {
        out = number_cell(ui, id, &n, theme::FORM_NUMBER_WIDTH);
    });
    out
}

/// [`number`] without a label (table cells).
pub(crate) fn number_cell(
    ui: &mut Ui,
    id: egui::Id,
    n: &Number<'_>,
    width: f32,
) -> Option<Option<f64>> {
    let out = form::number_input(ui, id, n, width);
    if let Some(e) = form::number_error(ui, id) {
        widgets::error_line(ui, &e);
    }
    out
}

pub fn show(ui: &mut Ui, store: &mut Store) {
    theme::tab_page(ui, "setup", Some(theme::FORM_MAX_WIDTH), |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let mut tab = store.view.settings_tab;
            let options: Vec<_> = SETTINGS_TABS
                .iter()
                .map(|t| (t.id, None, t.label))
                .collect();
            if components::tabs(ui, &mut tab, &options).is_some() {
                store.set_settings_tab(tab);
            }
        });
        if let Some(v) = store.active_variant() {
            form::gap(ui, space::S05);
            components::inline_notification(
                ui,
                components::NotificationKind::Info,
                &format!("Editing variant {v}"),
                Some("Setup edits are recorded in its patch."),
                None,
            );
        }
        form::gap(ui, space::S05);
        match store.view.settings_tab {
            crate::state::workspace::SettingsTab::Solver => solver::show(ui, store),
            crate::state::workspace::SettingsTab::Physics => physics::show(ui, store),
            crate::state::workspace::SettingsTab::Fluids => fluids::show(ui, store),
            crate::state::workspace::SettingsTab::Species => species::show(ui, store),
            crate::state::workspace::SettingsTab::Units => units::show(ui, store),
            crate::state::workspace::SettingsTab::Extensibility => extensibility::show(ui, store),
        }
    });
}
