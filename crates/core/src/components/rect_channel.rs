use crate::math::DetMath;
use std::any::Any;
use std::f64::consts::PI;

use super::friction_factor::{RE_LAMINAR, darcy_friction_factor};
use super::pipe::STANDARD_GRAVITY;
use super::{BranchComponent, ComponentResult, DropContext};
use crate::closure_params::{DEFAULT_CLOSURE_PARAMS, SwameeJainClosureParams};
use crate::dual::Dual;
use crate::js_compat::{js_max, js_min, js_pow};
use crate::scalar::Scalar;

/// Odd-term cap for the rectangular-duct series (terms fall as 1/n⁵; the loop
/// stops far earlier once a term is below 1e-16 of the sum).
const SERIES_MAX_TERMS: usize = 200;

/// Shape factor F(α) of fully developed laminar flow in a rectangular duct,
/// from the exact Fourier-series solution of the Poisson equation (Boussinesq;
/// White, *Viscous Fluid Flow*, eq. 3-48; Bruus, *Theoretical Microfluidics*,
/// eq. 3.56):
///
/// ```text
///   Q = a³ b ΔP / (12 μ L) · F,
///   F = 1 − (192 a)/(π⁵ b) · Σ_{n odd} tanh(n π b / 2a) / n⁵,
/// ```
///
/// with `a = min(w, h)` and `b = max(w, h)`.  `F → 1` for parallel plates
/// (`a/b → 0`) and `F ≈ 0.4217` for a square duct.  The series is summed to
/// machine precision, NOT truncated to its first term (the common one-term
/// approximation is 0.2 % off at α = 1).
pub fn rect_shape_factor(width: f64, height: f64) -> f64 {
    let a = js_min(width, height);
    let b = js_max(width, height);
    let mut sum = 0.0;
    for k in 0..SERIES_MAX_TERMS {
        let n = (2 * k + 1) as f64;
        let term = ((n * PI * b) / (2.0 * a)).dtanh() / js_pow(n, 5.0);
        sum += term;
        if term < 1e-16 * sum {
            break;
        }
    }
    1.0 - ((192.0 * a) / (js_pow(PI, 5.0) * b)) * sum
}

/// Hydraulic diameter `D_h = 4A/P = 2wh/(w + h)` \[m\].
pub fn rect_hydraulic_diameter(width: f64, height: f64) -> f64 {
    (2.0 * width * height) / (width + height)
}

/// Laminar Poiseuille number `Po = f_Darcy · Re_Dh` of a rectangular duct,
/// derived from the exact series: `Po = 24 D_h² / (a² F)`.
/// Limits: 96 (parallel plates), 56.91 (square).
pub fn rect_poiseuille_number(width: f64, height: f64) -> f64 {
    let a = js_min(width, height);
    let dh = rect_hydraulic_diameter(width, height);
    (24.0 * dh * dh) / (a * a * rect_shape_factor(width, height))
}

/// Exact laminar hydraulic resistance `R = ΔP/Q` [Pa·s/m³] of a rectangular
/// channel: `R = 12 μ L / (a³ b F)`.  Generic in μ so a viscosity carrying a
/// derivative stays exact (the geometry factor is a constant).
pub fn rect_laminar_resistance_generic<S: Scalar>(
    width: f64,
    height: f64,
    length: f64,
    mu: S,
) -> S {
    let a = js_min(width, height);
    let b = js_max(width, height);
    (mu * 12.0 * length) / (a * a * a * b * rect_shape_factor(width, height))
}

/// [`rect_laminar_resistance_generic`] for a plain viscosity.
pub fn rect_laminar_resistance(width: f64, height: f64, length: f64, mu: f64) -> f64 {
    rect_laminar_resistance_generic(width, height, length, mu)
}

/// Precomputed cross-section constants shared by `RectChannel` and
/// `CapillaryChannel`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectSection {
    pub width: f64,
    pub height: f64,
    pub area: f64,
    pub hydraulic_diameter: f64,
    pub poiseuille: f64,
}

pub fn rect_section(width: f64, height: f64) -> RectSection {
    RectSection {
        width,
        height,
        area: width * height,
        hydraulic_diameter: rect_hydraulic_diameter(width, height),
        poiseuille: rect_poiseuille_number(width, height),
    }
}

