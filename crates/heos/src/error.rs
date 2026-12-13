//! Typed errors.  The kinds mirror CoolProp's exception classes so callers
//! can reproduce the TypeScript fallback chains that keyed on CoolProp
//! failures; the messages follow CoolProp's wording where it is useful for
//! diagnosis (and where `realFluid.ts` matched on substrings such as
//! "saturation" or "two-phase").

use thiserror::Error;

/// Error returned by every fallible operation of this crate.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum HeosError {
    /// Invalid input or a state outside the domain of a model
    /// (CoolProp `ValueError`).
    #[error("{0}")]
    Value(String),
    /// Input outside a documented range (CoolProp `OutOfRangeError`).
    #[error("{0}")]
    OutOfRange(String),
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
