use crate::math::DetMath;
use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::js_compat::{js_max, js_min};

/// Regulator: an ideal (zero-droop) pressure regulator with three states.
///
/// * **Regulating**: ṁ > 0 and the outlet sits on the set point.
/// * **Locked up**: the outlet is above the set point, the valve is shut and
///   ṁ = 0. The outlet pressure floats with whatever is downstream.
/// * **Wide open**: the supply cannot hold the set point, so the regulator is
///   an orifice of `max_cd_a`.
///
/// Residual form, with inlet and outlet taken from the branch orientation:
///
/// ```text
///   P_out − softmin(P_eff, P_in − ΔP_orifice(ṁ, maxCdA)) = 0
///   P_eff = max(P_set, P_out − P_set · ṁ/ṁ*),   ṁ* = maxCdA·√(2ρ P_set)
/// ```
///
/// `P_eff` encodes the lockup complementarity 0 ≤ ṁ ⟂ (P_out − P_set) ≥ 0
/// (Cottle, Pang and Stone, *The Linear Complementarity Problem*, 1992,
/// §1.1) as a min-function row: while P_out − P_set < P_set·ṁ/ṁ* the row is
/// the set-point row, otherwise it reduces to P_set·ṁ/ṁ* = 0. ṁ* is the flow
/// of the fully open valve across a drop equal to the set pressure, so
/// P_set/ṁ* is the secant resistance of the open valve and the locked row has
/// an O(1) scaled derivative in ṁ. The solution set does not depend on that
/// scale, only the conditioning of the locked row does.
///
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

    /// Momentum residual \[Pa\]. `p_up` and `p_down` follow the flow
    /// direction (the solver's upstream convention): for ṁ ≥ 0 they are the
    /// inlet and outlet, for ṁ < 0 the outlet and inlet. `rho` is the
    /// upstream density \[kg/m³\].
    pub fn residual(&self, mdot: f64, rho: f64, p_up: f64, p_down: f64) -> f64 {
        let (p_in, p_out) = if mdot >= 0.0 {
            (p_up, p_down)
        } else {
            (p_down, p_up)
        };
        let dp_orifice = (mdot * mdot.abs()) / (2.0 * rho * self.max_cd_a * self.max_cd_a);
        let mdot_star = self.max_cd_a * (2.0 * rho * self.set_pressure).sqrt();
        let lockup = p_out - self.set_pressure * (mdot / mdot_star);
        let p_eff = js_max(self.set_pressure, lockup);
        let target_p_out = self.softmin(p_eff, p_in - dp_orifice);
        p_out - target_p_out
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
