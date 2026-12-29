use crate::math::DetMath;
use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::fluids::{FluidModel, FluidModelExt, FluidResult};
use crate::js_compat::js_max;

/// Cavitating venturi for real fluids.
/// Implements the classic cavitating-venturi closure with a smooth transition
/// between the choked (cavitating) and non-cavitating branches.
///
/// Choked branch (`P_down <= Pv`):
///   `mdot = Cd * A * sqrt(2 * rho * (P_up - Pv))`
/// Non-cavitating branch (`P_down > Pv`):
///   `mdot = Cd * A * sqrt(2 * rho * (P_up - P_down))`
///
/// The two expressions are identical at `P_down = Pv`, so the raw switch is
/// already C0 continuous.  A tanh-based blend on the cavitation number
/// `cavNumber = (P_up - P_down) / (P_up - Pv)` with sharpness = 100 (default)
/// smooths the slope discontinuity:
/// `w = 0.5 * (1 + tanh(sharpness * (cavNumber - 1)))` so `w → 1` (choked)
/// when `P_down << Pv` and `w → 0` (non-choked) when `P_down >> Pv`.  At the
/// exact switch point the blended value equals both branches exactly, and the
/// derivative is finite and continuous.
#[derive(Debug, Clone, PartialEq)]
pub struct CavitatingVenturi {
    pub area: f64,
    pub cd: f64,
    pub recovery_factor: f64,
}

impl CavitatingVenturi {
    pub fn new(throat_area: f64, cd: f64, recovery_factor: f64) -> Self {
        Self {
            area: throat_area,
            cd,
            recovery_factor,
        }
    }

    /// Mass flow \[kg/s\].  A fluid without a vapor pressure
    /// ([`FluidModel::has_vapor_pressure`]) yields 0; a failed
    /// vapor-pressure or density evaluation is an `Err`.  `P_v` is the vapor
    /// pressure of the fluid's condensable at the inlet temperature
    /// ([`FluidModel::vapor_pressure`]).
    pub fn mass_flow(
        &self,
        p_up: f64,
        p_down: f64,
        t_up: f64,
        fluid: &dyn FluidModel,
    ) -> FluidResult<f64> {
        if p_up <= 0.0 || t_up <= 0.0 {
            return Ok(0.0);
        }
        if !fluid.has_vapor_pressure() {
            return Ok(0.0);
        }

        let pv = fluid.vapor_pressure(t_up)?;
        let rho = fluid.density(p_up, t_up)?;
        let dp = p_up - p_down;
        let dp_cav = p_up - pv;

        // No forward flow
        if dp <= 0.0 {
            return Ok(0.0);
        }

        // If upstream is already at or below vapor pressure, no cavitation
        // possible; fall back to standard incompressible orifice formula.
        if dp_cav <= 0.0 {
            return Ok(self.cd * self.area * (2.0 * rho * dp).sqrt());
        }

        let mdot_choked = self.cd * self.area * (2.0 * rho * dp_cav).sqrt();
        let mdot_unchoked = self.cd * self.area * (2.0 * rho * dp).sqrt();

        // With recoveryFactor = 0.0 the diffuser recovers no pressure, so the
        // throat pressure equals the downstream pressure and choking only
        // occurs when pDown < Pv (legacy/simple-orifice behaviour).  With
        // recoveryFactor > 0.0 the diffuser recovers a fraction of the
        // available head, so the critical downstream pressure at which the
        // throat first reaches Pv is raised above Pv.  recoveryFactor = 1.0
        // means the diffuser recovers the full available head and the flow is
        // always choked whenever pUp > Pv.
        let p_crit = self.recovery_factor * p_up + (1.0 - self.recovery_factor) * pv;
        let cav_number = (p_crit - p_down) / js_max(dp_cav, 1e-12);

        // Smooth blend based on cavitation number
        let sharpness = 100.0;
        let blend = 0.5 * (1.0 + (sharpness * cav_number).dtanh());
        Ok((1.0 - blend) * mdot_unchoked + blend * mdot_choked)
    }
}

impl BranchComponent for CavitatingVenturi {
    fn type_name(&self) -> &'static str {
        "cavitatingVenturi"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        _mdot: f64,
        _rho: f64,
        _mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(0.0)
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
