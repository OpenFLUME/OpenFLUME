use std::any::Any;

use super::valve::{effective_area, shut};
use super::{BranchComponent, ComponentResult, ComponentSnapshot, DropContext};
use crate::dual::Dual;
use crate::js_compat::{js_max, js_min};
use crate::scalar::Scalar;

/// Dynamic (spring-mass) check valve: the poppet position is a genuine
/// mechanical degree of freedom advanced by a linear spring-mass-damper ODE,
/// not an algebraic function of the instantaneous flow direction (contrast
/// with `CheckValve`, which is a smooth-but-instantaneous direction switch).
///
/// ```text
///   m x'' + c x' + k x = (pFrom - pTo) * discArea - preload,   x in [0, stroke]
/// ```
///
/// `preload` is the spring's closing force at x = 0 (sets the cracking
/// pressure ≈ preload / discArea, the ΔP at which the net force first turns
/// positive). `position = x / stroke` in [0, 1] then drives the same
/// effective-CdA orifice relation as Valve. A seated poppet (x = 0) without
/// `leakage` passes no flow, the shut valve of `Valve`: its momentum row is
/// ṁ = 0. With `leakage` λ the seated poppet passes λ of its open flow.
///
/// The ODE is integrated by `advance_state` — semi-implicit (symplectic)
/// Euler with an inelastic hard stop at x = 0 and x = stroke — ONCE PER
/// ACCEPTED transient step, using the pressure differential of the step just
/// solved. It is never touched during the Newton solve itself:
/// `pressure_drop*` must stay pure functions of their arguments at every trial
/// iterate and FD perturbation, so `position` is a frozen constant for the
/// whole step — exactly the discipline Valve uses for `position_override`.
/// This is a one-step-lagged (explicit) coupling between the mechanical and
/// fluid states, standard for lumped valve-dynamics models; it can
/// occasionally show one step of reverse-flow leakage right before the valve
/// slams shut, which is physically the "water hammer" precursor real check
/// valves exhibit, not a modeling bug.
///
/// Steady-state solves (and the very first transient step) never call
/// `advance_state`, so `position` simply holds `initial_position` for the
/// whole solve — a fixed-position valve, exactly like Valve with a constant
/// position. Model a transient to see opening lag, slam-shut and chatter.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCheckValve {
    pub area: f64,
    pub cd: f64,
    pub disc_area: f64,
    pub mass: f64,
    pub spring_rate: f64,
    pub preload: f64,
    pub damping: f64,
    pub stroke: f64,
    /// Poppet travel \[m\]: 0 = seated/closed, `stroke` = fully open. Mutable —
    /// `advance_state` integrates it once per accepted transient step.
    pub x: f64,
    /// Poppet velocity \[m/s\]. Mutable, same lifecycle as `x`.
    pub v: f64,
    /// Seated-poppet leakage as a fraction of the open C_d A, in (0, 1).
    pub leakage: Option<f64>,
}

/// Value copy of the poppet state ([`BranchComponent::snapshot_state`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoppetState {
    pub x: f64,
    pub v: f64,
}

impl DynamicCheckValve {
    /// `disc_area` defaults to `area` (the orifice/seat area).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        area: f64,
        cd: f64,
        mass: f64,
        spring_rate: f64,
        preload: f64,
        damping: f64,
        stroke: f64,
        disc_area: Option<f64>,
        initial_position: f64,
    ) -> Self {
        Self {
            area,
            cd,
            disc_area: disc_area.unwrap_or(area),
            mass,
            spring_rate,
            preload,
            damping,
            stroke,
            x: js_min(stroke, js_max(0.0, initial_position * stroke)),
            v: 0.0,
            leakage: None,
        }
    }

    /// Set the seated-poppet leakage fraction (`None`: a seated poppet seals).
    #[must_use]
    pub fn with_leakage(mut self, leakage: Option<f64>) -> Self {
        self.leakage = leakage;
        self
    }

    /// Fractional opening in [0, 1], read by `pressure_drop`.
    pub fn position(&self) -> f64 {
        if self.stroke > 0.0 {
            self.x / self.stroke
        } else {
            0.0
        }
    }

    /// The orifice drop at the effective area; unbounded when the poppet is
    /// seated without `leakage` ([`BranchComponent::closed`]).
    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S) -> S {
        let eff_area = effective_area(self.cd * self.area, self.position(), self.leakage);
        (mdot * mdot.abs()) / (rho * 2.0 * eff_area * eff_area)
    }
}

impl BranchComponent for DynamicCheckValve {
    fn type_name(&self) -> &'static str {
        "dynamicCheckValve"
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

    fn closed(&self, _t: Option<f64>) -> bool {
        shut(self.cd * self.area, self.position(), self.leakage)
    }

    /// Seated at the start, the valve's flow is known: 0.
    fn default_initial_mdot(&self) -> Option<f64> {
        self.closed(None).then_some(0.0)
    }

    fn is_stateful(&self) -> bool {
        true
    }

    /// Advance the poppet ODE by one ACCEPTED transient step of size `dt`,
    /// using the pressure differential of the step just solved. `mdot` is
    /// accepted for signature symmetry with other stateful-component models
    /// (e.g. a future flow-force term) but this simple model is driven purely
    /// by the static pressure force on the disc.
    fn advance_state(&mut self, dt: f64, _mdot: f64, p_from: f64, p_to: f64) {
        let dp = p_from - p_to;
        let f_net =
            dp * self.disc_area - self.preload - self.spring_rate * self.x - self.damping * self.v;
        let mut v_new = self.v + (f_net / self.mass) * dt;
        let mut x_new = self.x + v_new * dt;
        if x_new <= 0.0 {
            x_new = 0.0;
            if v_new < 0.0 {
                v_new = 0.0;
            }
        } else if x_new >= self.stroke {
            x_new = self.stroke;
            if v_new > 0.0 {
                v_new = 0.0;
            }
        }
        self.x = x_new;
        self.v = v_new;
    }

    fn snapshot_state(&self) -> Option<ComponentSnapshot> {
        Some(Box::new(PoppetState {
            x: self.x,
            v: self.v,
        }))
    }

    fn restore_state(&mut self, snapshot: &(dyn Any + Send + Sync)) {
        if let Some(s) = snapshot.downcast_ref::<PoppetState>() {
            self.x = s.x;
            self.v = s.v;
        }
    }

    /// Fractional opening: the quantity whose intra-step motion (slam-shut,
    /// chatter) the adaptive controller must resolve.
    fn dynamic_state(&self) -> Vec<f64> {
        vec![self.position()]
    }
}
