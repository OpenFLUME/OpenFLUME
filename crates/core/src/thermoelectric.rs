//! Lumped thermoelectric (Peltier) module.
//!
//! The ideal-equation model of a module (Ioffe 1957, Semiconductor
//! Thermoelements and Thermoelectric Cooling), in the notation of Lee 2016,
//! Thermoelectrics: Design and Materials, Wiley, doi:10.1002/9781118848944.
//! The module Seebeck coefficient α, electrical resistance R and thermal
//! conductance K are constant in temperature.  The model omits the Thomson
//! effect, which Lee 2013 (Energy 56:61, doi:10.1016/j.energy.2013.04.049)
//! shows is small for commercial modules.  With drive current I, cold
//! junction T_c (the `from` node) and hot junction T_h (the `to` node):
//!
//! - heat absorbed at the cold junction  Q_c = α I T_c − ½ I² R − K (T_h − T_c)
//! - heat rejected at the hot junction   Q_h = α I T_h + ½ I² R − K (T_h − T_c)
//! - electrical power                    P = Q_h − Q_c = α I (T_h − T_c) + I² R
//! - voltage                             V = α (T_h − T_c) + I R
//! - coefficient of performance          COP = Q_c / P
//!
//! Vendor ratings convert to the lumped properties with the
//! effective-material-property method of Weera, Lee & Attar (2020), Energy
//! Convers. Manage. 205:112427, doi:10.1016/j.enconman.2019.112427: the
//! ideal equations at the maximum conditions (I_max = α T_c / R at
//! ΔT_max = Z T_c² / 2, V_max = α ΔT_max + I_max R = α T_h) solved for the
//! three properties at the rated hot-side temperature T_h:
//! α = V_max / T_h, R = (T_h − ΔT_max) V_max / (T_h I_max),
//! K = (T_h − ΔT_max) V_max I_max / (2 T_h ΔT_max).

use crate::scalar::Scalar;
use crate::solid_properties::PiecewiseLinearProperty;

/// Lumped module properties.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModuleProperties {
    /// Seebeck coefficient α \[V/K\].
    pub seebeck: f64,
    /// Electrical resistance R \[Ω\].
    pub resistance: f64,
    /// Thermal conductance K \[W/K\].
    pub conductance: f64,
}

impl ModuleProperties {
    /// The lumped properties of a module rated I_max \[A\], V_max \[V\],
    /// ΔT_max \[K\] at hot-side temperature T_h \[K\] (Lee 2013).
    pub fn from_ratings(imax: f64, vmax: f64, delta_tmax: f64, t_hot: f64) -> ModuleProperties {
        let t_cold = t_hot - delta_tmax;
        ModuleProperties {
            seebeck: vmax / t_hot,
            resistance: t_cold * vmax / (t_hot * imax),
            conductance: t_cold * vmax * imax / (2.0 * t_hot * delta_tmax),
        }
    }
}

/// A thermoelectric conductor with its resolved numbers.
#[derive(Debug, Clone)]
pub struct ThermoelectricModel {
    pub props: ModuleProperties,
    pub current: f64,
    /// Drive current versus time (transient only).
    pub current_schedule: Option<PiecewiseLinearProperty>,
    pub count: f64,
}

/// Junction heats of all modules \[W\].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JunctionHeats<S> {
    /// Heat absorbed from the cold (`from`) node.
    pub q_cold: S,
    /// Heat rejected into the hot (`to`) node.
    pub q_hot: S,
}

impl ThermoelectricModel {
    /// Drive current at solve time `t` (the constant current without one).
    pub fn current_at(&self, t: Option<f64>) -> f64 {
        match (&self.current_schedule, t) {
            (Some(s), Some(t)) => s.value(t),
            _ => self.current,
        }
    }

    /// Junction heats with cold-side `t_cold` and hot-side `t_hot`.
    pub fn heats<S: Scalar>(&self, current: f64, t_cold: S, t_hot: S) -> JunctionHeats<S> {
        let ModuleProperties {
            seebeck: a,
            resistance: r,
            conductance: k,
        } = self.props;
        let joule = 0.5 * current * current * r;
        let leak = (t_hot - t_cold) * k;
        JunctionHeats {
            q_cold: (t_cold * (a * current) - joule - leak) * self.count,
            q_hot: (t_hot * (a * current) + joule - leak) * self.count,
        }
    }

    /// Voltage across one module \[V\].
    pub fn voltage(&self, current: f64, t_cold: f64, t_hot: f64) -> f64 {
        self.props.seebeck * (t_hot - t_cold) + current * self.props.resistance
    }
}
