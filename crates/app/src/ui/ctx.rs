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
