use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, interpolate_schedule};
use crate::dual::Dual;
use crate::js_compat::js_max;
use crate::scalar::Scalar;
use crate::schema::Pair;

/// Valve: effective CdA scales with position.
///
/// Open, the drop is the orifice law ΔP = ṁ|ṁ|/(2ρ(C_d A·pos)²). At
/// position 0 the valve is shut and passes no flow: its momentum row is
/// ṁ = 0 ([`BranchComponent::closed`]). The row is the pos → 0 limit of the
/// orifice row multiplied by pos², and a Newton step is invariant under a
/// constant row scaling (Deuflhard, *Newton Methods for Nonlinear Problems*,
/// Springer 2004, §1.2), so the closed row continues the open family without
/// a singular Jacobian at pos = 0.
///
/// ρ is the density of the pressure-upstream node, the state that enters the
/// seat. A two-phase upstream node takes the homogeneous-equilibrium law of
/// the [`Orifice`](super::Orifice) at the effective area, choked at the
/// critical flux.
///
/// With `leakage` λ set the valve never shuts: closed, its effective area is
/// λ·C_d A and it passes the fraction λ of its open flow at the same ΔP, the
/// way seat leakage is rated (ANSI/FCI 70-2-2013, *Control Valve Seat
/// Leakage*, Classes II to IV, as a fraction of rated capacity).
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

    /// Set the closed-valve leakage fraction (`None`: a closed valve is shut).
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

    /// Effective C_d A \[m²\] at time `t`: `C_d A · max(pos, λ)` with a leakage fraction λ, else
    /// `C_d A · pos`.
    #[must_use]
    pub fn effective_cd_a(&self, t: Option<f64>) -> f64 {
        effective_area(self.cd * self.area, self.get_position(t), self.leakage)
    }

    /// The orifice drop at the effective area. Unbounded when the valve is
    /// [`closed`](BranchComponent::closed): the solver then uses the ṁ = 0
    /// row instead.
    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, t: Option<f64>) -> S {
        let pos = self.get_position(t);
        let eff_area = effective_area(self.cd * self.area, pos, self.leakage);
        (mdot * mdot.abs()) / (rho * 2.0 * eff_area * eff_area)
    }
}

/// Effective area \[m²\] of a valve of open area `cd_a` at fractional opening
/// `pos`: `cd_a · max(pos, λ)` with a leakage fraction λ, else `cd_a · pos`.
/// Shared with `DynamicCheckValve`.
pub(crate) fn effective_area(cd_a: f64, pos: f64, leakage: Option<f64>) -> f64 {
    match leakage {
        Some(l) => cd_a * js_max(pos, l),
        None => cd_a * pos,
    }
}

/// Whether a valve of open area `cd_a` at opening `pos` is shut: no
/// `leakage`, and an effective area that is zero or whose square, the
/// orifice law's denominator, underflows to zero.
pub(crate) fn shut(cd_a: f64, pos: f64, leakage: Option<f64>) -> bool {
    let a = effective_area(cd_a, pos, leakage);
    leakage.is_none() && !(a > 0.0 && a * a > 0.0)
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

    fn closed(&self, t: Option<f64>) -> bool {
        shut(self.cd * self.area, self.get_position(t), self.leakage)
    }

    /// Shut at t = 0, the valve's flow is known: 0.
    fn default_initial_mdot(&self) -> Option<f64> {
        self.closed(Some(0.0)).then_some(0.0)
    }
}
