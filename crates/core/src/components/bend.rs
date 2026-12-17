use std::any::Any;
use std::f64::consts::PI;

use super::friction_factor::{PO_CIRCULAR, darcy_friction_factor};
use super::{BranchComponent, ComponentResult, DropContext};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, SwameeJainClosureParams};
use crate::dual::Dual;
use crate::js_compat::js_pow;
use crate::scalar::Scalar;

/// Bend: K-factor from Idelchik/Crane-style correlation plus arc friction.
///
/// K90 lookup (smooth pipe approximations):
/// ```text
///   r/D = 1   → K90 = 0.24
///   r/D = 1.5 → K90 = 0.19
///   r/D = 2   → K90 = 0.17
///   r/D = 4   → K90 = 0.16
/// ```
/// Interpolated/extrapolated for other r/D.
/// `K_bend = K90 · (angle/90)^0.85`;
/// `K_arc = f · (L_arc / D)` where `L_arc = π D (r/D) (angle/180)`;
/// `ΔP = (K_bend + K_arc) · ρ v² / 2`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bend {
    pub diameter: f64,
    pub angle: f64,
    pub r_over_d: f64,
    pub roughness: f64,
    /// Swamee–Jain closure constants for the arc-friction term (default =
    /// published).
    pub friction_params: SwameeJainClosureParams,
}

impl Bend {
    pub const K90_TABLE: [[f64; 2]; 5] = [
        [1.0, 0.24],
        [1.5, 0.19],
        [2.0, 0.17],
        [4.0, 0.16],
        [6.0, 0.16],
    ];

    pub fn new(diameter: f64, angle: f64, r_over_d: f64, roughness: f64) -> Self {
        Self {
            diameter,
            angle,
            r_over_d,
            roughness,
            friction_params: DEFAULT_CLOSURE_PARAMS.swamee_jain,
        }
    }

    pub fn with_friction_params(mut self, p: SwameeJainClosureParams) -> Self {
        self.friction_params = p;
        self
    }

    pub fn flow_area(&self) -> f64 {
        (PI / 4.0) * self.diameter * self.diameter
    }

    pub fn k90(&self) -> f64 {
        let table = &Self::K90_TABLE;
        let r = self.r_over_d;
        if r <= table[0][0] {
            return table[0][1];
        }
        if r >= table[table.len() - 1][0] {
            return table[table.len() - 1][1];
        }
        for w in table.windows(2) {
            let (a, b) = (w[0], w[1]);
            if r >= a[0] && r <= b[0] {
                let dx = b[0] - a[0];
                let frac = if dx == 0.0 { 0.0 } else { (r - a[0]) / dx };
                return a[1] + frac * (b[1] - a[1]);
            }
        }
        table[table.len() - 1][1]
    }

    /// Darcy friction factor of the arc at Reynolds number `re` (shared with
    /// `Pipe`).
    pub fn friction_factor<S: Scalar>(&self, re: S) -> S {
        darcy_friction_factor(
            re,
            self.roughness / self.diameter,
            &self.friction_params,
            PO_CIRCULAR,
        )
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, mu: S) -> S {
        let a = self.flow_area();
        let v = mdot / (rho * a);
        let re = (rho * v.abs() * self.diameter) / mu;
        let f = self.friction_factor(re);

        let k90 = self.k90();
        let k_bend = k90 * js_pow(self.angle / 90.0, 0.85);
        let l_arc = PI * self.diameter * self.r_over_d * (self.angle / 180.0);
        let k_arc = f * (l_arc / self.diameter);
        let k_total = k_arc + k_bend;

        (k_total * mdot * mdot.abs()) / (rho * 2.0 * a * a)
    }
}

impl BranchComponent for Bend {
    fn type_name(&self) -> &'static str {
        "bend"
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
        mu: f64,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<f64> {
        Ok(self.drop_generic(mdot, rho, mu))
    }

    fn supports_dual(&self) -> bool {
        true
    }

    fn pressure_drop_dual(
        &self,
        mdot: Dual,
        rho: Dual,
        mu: Dual,
        _ctx: &DropContext<'_>,
    ) -> ComponentResult<Dual> {
        Ok(self.drop_generic(mdot, rho, mu))
    }

    fn area(&self) -> Option<f64> {
        Some(self.flow_area())
    }
}
