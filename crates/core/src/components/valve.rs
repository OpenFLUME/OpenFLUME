use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, interpolate_schedule};
use crate::dual::Dual;
use crate::js_compat::js_max;
use crate::scalar::Scalar;
use crate::schema::Pair;

/// Valve: effective CdA scales with position, down to a floor that keeps the
/// pressure drop finite at position 0.
///
/// With `leakage` λ set, the floor is λ·C_d A: a closed valve passes the
/// fraction λ of its open flow at the same ΔP, the way seat leakage is rated
/// (ANSI/FCI 70-2-2013, *Control Valve Seat Leakage*, Classes II to IV, as a
/// fraction of rated capacity). Without it the floor is an absolute
/// 1e-9 m², whatever the valve size.
///
/// The floor is all the closed valve needs for a non-singular Jacobian:
/// below the solver's zero-flow threshold ṁ_0 the drop is the secant
/// ΔP = ṁ ṁ_0/(2ρ A_eff²), a finite linear resistance for any A_eff > 0, so
/// the pressure of a node isolated behind closed valves stays determined in a
/// steady solve.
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
    /// Closed-valve leakage λ as a fraction of the open C_d A, in (0, 1).
    pub leakage: Option<f64>,
}

impl Valve {
    pub fn new(area: f64, cd: f64, position: f64, schedule: Option<Vec<Pair>>) -> Self {
        Self {
            area,
            cd,
            position,
            position_schedule: schedule,
            position_override: None,
            leakage: None,
        }
    }

    /// Set the closed-valve leakage fraction (`None`: the 1e-9 m² floor).
    #[must_use]
    pub fn with_leakage(mut self, leakage: Option<f64>) -> Self {
        self.leakage = leakage;
        self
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
        let eff_area = closed_floor_area(self.cd * self.area, pos, self.leakage);
        (mdot * mdot.abs()) / (rho * 2.0 * eff_area * eff_area)
    }
}

/// Effective-area floor \[m²\] of a valve or dynamic check valve without a
/// `leakage` fraction.
pub const CLOSED_FLOOR_AREA: f64 = 1e-9;

/// Effective area \[m²\] of a valve of open area `cd_a` at fractional opening
/// `pos`: `cd_a · max(pos, λ)` with a leakage fraction λ, else
/// `max(cd_a · pos, CLOSED_FLOOR_AREA)`. Shared with `DynamicCheckValve`.
pub(crate) fn closed_floor_area(cd_a: f64, pos: f64, leakage: Option<f64>) -> f64 {
    match leakage {
        Some(l) => cd_a * js_max(pos, l),
        None => js_max(cd_a * pos, CLOSED_FLOOR_AREA),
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
