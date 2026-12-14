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

thread_local! {
    static FABRICATE_NEXT_LAST_RESORT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test hook (the TS suite mocks `safeStatePH`): the next [`safe_state_ph`]
/// call on this thread records a last-resort fallback and returns a
/// fabricated, physically wrong finite state, as the final tier would.  The
/// flag clears itself when it fires.  Not part of the public API.
#[doc(hidden)]
pub fn set_fabricate_next_last_resort(on: bool) {
    FABRICATE_NEXT_LAST_RESORT.with(|c| c.set(on));
}

/// Whether the armed fabrication is still pending (the tier has not fired).
#[doc(hidden)]
pub fn fabricate_next_last_resort_pending() -> bool {
    FABRICATE_NEXT_LAST_RESORT.with(std::cell::Cell::get)
}

/// `safeStatePH`.
#[inline]
pub fn safe_state_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> SolverResult<PHState> {
    if FABRICATE_NEXT_LAST_RESORT.with(|c| c.replace(false)) {
        crate::diagnostics::record_state_ph_fallback(
            crate::diagnostics::StatePhFallbackTier::LastResort,
        );
        return Ok(PHState {
            t: 300.0,
            rho: 100.0,
            quality: None,
            mu: 1e-5,
            k: None,
            cp: Some(1000.0),
            phase: crate::fluids::FluidPhase::Supercritical,
        });
    }
    safe_props::safe_state_ph(fluid, p, h, None).map_err(SolverError::from)
}

/// `safeInternalEnergyPH`.
#[inline]
pub fn safe_internal_energy_ph(fluid: &dyn FluidModel, p: f64, h: f64) -> SolverResult<f64> {
    safe_props::safe_internal_energy_ph(fluid, p, h, None).map_err(SolverError::from)
}
