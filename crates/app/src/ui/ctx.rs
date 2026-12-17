//! Per-frame read-only context handed down to field widgets.

use openflume_core::schema::NetworkConfig;

use crate::state::formula_completion::FormulaCatalog;
use crate::state::units::UnitPreferences;

/// What every field widget needs to render and validate a value: the resolved
/// model (for formula previews), the display units and the completion catalog.
#[derive(Clone, Copy)]
pub struct FieldCtx<'a> {
    pub config: &'a NetworkConfig,
    pub prefs: &'a UnitPreferences,
    pub catalog: &'a FormulaCatalog,
}

/// Whether a bare-key or document shortcut (Delete, Escape on the canvas,
/// Ctrl/Cmd+Z, the chart's arrow keys…) may act: not while a text field has
/// keyboard focus, and not while a modal dialog or the command palette is
/// open, because the canvas and the shell read keys before the dialogs are
/// drawn and would act on the document hidden behind them.
pub fn shortcuts_allowed(ctx: &egui::Context) -> bool {
    !ctx.egui_wants_keyboard_input() && ctx.memory(|m| m.top_modal_layer().is_none())
}
