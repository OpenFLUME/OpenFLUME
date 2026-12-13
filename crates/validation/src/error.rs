//! Errors of the validation harness.
//!
//! The TypeScript modules signal violated preconditions with `throw new
//! Error(...)` / `RangeError`; the messages are part of the contract (tests
//! match them), so the variants carry the message verbatim.

use openflume_core::fluids::FluidError;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Malformed or inconsistent embedded data (the generator `fail()`s of
    /// `build-experimental-data.ts` / `build-nbs-trace-corpus.ts`, corpus
    /// validation).
    #[error("{0}")]
    Data(String),
    /// A violated precondition of a pure function (`throw new Error`).
    #[error("{0}")]
    Invalid(String),
    /// A numeric argument outside the function's domain (`RangeError`).
    #[error("{0}")]
    Range(String),
    /// A network built by this crate failed validation, or the solver
    /// rejected it.
    #[error("{0}")]
    Network(String),
    #[error(transparent)]
    Fluid(#[from] FluidError),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<openflume_heos::HeosError> for Error {
    /// A rejected EOS flash (the TypeScript `getCoolProp()` calls threw).
    fn from(e: openflume_heos::HeosError) -> Self {
        Error::Fluid(FluidError::property(e.to_string()))
    }
}
