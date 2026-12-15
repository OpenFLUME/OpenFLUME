use crate::math::DetMath;
use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::js_compat::js_min;

/// Regulator: holds downstream pressure at `set_pressure` using a smooth min.
/// Residual form: `P_down − softmin(P_set, P_up − ΔP_orifice(ṁ, maxCdA)) = 0`.
/// Softmin sharpness α = 100 (transition width ≈ 0.04 in pressure units).
#[derive(Debug, Clone, PartialEq)]
pub struct Regulator {
    pub set_pressure: f64,
    pub max_cd_a: f64,
    alpha: f64,
}

impl Regulator {
    pub fn new(set_pressure: f64, max_cd_a: f64) -> Self {
        Self::with_alpha(set_pressure, max_cd_a, 100.0)
    }

    pub fn with_alpha(set_pressure: f64, max_cd_a: f64, alpha: f64) -> Self {
        Self {
            set_pressure,
            max_cd_a,
            alpha,
        }
    }

    fn softmin(&self, a: f64, b: f64) -> f64 {
        let alpha = self.alpha;
        let m = js_min(a, b);
        m - ((-alpha * (a - m)).dexp() + (-alpha * (b - m)).dexp()).dln() / alpha
    }

    pub fn residual(&self, mdot: f64, rho: f64, p_up: f64, p_down: f64) -> f64 {
        let dp_orifice = (mdot * mdot.abs()) / (2.0 * rho * self.max_cd_a * self.max_cd_a);
        let target_p_down = self.softmin(self.set_pressure, p_up - dp_orifice);
        p_down - target_p_down
    }
}

impl BranchComponent for Regulator {
    fn type_name(&self) -> &'static str {
        "regulator"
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
        Some(1.0)
    }
}
