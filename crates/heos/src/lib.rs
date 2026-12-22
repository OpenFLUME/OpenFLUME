//! Pure-Rust port of CoolProp's Helmholtz-energy (HEOS) backend for pure and
//! pseudo-pure fluids: multiparameter equations of state, superancillary
//! saturation curves, flash routines and transport-property models.
//!
//! The port follows CoolProp git `a3c74302` (7.2.1dev) term by term,
//! including its solver chains, phase logic and error behaviour.  It is
//! verified against reference tables generated with `coolprop-wasm` 6.6.0,
//! the build OpenFLUME used before
//! (`tools/typescript-reference/overlay/scripts/rust-port/heos-reference.mjs` → `tests/reference/`).
//! That build reports itself as `7.2.1dev 45cb09d9`, its npm `gitHead`, a
//! commit outside CoolProp's public history; `a3c74302` was CoolProp's
//! `master` head when it was published (see `data/README.md`).
//! One model is not CoolProp's: nitrous oxide, which has no transport
//! models in CoolProp's data, gets the REFPROP 10 viscosity and
//! conductivity of NISTIR 8209 (doi:10.6028/NIST.IR.8209), defined in code
//! on CoolProp's ECS routines and checked by `tests/n2o_transport.rs`.
//! Mixtures and the cubic/PC-SAFT backends are out of scope.  [`tabular`]
//! adds lazily built bicubic tables over HEOS (CoolProp `BICUBIC&HEOS` in
//! intent; design in `docs/dev/tabular-backend.md`); its [`TabularState`]
//! / [`TabularFluid`] have exactly the method set of [`HeosState`] /
//! [`Fluid`] that core's `EosState` / `EosSource` traits describe.  CoolProp's incompressible backend
//! (`INCOMP`: secondary coolants, heat-transfer oils, aqueous glycols and
//! brines) is ported separately as [`IncompFluid`], with its library
//! embedded in `data/incomp.bin`.  All fluid data (CoolProp's `dev/fluids/*.json`) is embedded in the
//! binary (`data/fluids.bin`, packed by `tools/typescript-reference/overlay/scripts/rust-port/heos-pack-fluids.mjs`).
//!
//! # API
//!
//! - [`Fluid`] is the immutable, shareable (`Arc`, `Send + Sync`) fluid
//!   model.  [`Fluid::by_name`] accepts CoolProp names, aliases and
//!   OpenFLUME's `HEOS::` prefixed names; [`catalogue`] lists all fluids with
//!   their trivial parameters and available transport models.
//! - [`HeosState`] is the mutable state (CoolProp `AbstractState`).
//!   [`HeosState::update`] flashes to an [`InputPair`]; getters return
//!   cached results.  Getters that may fail inside the two-phase dome or for
//!   fluids without a model return `Result`.
//! - [`HeosState::first_partial_deriv`] / [`HeosState::second_partial_deriv`]
//!   take [`Param`] keys; [`HeosState::first_saturation_deriv`] is valid after
//!   a PQ or QT update.
//! - Errors are typed ([`HeosError`]).  Every state CoolProp rejects with an
//!   exception is an `Err` here (same kind, message text close to
//!   CoolProp's), e.g. temperatures below the melting line, p-T inputs on the
//!   saturation curve, or transport properties of fluids without a model
//!   ([`HeosError::NoModel`]).
//!
//! ```
//! use openflume_heos::{HeosState, InputPair};
//! let mut s = HeosState::by_name("Nitrogen").unwrap();
//! s.update(InputPair::PT, 101325.0, 300.0).unwrap();
//! let rho = s.rhomass();
//! assert!((rho - 1.1381).abs() < 1e-3);
//! s.update(InputPair::PQ, 101325.0, 0.5).unwrap();
//! assert!((s.t() - 77.355).abs() < 1e-2);
//! ```
//!
//! # Numerics
//!
//! Floating-point evaluation mirrors the C++ (same operation order, `powf`
//! where CoolProp calls `pow`).  Elementary functions come from [`math`]
//! (the pinned `libm` crate), so results are bit-identical on every
//! platform; they may still differ from the reference build's libm by an
//! ulp, which is amplified only where CoolProp's own iterations are
//! ill-conditioned; see the tolerances documented in `tests/common/mod.rs`.

// A dropped result of a pure public function is a bug (a forgotten `?`, a
// property computed and not used); the workspace does not enable this lint
// for the other crates.
#![warn(clippy::must_use_candidate)]

mod ancillary;
mod core;
mod data;
mod error;
mod flash;
mod fluid;
mod helmholtz;
mod incomp;
pub mod math;
mod numerics;
mod state;
mod superancillary;
pub mod tabular;
mod transport;
mod vle;

pub use crate::ancillary::MeltingLine;
pub use crate::core::{Param, Phase};
pub use crate::error::{HeosError, Result};
pub use crate::fluid::{
    CatalogueEntry, Fluid, SimpleState, TransportFlag, canonical_name, catalogue,
};
pub use crate::helmholtz::HelmholtzDerivatives;
pub use crate::incomp::{
    FractionBasis, INCOMP_P_REF, INCOMP_T_REF, IncompCatalogueEntry, IncompError, IncompFluid,
    IncompPartials, IncompProps, IncompResult, incomp_catalogue, parse_incomp_name,
};
pub use crate::state::{HeosState, InputPair};
pub use crate::tabular::{FallbackReason, TabularConfig, TabularFluid, TabularState, TabularStats};
