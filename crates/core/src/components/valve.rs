use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, interpolate_schedule};
use crate::dual::Dual;
use crate::js_compat::js_max;
use crate::scalar::Scalar;
use crate::schema::Pair;

/// Valve: effective CdA scales with position; position = 0 uses a floor area
/// so the Jacobian stays non-singular.
#[derive(Debug, Clone, PartialEq)]
pub struct Valve {
    pub area: f64,
    pub cd: f64,
    pub position: f64,
    pub position_schedule: Option<Vec<Pair>>,
    /// Mutable actuation override (`controller_runtime`): when set it WINS
    /// over the base `position` and any `position_schedule`.  Mutable by
    /// design — controllers write it between steps without rebuilding the
    /// solver context.
    pub position_override: Option<f64>,
}

impl Valve {
    pub fn new(area: f64, cd: f64, position: f64, schedule: Option<Vec<Pair>>) -> Self {
        Self {
            area,
            cd,
            position,
            position_schedule: schedule,
            position_override: None,
        }
    }

    pub fn get_position(&self, t: Option<f64>) -> f64 {
        if let Some(o) = self.position_override {
            return o;
        }
        if let (Some(t), Some(schedule)) = (t, &self.position_schedule)
            && !schedule.is_empty()
        {
            return interpolate_schedule(schedule, t);
        }
        self.position
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, t: Option<f64>) -> S {
        let pos = self.get_position(t);
        let eff_area = js_max(self.cd * self.area * pos, 1e-9);
        (mdot * mdot.abs()) / (rho * 2.0 * eff_area * eff_area)
    }
}

impl BranchComponent for Valve {
    fn type_name(&self) -> &'static str {
        "valve"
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
        Ok(self.drop_generic(mdot, rho, ctx.t))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        _mu: Dual,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.drop_generic(mdot, rho, ctx.t))
    }

    fn area(&self) -> Option<f64> {
        Some(self.area)
    }
}
