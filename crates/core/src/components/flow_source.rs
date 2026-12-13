use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, interpolate_schedule};
use crate::schema::Pair;

/// Flow source: imposes a specified mass flow rate regardless of ΔP.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowSource {
    pub mass_flow: f64,
    pub mass_flow_schedule: Option<Vec<Pair>>,
    /// Mutable actuation override (`controller_runtime`): when set it WINS
    /// over the base `mass_flow` and any `mass_flow_schedule`.  Mutable by
    /// design — controllers write it between steps without rebuilding the
    /// solver context.
    pub mass_flow_override: Option<f64>,
}

impl FlowSource {
    pub fn new(mass_flow: f64, schedule: Option<Vec<Pair>>) -> Self {
        Self {
            mass_flow,
            mass_flow_schedule: schedule,
            mass_flow_override: None,
        }
    }

    pub fn get_mdot(&self, t: Option<f64>) -> f64 {
        if let Some(o) = self.mass_flow_override {
            return o;
        }
        if let (Some(t), Some(schedule)) = (t, &self.mass_flow_schedule)
            && !schedule.is_empty()
        {
            return interpolate_schedule(schedule, t);
        }
        self.mass_flow
    }
}

impl BranchComponent for FlowSource {
    fn type_name(&self) -> &'static str {
        "flowSource"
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
