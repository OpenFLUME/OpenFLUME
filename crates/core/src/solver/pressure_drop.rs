//! Branch pressure-drop wrapper shared by every residual evaluation.
//!
//! The wrapper adds two things on top of the component's own `pressure_drop`:
//!   1. the hydrostatic elevation term ρ·g·Δz, and
//!   2. a zero-flow linearisation — below [`ZERO_FLOW_THRESHOLD`] the friction
//!      part of ΔP is replaced by a straight line through the origin, so
//!      d(ΔP)/dṁ stays finite and the Jacobian is well-conditioned at ṁ ≈ 0.
//!      Components flagged `exact_near_zero_flow` (already smooth at ṁ = 0,
//!      possibly with an intercept, e.g. a capillary pressure) skip it.
//!
//! The scalar and dual wrappers are one function, generic over [`DropScalar`].
//! The only place they differ is the association of the elevation product
//! (`(ρ·g)·Δz` scalar, `ρ·(g·Δz)` dual); both are kept.

use crate::components::heat_exchanger::FlashScalar;
use crate::components::{BranchComponent, ComponentResult, DropContext};
use crate::dual::Dual;
use crate::scalar::Scalar;
use crate::schema::DEFAULT_GRAVITY;

pub const ZERO_FLOW_THRESHOLD: f64 = 1e-7;

/// Standard-gravity magnitude \[m/s²\] — the schema default along −z.
pub const STANDARD_GRAVITY: f64 = -DEFAULT_GRAVITY.z;

/// A [`Scalar`] a component can evaluate its pressure drop in: `f64` calls
/// `pressure_drop`, [`Dual`] calls `pressure_drop_dual`.
pub trait DropScalar: Scalar + FlashScalar {
    fn component_drop(
        comp: &dyn BranchComponent,
        mdot: Self,
        rho: Self,
        mu: Self,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<Self>;
}

impl DropScalar for f64 {
    #[inline]
    fn component_drop(
        comp: &dyn BranchComponent,
        mdot: f64,
        rho: f64,
        mu: f64,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        comp.pressure_drop(mdot, rho, mu, ctx)
    }
}

impl DropScalar for Dual {
    #[inline]
    fn component_drop(
        comp: &dyn BranchComponent,
        mdot: Dual,
        rho: Dual,
        mu: Dual,
        ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        comp.pressure_drop_dual(mdot, rho, mu, ctx)
    }
}

/// `componentPressureDrop` / `componentPressureDropDual`.
pub fn component_pressure_drop<S: DropScalar>(
    mdot: S,
    rho: S,
    mu: S,
    comp: &dyn BranchComponent,
    ctx: &DropContext<'_>,
) -> ComponentResult<S> {
    if comp.exact_near_zero_flow() {
        return S::component_drop(comp, mdot, rho, mu, ctx);
    }
    let abs_m = mdot.abs();
    let elev = comp.elevation_change();
    let elev_dp = if elev == 0.0 {
        S::constant(0.0)
    } else if S::HAS_DERIVATIVE {
        rho * (STANDARD_GRAVITY * elev)
    } else {
        rho * STANDARD_GRAVITY * elev
    };
    if abs_m.value() <= ZERO_FLOW_THRESHOLD {
        let dp_th_total = S::component_drop(comp, S::constant(ZERO_FLOW_THRESHOLD), rho, mu, ctx)?;
        let dp_th_friction = dp_th_total - elev_dp;
        return Ok((dp_th_friction / ZERO_FLOW_THRESHOLD) * mdot + elev_dp);
    }
    S::component_drop(comp, mdot, rho, mu, ctx)
}
