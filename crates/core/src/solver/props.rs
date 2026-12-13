//! Thin `SolverResult` adapters over [`super::safe_props`] (`solver/safeProps.ts`)
//! for the step solver and kernel.

use super::safe_props;
use super::types::{SolverError, SolverResult};
use crate::fluids::{FluidModel, PHState};

/// EOS-agnostic P–h clamp (`clampToValidPHFor`).
#[inline]
pub fn clamp_to_valid_ph_for(fluid: &dyn FluidModel, p: f64, h: f64) -> (f64, f64) {
    safe_props::clamp_to_valid_ph_for(fluid, p, h)
}

/// `safeStatePH`.
#[inline]
pub fn safe_state_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> SolverResult<PHState> {
    safe_props::safe_state_ph(fluid, p, h, None).map_err(SolverError::from)
}

/// `safeInternalEnergyPH`.
#[inline]
pub fn safe_internal_energy_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> SolverResult<f64> {
    safe_props::safe_internal_energy_ph(fluid, p, h, None).map_err(SolverError::from)
}
