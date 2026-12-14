use std::any::Any;
use std::f64::consts::PI;

use super::friction_factor::{PO_CIRCULAR, darcy_friction_factor};
use super::{BranchComponent, ComponentResult, DropContext};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, SwameeJainClosureParams};
use crate::dual::Dual;
use crate::scalar::Scalar;
use crate::schema::DEFAULT_GRAVITY;

/// Standard-gravity magnitude [m/s²] — the schema default along −z.
pub const STANDARD_GRAVITY: f64 = -DEFAULT_GRAVITY.z;

/// Darcy–Weisbach pipe with Churchill/Swamee–Jain friction factor.
///
/// Optionally tapered (`diameter_out ≠ diameter`): the friction term is then
/// evaluated at the mean diameter/area, and the exposed `area_out` lets the
/// momentum-flux and kinetic-energy terms account for the quasi-1-D area
/// change along the branch (converging/diverging duct segments).
#[derive(Debug, Clone, PartialEq)]
pub struct Pipe {
    pub length: f64,
    pub diameter: f64,
    pub roughness: f64,
    pub elevation_change: f64,
    pub area: f64,
    /// Outlet diameter for tapered pipes; `None` = constant diameter.
    pub diameter_out: Option<f64>,
    /// Outlet flow area (`BranchComponent::area_out`); `None` = constant area.
    pub area_out: Option<f64>,
    /// Swamee–Jain closure constants (default = published values).
    pub friction_params: SwameeJainClosureParams,
    /// Fixed Darcy friction factor override (bypasses the Re-based
    /// correlation when set; 0 = frictionless).
    pub fixed_friction_factor: Option<f64>,
}

impl Pipe {
    pub fn new(length: f64, diameter: f64, roughness: f64) -> Self {
        Self {
            length,
            diameter,
            roughness,
            elevation_change: 0.0,
            area: (PI / 4.0) * diameter * diameter,
            diameter_out: None,
            area_out: None,
            friction_params: DEFAULT_CLOSURE_PARAMS.swamee_jain,
            fixed_friction_factor: None,
        }
    }

    pub fn with_elevation_change(mut self, elevation_change: f64) -> Self {
        self.elevation_change = elevation_change;
        self
    }

    pub fn with_friction_params(mut self, p: SwameeJainClosureParams) -> Self {
        self.friction_params = p;
        self
    }

    pub fn with_fixed_friction_factor(mut self, f: Option<f64>) -> Self {
        self.fixed_friction_factor = f;
        self
    }

    /// A tapered pipe only when `diameter_out` differs from `diameter`.
    pub fn with_diameter_out(mut self, diameter_out: Option<f64>) -> Self {
        if let Some(d) = diameter_out
            && d != self.diameter
        {
            self.diameter_out = Some(d);
            self.area_out = Some((PI / 4.0) * d * d);
        }
        self
    }

    /// Mean diameter for the friction term (= diameter when not tapered).
    pub fn friction_diameter(&self) -> f64 {
        match self.diameter_out {
            None => self.diameter,
            Some(d_out) => 0.5 * (self.diameter + d_out),
        }
    }

    /// Mean flow area for the friction term (= area when not tapered).
    pub fn friction_area(&self) -> f64 {
        if self.diameter_out.is_none() {
            return self.area;
        }
        let d = self.friction_diameter();
        (PI / 4.0) * d * d
    }

    /// `ΔP` for plain numbers or duals.  `rho`/`mu` carry derivatives for the
    /// real-fluid analytic Jacobian (density and viscosity have analytic
    /// partials w.r.t. the seeded unknown); constants reproduce the legacy
    /// mdot-only derivative.
    ///
    /// The TypeScript scalar `pressureDrop` and dual `pressureDropDual`
    /// associate the Re, friction and elevation products differently; each
    /// order is kept on its own path (`S::HAS_DERIVATIVE`) so the residual and
    /// the Jacobian both reproduce TypeScript bit for bit.  With the scalar
    /// order on both paths, two entries of the first Jacobian of
    /// `lox-rp-1-thruster-transient-startup` differed from TypeScript by 1 ulp.
    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, mu: S) -> S {
        let a = self.friction_area();
        let d = self.friction_diameter();
        let v = mdot / (rho * a);
        let re = if S::HAS_DERIVATIVE {
            (rho * d * v.abs()) / mu
        } else {
            (rho * v.abs() * d) / mu
        };

        let f = match self.fixed_friction_factor {
            Some(f) => S::constant(f),
            None => {
                darcy_friction_factor(re, self.roughness / d, &self.friction_params, PO_CIRCULAR)
            }
        };

        if S::HAS_DERIVATIVE {
            let dp_friction = f * (S::constant(self.length / d) * ((rho * (v * v.abs())) / 2.0));
            let dp_elevation = rho * (STANDARD_GRAVITY * self.elevation_change);
            dp_friction + dp_elevation
        } else {
            let dp_friction = (f * (self.length / d) * (rho * v * v.abs())) / 2.0;
            let dp_elevation = rho * STANDARD_GRAVITY * self.elevation_change;
            dp_friction + dp_elevation
        }
    }
}

impl BranchComponent for Pipe {
    fn type_name(&self) -> &'static str {
        "pipe"
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_pipe(&self) -> Option<&Pipe> {
        Some(self)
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
        Some(self.area)
    }

    fn area_out(&self) -> Option<f64> {
        self.area_out
    }

    fn elevation_change(&self) -> f64 {
        self.elevation_change
    }
}
