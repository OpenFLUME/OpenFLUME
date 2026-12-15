//! Backend-agnostic state: [`PropertyBackend`] selects HEOS or the tabular
//! backend per fluid, [`PropertyState`] is the state it hands out.
//!
//! `PropertyState` has exactly the methods of [`HeosState`] that
//! OpenFLUME's real-fluid model uses, with the same signatures, so a caller
//! written against `HeosState` switches by replacing the type and the
//! constructor.  The `Heos` variant forwards every call unchanged: results
//! are bit-identical to using `HeosState` directly.

use crate::core::{Param, Phase};
use crate::error::Result;
use crate::fluid::Fluid;
use crate::helmholtz::HelmholtzDerivatives;
use crate::state::{HeosState, InputPair};
use crate::tabular::{TabularFluid, TabularState};
use std::sync::Arc;

/// Which property backend serves a fluid.  Cheap to clone; shared by every
/// state of the fluid.
#[derive(Debug, Clone)]
pub enum PropertyBackend {
    /// Full Helmholtz-energy flashes ([`HeosState`]).
    Heos(Arc<Fluid>),
    /// Lazily built tables with HEOS fallback ([`TabularState`]).
    Tabular(Arc<TabularFluid>),
}

impl PropertyBackend {
    /// HEOS for `fluid`.
    pub fn heos(fluid: Arc<Fluid>) -> PropertyBackend {
        PropertyBackend::Heos(fluid)
    }

    /// The process-wide default tables of `fluid` ([`TabularFluid::shared`]).
    pub fn tabular(fluid: &Arc<Fluid>) -> Result<PropertyBackend> {
        Ok(PropertyBackend::Tabular(TabularFluid::shared(fluid)?))
    }

    /// The fluid.
    pub fn fluid(&self) -> &Arc<Fluid> {
        match self {
            PropertyBackend::Heos(f) => f,
            PropertyBackend::Tabular(t) => t.fluid(),
        }
    }

    /// A fresh state.
    pub fn new_state(&self) -> PropertyState {
        match self {
            PropertyBackend::Heos(f) => PropertyState::Heos(HeosState::new(f.clone())),
            PropertyBackend::Tabular(t) => PropertyState::Tabular(TabularState::new(t.clone())),
        }
    }
}

/// A state of either backend.
// Not boxed: states are long-lived and pooled by the caller, so the size
// difference costs nothing, while a box would add an indirection to every
// property read on the solver's hot path.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum PropertyState {
    /// HEOS.
    Heos(HeosState),
    /// Tables.
    Tabular(TabularState),
}

macro_rules! forward {
    ($( $(#[$m:meta])* fn $name:ident(&self $(, $a:ident: $t:ty)*) -> $r:ty; )*) => {
        $( $(#[$m])* pub fn $name(&self $(, $a: $t)*) -> $r {
            match self { PropertyState::Heos(s) => s.$name($($a),*), PropertyState::Tabular(s) => s.$name($($a),*) }
        } )*
    };
}
macro_rules! forward_mut {
    ($( $(#[$m:meta])* fn $name:ident(&mut self $(, $a:ident: $t:ty)*) -> $r:ty; )*) => {
        $( $(#[$m])* pub fn $name(&mut self $(, $a: $t)*) -> $r {
            match self { PropertyState::Heos(s) => s.$name($($a),*), PropertyState::Tabular(s) => s.$name($($a),*) }
        } )*
    };
}

impl PropertyState {
    /// The fluid.
    pub fn fluid(&self) -> &Arc<Fluid> {
        match self {
            PropertyState::Heos(s) => s.fluid(),
            PropertyState::Tabular(s) => s.fluid(),
        }
    }

    forward! {
        /// Temperature \[K\].
        fn t(&self) -> f64;
        /// Pressure \[Pa\].
        fn p(&self) -> f64;
        /// Vapor quality [-] (flag values outside the dome).
        fn q(&self) -> f64;
        /// Phase flag.
        fn phase(&self) -> Phase;
        /// Molar density [mol/m³].
        fn rhomolar(&self) -> f64;
        /// Mass density [kg/m³].
        fn rhomass(&self) -> f64;
        /// Molar mass [kg/mol].
        fn molar_mass(&self) -> f64;
        /// Molar gas constant [J/mol/K].
        fn gas_constant(&self) -> f64;
        /// τ = Tr/T.
        fn tau(&self) -> f64;
        /// δ = ρ/ρr.
        fn delta(&self) -> f64;
        /// Saturated-liquid density [mol/m³] of the last two-phase update.
        fn saturated_liquid_rhomolar(&self) -> f64;
        /// Saturated-vapor density [mol/m³] of the last two-phase update.
        fn saturated_vapor_rhomolar(&self) -> f64;
        /// Melting temperature \[K\] at pressure `p`.
        fn melting_temperature(&self, p: f64) -> Result<f64>;
        /// Melting pressure \[Pa\] at temperature `t`.
        fn melting_pressure(&self, t: f64) -> Result<f64>;
    }

    forward_mut! {
        /// Flash to the state given by an input pair.
        fn update(&mut self, pair: InputPair, v1: f64, v2: f64) -> Result<()>;
        /// Molar enthalpy [J/mol].
        fn hmolar(&mut self) -> Result<f64>;
        /// Mass enthalpy [J/kg].
        fn hmass(&mut self) -> Result<f64>;
        /// Molar entropy [J/mol/K].
        fn smolar(&mut self) -> Result<f64>;
        /// Mass entropy [J/kg/K].
        fn smass(&mut self) -> Result<f64>;
        /// Molar internal energy [J/mol].
        fn umolar(&mut self) -> Result<f64>;
        /// Mass internal energy [J/kg].
        fn umass(&mut self) -> Result<f64>;
        /// Molar Gibbs energy [J/mol].
        fn gibbsmolar(&mut self) -> Result<f64>;
        /// Molar isobaric heat capacity [J/mol/K].
        fn cpmolar(&mut self) -> Result<f64>;
        /// Mass isobaric heat capacity [J/kg/K].
        fn cpmass(&mut self) -> Result<f64>;
        /// Molar isochoric heat capacity [J/mol/K].
        fn cvmolar(&mut self) -> Result<f64>;
        /// Mass isochoric heat capacity [J/kg/K].
        fn cvmass(&mut self) -> Result<f64>;
        /// Ideal-gas mass isobaric heat capacity [J/kg/K].
        fn cp0mass(&mut self) -> Result<f64>;
        /// Speed of sound [m/s].
        fn speed_sound(&mut self) -> Result<f64>;
        /// Dynamic viscosity [Pa·s].
        fn viscosity(&mut self) -> Result<f64>;
        /// Thermal conductivity [W/m/K].
        fn conductivity(&mut self) -> Result<f64>;
        /// Surface tension [N/m] (two-phase states).
        fn surface_tension(&mut self) -> Result<f64>;
        /// First partial derivative ∂Of/∂Wrt at constant `constant`.
        fn first_partial_deriv(&mut self, of: Param, wrt: Param, constant: Param) -> Result<f64>;
        /// Second partial derivative.
        fn second_partial_deriv(&mut self, of: Param, wrt1: Param, c1: Param, wrt2: Param, c2: Param) -> Result<f64>;
        /// Derivative along the saturation curve (after PQ / QT).
        fn first_saturation_deriv(&mut self, of: Param, wrt: Param) -> Result<f64>;
        /// Residual and ideal-gas Helmholtz derivatives.
        fn helmholtz_derivatives(&mut self) -> (HelmholtzDerivatives, HelmholtzDerivatives);
    }
}
