//! Typed errors of the incompressible backend.
//!
//! CoolProp throws a `ValueError` for every rejected state; here each cause
//! has its own variant with the numbers a caller (UI, validation, solver
//! fallback) needs.  Messages follow CoolProp's wording.

use crate::error::HeosError;
use thiserror::Error;

/// Error returned by every fallible operation of [`crate::IncompFluid`].
#[derive(Debug, Clone, PartialEq, Error)]
pub enum IncompError {
    /// No incompressible fluid of this name (names are case-sensitive, as in
    /// CoolProp).
    #[error("unknown incompressible fluid [{0}]")]
    UnknownFluid(String),
    /// The fluid string could not be parsed (`"MEG-30%"`, `"MEG[0.3]"`).
    #[error("invalid incompressible fluid string [{name}]: {reason}")]
    InvalidName { name: String, reason: String },
    /// A solution was requested without a concentration.
    #[error(
        "{fluid} is a solution: give its {basis} fraction in [{x_min}, {x_max}], e.g. \"{fluid}-30%\" or \"{fluid}[0.3]\""
    )]
    MissingConcentration {
        fluid: String,
        basis: &'static str,
        x_min: f64,
        x_max: f64,
    },
    /// A concentration was given for a pure fluid.
    #[error("{fluid} is a pure fluid and takes no concentration")]
    UnexpectedConcentration { fluid: String },
    /// Concentration outside the fit (CoolProp `checkX`).
    #[error("Your composition {x} is not between {x_min} and {x_max}.")]
    ConcentrationOutOfRange { x: f64, x_min: f64, x_max: f64 },
    /// Temperature outside `[Tmin, Tmax]` (CoolProp `checkT`).
    #[error("Your temperature {t} K is not between {t_min} K and {t_max} K.")]
    TemperatureOutOfRange { t: f64, t_min: f64, t_max: f64 },
    /// Temperature below the solution's freezing point (CoolProp `checkT`).
    #[error("Your temperature {t} K is below the freezing point of {t_freeze} K.")]
    BelowFreezingPoint { t: f64, t_freeze: f64 },
    /// Pressure below the saturation pressure (CoolProp `checkP`).
    #[error("Equations are valid for liquid phase only: {p} Pa < {p_sat} Pa (psat).")]
    BelowSaturationPressure { p: f64, p_sat: f64 },
    /// Negative or non-finite pressure.
    #[error("invalid pressure {0} Pa (must be finite and non-negative)")]
    InvalidPressure(f64),
    /// Negative or non-finite temperature.
    #[error("invalid temperature {0} K (must be finite and non-negative)")]
    InvalidTemperature(f64),
    /// The inverse problem (T from h or s) has no solution in `[Tmin, Tmax]`:
    /// the input lies outside the values at the temperature limits.
    #[error(
        "{quantity} {value} is outside [{at_t_min}, {at_t_max}], its range over [{t_min}, {t_max}] K at p = {p} Pa"
    )]
    InversionOutOfRange {
        quantity: &'static str,
        value: f64,
        p: f64,
        t_min: f64,
        t_max: f64,
        at_t_min: f64,
        at_t_max: f64,
    },
    /// The fluid has no correlation for this property.
    #[error("{fluid} has no {property} correlation")]
    NoModel {
        fluid: String,
        property: &'static str,
    },
    /// An iterative solver failed (CoolProp `SolutionError`, e.g. Brent's
    /// iteration cap).
    #[error("{0}")]
    Solver(String),
    /// A property function cannot be evaluated with its coefficients.
    #[error("{0}")]
    Function(String),
}

pub type IncompResult<T> = std::result::Result<T, IncompError>;

impl From<IncompError> for HeosError {
    fn from(e: IncompError) -> HeosError {
        let msg = e.to_string();
        match e {
            IncompError::UnknownFluid(name) => HeosError::UnknownFluid(name),
            IncompError::ConcentrationOutOfRange { .. }
            | IncompError::TemperatureOutOfRange { .. }
            | IncompError::BelowFreezingPoint { .. }
            | IncompError::BelowSaturationPressure { .. }
            | IncompError::InversionOutOfRange { .. } => HeosError::OutOfRange(msg),
            IncompError::NoModel { .. } => HeosError::NoModel(msg),
            IncompError::Solver(_) => HeosError::Solution(msg),
            _ => HeosError::Value(msg),
        }
    }
}
