//! Advisory solver-settings findings: the model runs, but a setting cannot
//! do what it says.  Not errors; `validate_network` never returns them.

use super::issue::ValidationIssue;
use crate::js_compat::js_number_to_string;
use crate::schema::{NetworkConfig, SolveMode};

/// The smallest steady `settings.tolerance` the real-fluid solve path can
/// certify.  That path judges convergence on the raw Newton residual, whose
/// momentum rows are in pascals: at MPa pressures rounding alone leaves
/// ~1e-10 Pa.
pub const REAL_FLUID_MIN_TOLERANCE: f64 = 1e-9;

/// Whether a steady solve of `config` takes the real-fluid path: any fluid
/// spec carries enthalpy as its energy unknown (`realFluid`,
/// `incompCoolant`, `thermallyPerfectGas`).
pub fn takes_real_fluid_path(config: &NetworkConfig) -> bool {
    config.fluid.model.enthalpy_state()
        || config
            .fluids
            .iter()
            .flat_map(|f| f.values())
            .any(|s| s.model.enthalpy_state())
}

/// A steady real-fluid-path model with `settings.tolerance` below
/// [`REAL_FLUID_MIN_TOLERANCE`].  Transients certify on a scaled residual
/// and are not flagged.
pub fn solver_settings_warnings(config: &NetworkConfig) -> Vec<ValidationIssue> {
    let tolerance = config.settings.tolerance;
    if config.settings.mode == SolveMode::Steady
        && tolerance < REAL_FLUID_MIN_TOLERANCE
        && takes_real_fluid_path(config)
    {
        vec![ValidationIssue::ToleranceBelowRealFluidRounding {
            tolerance: js_number_to_string(tolerance),
        }]
    } else {
        Vec::new()
    }
}
