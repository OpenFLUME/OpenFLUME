use crate::math::DetMath;
use std::any::Any;

use super::friction_factor::smoothstep;
use super::{BranchComponent, ComponentResult, DropContext};
use crate::js_compat::js_max;

/// Relief valve: closed below `crack_pressure`, smooth opening to
/// `full_open_pressure`, plus smooth check-valve reverse blocking.
/// Effective CdA = Cd · A · smoothstep(crack, fullOpen, ΔP) with a floor for
/// the Jacobian.  Scalar-only (no dual path; the solver uses its FD column).
#[derive(Debug, Clone, PartialEq)]
pub struct ReliefValve {
    pub crack_pressure: f64,
    pub full_open_pressure: f64,
    pub area: f64,
    pub cd: f64,
}

impl ReliefValve {
    pub fn new(crack_pressure: f64, full_open_pressure: f64, area: f64, cd: f64) -> Self {
        Self {
            crack_pressure,
            full_open_pressure,
            area,
            cd,
        }
    }
}

impl BranchComponent for ReliefValve {
    fn type_name(&self) -> &'static str {
        "reliefValve"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn pressure_drop(
        &self,
        mdot: f64,
        rho: f64,
        _mu: f64,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        let cd_a_full = self.cd * self.area;

        let frac = if let (Some(p_from), Some(p_to)) = (ctx.p_from, ctx.p_to) {
            let dp = p_from - p_to;
            smoothstep(self.crack_pressure, self.full_open_pressure, dp)
        } else {
            // Fallback: use mdot sign as proxy (not called in normal solver path)
            if mdot >= 0.0 { 1.0 } else { 0.0 }
        };

        let cd_a_eff = js_max(cd_a_full * frac, 1e-12);

        // Check-valve reverse blocking
        let eps = 1e-3;
        let r0 = 1e11;
        let s = 0.5 * (1.0 + (mdot / eps).dtanh());
        let r = r0 * (1.0 - s);

        Ok((mdot * mdot.abs()) / (2.0 * rho * cd_a_eff * cd_a_eff) + r * mdot)
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
