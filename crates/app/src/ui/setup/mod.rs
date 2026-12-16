//! The Setup workspace tab: solver, physics, fluids, species, units and
//! extensibility.  Edits belong to the active variant (recorded as a patch).
//!
//! Migrated to the design system: the token bans of `crates/app/clippy.toml`
//! apply here whether or not the `design-lint` feature is on, and
//! `tests/design_lint.rs` (`the_setup_pages_use_tokens_only`) scans these
//! files on every run.
#![deny(clippy::disallowed_methods)]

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
use crate::ui::theme;
use crate::ui::tokens::space;

/// A Setup number without a row (table cells), with the form commit rules
/// ([`form::number_input`]): a rejected entry is not written to the model,
/// it stays in the field with its reason underneath, and Escape reverts it.
pub(crate) fn number_cell(
    ui: &mut Ui,
    id: egui::Id,
    n: &Number<'_>,
    width: f32,
) -> Option<Option<f64>> {
    let out = form::number_cell_input(ui, id, n, width);
    if let Some(e) = form::number_error(ui, id) {
        form::wrapped(ui, theme::form_error(&e));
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
