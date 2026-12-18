//! Solid-liquid phase change of a solid node, in enthalpy form.
//!
//! The specific enthalpy of the node is h(T) = ∫ c_p dT + L·f(T), with the
//! melt fraction f rising linearly from 0 to 1 over the melting range
//! [T_m − ΔT_m/2, T_m + ΔT_m/2].  The transient storage term is
//! m·(h(T) − h(T_old))/Δt, so the latent heat crossed in a step is exact
//! whatever the step size; an apparent-heat-capacity spike evaluated at T
//! can step over the range and lose it.  This is the enthalpy method of
//! Voller & Cross (1981), Int. J. Heat Mass Transfer 24:545,
//! doi:10.1016/0017-9310(81)90062-4, applied to a lumped node.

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

    /// Melt fraction f(T) in \[0, 1\].
    pub fn melt_fraction(&self, t: f64) -> f64 {
        let x = (t - self.solidus()) / self.melting_range;
        if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            x
        }
    }

    /// df/dT: 1/ΔT_m inside the melting range, 0 outside.
    pub fn melt_fraction_slope(&self, t: f64) -> f64 {
        let x = (t - self.solidus()) / self.melting_range;
        if x >= 0.0 && x < 1.0 {
            1.0 / self.melting_range
        } else {
            0.0
        }
    }

    /// Latent part of the specific enthalpy, L·f(T) \[J/kg\].
    pub fn latent_enthalpy(&self, t: f64) -> f64 {
        self.latent_heat * self.melt_fraction(t)
    }
}
