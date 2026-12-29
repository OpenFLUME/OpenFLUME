use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;
use crate::solver::pressure_drop::ZERO_FLOW_THRESHOLD;

/// Reverse-blocking resistance R₀ \[Pa/(kg/s)\]: reverse flow leaks
/// ΔP/R₀, 1e-11 kg/s per pascal of reverse drop. A numerical regularization,
/// not seat leakage: exact blocking (ṁ = 0 for any reverse drop) leaves the
/// steady pressure of a dead leg behind a blocking valve undetermined, and
/// whether the valve blocks is known only at the solution, so validation
/// cannot refuse that model ahead of the solve.
const R_BLOCK: f64 = 1e11;

/// Check valve: an orifice in forward flow; reverse flow meets the orifice law
/// plus a very large linear resistance.
///
/// ```text
///   ṁ ≥ 0:  ΔP = C ṁ²                (C ṁ_0 ṁ below ṁ_0)
///   ṁ < 0:  ΔP = C ṁ|ṁ| + R₀ ṁ
/// ```
///
/// with C = 1/(2ρ(C_d A)²) and ṁ_0 the solver's zero-flow threshold. The
/// switch is the sign of ṁ, so it has no flow scale of its own: any forward
/// flow is the orifice flow. ΔP(ṁ) is continuous and strictly increasing, so
/// the momentum row has one root, and its slope is positive on both sides of
/// zero (C ṁ_0 forward, R₀ reverse), so the Jacobian stays non-singular at
/// ṁ = 0. Below ṁ_0 the forward branch is the same zero-flow secant the solver
/// applies to every other branch; the valve does it itself
/// (`exact_near_zero_flow`) because the solver's secant is taken at +ṁ_0 and
/// would replace the reverse blocking with the forward slope.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckValve {
    pub area: f64,
    pub cd: f64,
}

impl CheckValve {
    pub fn new(area: f64, cd: f64) -> Self {
        Self { area, cd }
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S) -> S {
        let cd_a = self.cd * self.area;
        let c = (rho * 2.0 * cd_a * cd_a).rdiv(1.0);
        if mdot.value() >= 0.0 {
            if mdot.value() <= ZERO_FLOW_THRESHOLD {
                c * ZERO_FLOW_THRESHOLD * mdot
            } else {
                c * mdot * mdot
            }
        } else {
            c * mdot * mdot.abs() + mdot * R_BLOCK
        }
    }
}

impl BranchComponent for CheckValve {
    fn type_name(&self) -> &'static str {
        "checkValve"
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
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(self.drop_generic(mdot, rho))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        _mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.drop_generic(mdot, rho))
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }

    fn exact_near_zero_flow(&self) -> bool {
        true
    }
}