/// Frictional pressure drop \[Pa\] of a liquid column of length `length` in a
/// rectangular section, signed with ṁ.
///
/// Laminar (`Re_Dh < RE_LAMINAR`): the exact linear law
/// `ΔP = Po μ L V / (2 D_h²) = R_lam · Q`, evaluated directly — NOT through
/// `f = Po/Re`, whose Re floor would make the law spuriously quadratic at the
/// very small Reynolds numbers routine in microchannels (`Re ≪ 1e-6` for slow
/// capillary fronts).  Transitional/turbulent: `f(Re)` from
/// [`darcy_friction_factor`] with the duct's own Po in the laminar limb
/// (Swamee–Jain on `D_h` above `RE_TURBULENT`, the standard
/// hydraulic-diameter approximation for non-circular ducts).  The two limbs
/// agree in value at `Re = RE_LAMINAR`.
///
/// The TypeScript has a scalar and a dual twin with identical branching on the
/// primal; this is the single generic form (scalar operation order).
pub fn rect_friction_drop<S: Scalar>(
    s: &RectSection,
    length: f64,
    roughness: f64,
    sj: &SwameeJainClosureParams,
    mdot: S,
    rho: S,
    mu: S,
) -> S {
    if length <= 0.0 {
        return S::constant(0.0);
    }
    let d = s.hydraulic_diameter;
    let v = mdot / (rho * s.area);
    let re = (rho * v.abs() * d) / mu;
    if re.value() < RE_LAMINAR {
        return (mu * s.poiseuille * length * v) / (2.0 * d * d);
    }
    let f = darcy_friction_factor(re, roughness / d, sj, s.poiseuille);
    (f * (length / d) * (rho * v * v.abs())) / 2.0
}

/// Straight rectangular channel — the standard cross-section of
/// soft-lithography (PDMS), etched-glass and milled microfluidic chips.
///
/// Fully developed flow with the exact laminar resistance (see
/// [`rect_shape_factor`]), a smooth blend to Swamee–Jain on D_h for Re > 2300,
/// and an optional hydrostatic term ρ g Δz.  Entrance-length effects are not
/// modelled: the developing length `L_e ≈ 0.06 Re D_h` is a vanishing fraction
/// of the channel at the `Re ≲ 10` typical of microfluidics.
#[derive(Debug, Clone, PartialEq)]
pub struct RectChannel {
    pub width: f64,
    pub height: f64,
    pub length: f64,
    pub roughness: f64,
    pub elevation_change: f64,
    pub area: f64,
    pub hydraulic_diameter: f64,
    /// Laminar f·Re for this aspect ratio.
    pub poiseuille: f64,
    pub friction_params: SwameeJainClosureParams,
    section: RectSection,
}

impl RectChannel {
    /// Laminar flow guess: the network default (0.1 kg/s) sits at Re ~ 1e9 in
    /// a microchannel, far from the linear regime.
    pub const DEFAULT_INITIAL_MDOT: f64 = 1e-9;

    pub fn new(width: f64, height: f64, length: f64) -> Self {
        let section = rect_section(width, height);
        Self {
            width,
            height,
            length,
            roughness: 0.0,
            elevation_change: 0.0,
            area: section.area,
            hydraulic_diameter: section.hydraulic_diameter,
            poiseuille: section.poiseuille,
            friction_params: DEFAULT_CLOSURE_PARAMS.swamee_jain,
            section,
        }
    }

    pub fn with_roughness(mut self, roughness: f64) -> Self {
        self.roughness = roughness;
        self
    }

    pub fn with_elevation_change(mut self, elevation_change: f64) -> Self {
        self.elevation_change = elevation_change;
        self
    }

    pub fn with_friction_params(mut self, p: SwameeJainClosureParams) -> Self {
        self.friction_params = p;
        self
    }

    /// Exact laminar resistance ΔP/Q [Pa·s/m³] at viscosity μ.
    pub fn laminar_resistance(&self, mu: f64) -> f64 {
        rect_laminar_resistance(self.width, self.height, self.length, mu)
    }

    pub fn drop_generic<S: Scalar>(&self, mdot: S, rho: S, mu: S) -> S {
        rect_friction_drop(
            &self.section,
            self.length,
            self.roughness,
            &self.friction_params,
            mdot,
            rho,
            mu,
        ) + rho * STANDARD_GRAVITY * self.elevation_change
    }
}

impl BranchComponent for RectChannel {
    fn type_name(&self) -> &'static str {
        "rectChannel"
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
        Some(self.area)
    }

    fn hydraulic_diameter(&self) -> Option<f64> {
        Some(self.hydraulic_diameter)
    }

    fn default_initial_mdot(&self) -> Option<f64> {
        Some(Self::DEFAULT_INITIAL_MDOT)
    }

    /// Laminar law is linear (finite slope, intercept from capillarity or
    /// hydrostatics): evaluate exactly at microfluidic flows.
    fn exact_near_zero_flow(&self) -> bool {
        true
    }

    fn elevation_change(&self) -> f64 {
        self.elevation_change
    }
}
