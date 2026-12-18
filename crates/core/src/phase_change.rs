//! Solid-liquid phase change of a solid node, in enthalpy form.
//!
//! The specific enthalpy of the node is h(T) = ∫ c_p dT + L·f(T), with the
//! melt fraction f rising linearly from 0 to 1 over the melting range
//! [T_m − ΔT_m/2, T_m + ΔT_m/2].  The two corners of the ramp, at the
//! solidus and the liquidus, are rounded by the C¹ quadratic blend of
//! [`crate::smooth`] over ±0.01·ΔT_m ([`CORNER_BLEND`]), so h(T) and f(T)
//! have continuous slopes.  The transient storage term is
//! m·(h(T) − h(T_old))/Δt, so the latent heat crossed in a step is exact
//! whatever the step size; an apparent-heat-capacity spike evaluated at T
//! can step over the range and lose it.  This is the enthalpy method of
//! Voller & Cross (1981), Int. J. Heat Mass Transfer 24:545,
//! doi:10.1016/0017-9310(81)90062-4, applied to a lumped node.

use crate::dual::variable;
use crate::scalar::Scalar;
use crate::smooth::{smooth_max, smooth_min};

/// Half-width of the blend at each corner of the melt-fraction ramp, as a
/// fraction of the melting range ΔT_m.  A kink in h(T) makes the thermal
/// Newton cycle between the solid and the mushy side; the C¹ blend gives it
/// a continuous Jacobian.  f(T) is 0 exactly below T_s − 0.01·ΔT_m and 1
/// exactly above T_l + 0.01·ΔT_m, so the latent heat across the whole
/// transition is L exactly.  Inside a band f differs from the linear ramp
/// by at most 0.0025 (a quarter of the band), above it at the solidus and
/// below it at the liquidus.  The bands do not overlap, and f is monotone.
pub const CORNER_BLEND: f64 = 0.01;

/// Phase change with its resolved numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaseChangeModel {
    /// Melting temperature T_m \[K\].
    pub melting_temperature: f64,
    /// Latent heat L \[J/kg\].
    pub latent_heat: f64,
    /// Melting range ΔT_m \[K\], > 0.
    pub melting_range: f64,
}

impl PhaseChangeModel {
    fn solidus(&self) -> f64 {
        self.melting_temperature - 0.5 * self.melting_range
    }

    /// Melt fraction f(T) in \[0, 1\]: the linear ramp over the melting
    /// range with both corners blended ([`CORNER_BLEND`]).
    pub fn melt_fraction<S: Scalar>(&self, t: S) -> S {
        let x = (t - self.solidus()) / self.melting_range;
        let b = S::constant(CORNER_BLEND);
        smooth_min(smooth_max(x, S::constant(0.0), b), S::constant(1.0), b)
    }

    /// df/dT, exact for the blended ramp: 0 below the solidus band,
    /// 1/ΔT_m between the bands, 0 above the liquidus band.
    pub fn melt_fraction_slope(&self, t: f64) -> f64 {
        self.melt_fraction(variable(t)).d
    }

    /// Latent part of the specific enthalpy, L·f(T) \[J/kg\].
    pub fn latent_enthalpy(&self, t: f64) -> f64 {
        self.latent_heat * self.melt_fraction(t)
    }
}
