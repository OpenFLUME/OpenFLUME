use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;

/// Check valve: orifice-like forward; reverse flow blocked via a smooth huge
/// linear resistance.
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
        let eps = 1e-3;
        let r0 = 1e11;
        let s = ((mdot / eps).tanh() + 1.0) * 0.5;
        let r = s.rsub(1.0) * r0;
        c * mdot * mdot.abs() + r * mdot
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
}
