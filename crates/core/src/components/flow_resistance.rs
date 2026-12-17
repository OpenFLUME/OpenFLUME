use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;

/// Generic K-factor resistance: `ΔP = K·ṁ·|ṁ| / (2 ρ A²)`.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowResistance {
    pub k: f64,
    pub area: f64,
}

impl FlowResistance {
    pub fn new(k: f64, area: f64) -> Self {
        Self { k, area }
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S) -> S {
        (mdot * self.k * mdot.abs()) / (rho * 2.0 * self.area * self.area)
    }
}

impl BranchComponent for FlowResistance {
    fn type_name(&self) -> &'static str {
        "resistance"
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
