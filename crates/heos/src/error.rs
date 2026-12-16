//! Typed errors.  The kinds mirror CoolProp's exception classes so callers
//! can reproduce the TypeScript fallback chains that keyed on CoolProp
//! failures; the messages follow CoolProp's wording where it is useful for
//! diagnosis.  `realFluid.ts` told a saturation / two-phase rejection from
//! other failures by substring matching on that wording; the Rust port keys
//! on [`HeosError::Saturation`] instead.

use thiserror::Error;

/// Error returned by every fallible operation of this crate.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum HeosError {
    /// Invalid input or a state outside the domain of a model
    /// (CoolProp `ValueError`).
    #[error("{0}")]
    Value(String),
    /// Input outside a documented range (CoolProp `OutOfRangeError`).
    #[error("{0}")]
    OutOfRange(String),
    /// The state is on, or too close to, the saturation curve (or inside the
    /// two-phase region), or the saturation calculation that classifies it
    /// failed.  A single-phase flash refuses such a state; callers that
    /// handle the dome separately key on this variant rather than on the
    /// message text.  CoolProp raises `ValueError` or `SolutionError` here.
    #[error("{0}")]
    Saturation(String),
    /// An iterative solver failed to converge (CoolProp `SolutionError`).
    #[error("{0}")]
    Solution(String),
    /// The requested operation is not implemented for this fluid or input
    /// pair (CoolProp `NotImplementedError`).
    #[error("{0}")]
    NotImplemented(String),
    /// No catalogue fluid matches the given name.
    #[error("unknown fluid [{0}]")]
    UnknownFluid(String),
    /// The fluid has no viscosity / conductivity / surface-tension /
    /// melting-line model.
    #[error("{0}")]
    NoModel(String),
    /// The embedded fluid data could not be decoded (internal invariant).
    #[error("fluid data error: {0}")]
    Data(String),
}

pub type Result<T> = std::result::Result<T, HeosError>;

macro_rules! value_err {
    ($($arg:tt)*) => { $crate::error::HeosError::Value(format!($($arg)*)) };
}
pub(crate) use value_err;

macro_rules! saturation_err {
    ($($arg:tt)*) => { $crate::error::HeosError::Saturation(format!($($arg)*)) };
}
pub(crate) use saturation_err;
