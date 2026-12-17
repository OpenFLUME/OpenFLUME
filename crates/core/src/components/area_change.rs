use std::any::Any;

use super::{BranchComponent, ComponentResult, DropContext, EndAreas};
use crate::dual::Dual;
use crate::js_compat::{js_max, js_pow};
use crate::scalar::Scalar;

/// Area change: sudden expansion or contraction.
///
/// * Expansion (`A_out > A_in`): `K = (1 − A_in/A_out)²` on inlet velocity.
/// * Contraction (`A_out < A_in`): `K ≈ 0.5(1 − A_out/A_in)^0.75` on outlet
///   velocity.
///
/// Direction-aware: reversed flow swaps inlet/outlet roles, and the whole ΔP
/// (reversible + loss) changes sign with ṁ, so `ΔP(−ṁ)` on the declared
/// geometry equals `−ΔP(ṁ)` on the mirrored geometry.
///
/// ```text
///   ΔP = P_from − P_to = ṁ|ṁ|/(2ρ)·(1/A_out² − 1/A_in²) + K ṁ|ṁ|/(2ρ A_ref²)
/// ```
///
/// with `A_in`/`A_out` the PHYSICAL inlet/outlet for the current flow
/// direction.
///
/// The reversible (Bernoulli) term is part of this component, so it exposes no
/// `area_out`: the `settings.momentumFlux` acceleration term sees a
/// constant-area branch (`A = max(A_in, A_out)`) and adds only the
/// density-change acceleration, never a second area-change term.  The true end
/// areas are given to the kinetic-energy terms through `end_areas`.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaChange {
    pub area_in: f64,
    /// Declared outlet (`to`-end) area.  Deliberately not exposed as
    /// `area_out`: `BranchComponent::area_out` marks a taper for the
    /// momentum-flux term.
    pub outlet_area: f64,
}

impl AreaChange {
    pub fn new(area_in: f64, area_out: f64) -> Self {
        Self {
            area_in,
            outlet_area: area_out,
        }
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S) -> S {
        let forward = mdot.value() >= 0.0;
        let a_in = if forward {
            self.area_in
        } else {
            self.outlet_area
        };
        let a_out = if forward {
            self.outlet_area
        } else {
            self.area_in
        };

        if a_out == a_in {
            return S::constant(0.0);
        }

        let mm = mdot * mdot.abs();
        // Reversible Bernoulli change, signed with the flow:
        // P_in − P_out = ρ/2·(v_out² − v_in²), and P_from − P_to = ±(P_in − P_out).
        let bernoulli_dp = (mm / (rho * 2.0)) * (1.0 / (a_out * a_out) - 1.0 / (a_in * a_in));

        let loss_dp = if a_out > a_in {
            // Sudden expansion: Borda–Carnot loss on inlet velocity
            let r = 1.0 - a_in / a_out;
            let k = r * r;
            (mm * k) / (rho * 2.0 * a_in * a_in)
        } else {
            // Sudden contraction: loss on outlet velocity
            let k = 0.5 * js_pow(1.0 - a_out / a_in, 0.75);
            (mm * k) / (rho * 2.0 * a_out * a_out)
        };

        bernoulli_dp + loss_dp
    }
}

impl BranchComponent for AreaChange {
    fn type_name(&self) -> &'static str {
        "areaChange"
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
        Some(js_max(self.area_in, self.outlet_area))
    }

    fn end_areas(&self) -> Option<EndAreas> {
        Some(EndAreas {
            from: self.area_in,
            to: self.outlet_area,
        })
    }
}
