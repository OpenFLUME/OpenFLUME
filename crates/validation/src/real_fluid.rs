//! Real-fluid property backend of the validation cases.
//!
//! Two roles, kept apart on purpose:
//!
//! * The **model under test**: every network a report solves, and the
//!   post-processing that evaluates the model's own output states (saturation
//!   temperature at a solved pressure for a chilldown knee, enthalpy of a
//!   solved state for an energy closure, a Mach number at a solved state).
//!   These use the report's backend ([`crate::reports::Options::backend`],
//!   `openflume-report --backend`), [`DEFAULT_REAL_FLUID_BACKEND`] unless
//!   asked otherwise, so the published evidence is for what users run.
//! * **References and inputs**: closed-form or independent reference
//!   solutions (the isentropic HEM critical flux, the homogeneous
//!   self-pressurization rate), transcription QC of digitized data against the
//!   EOS, regime classification of an experimental point, and solve inputs
//!   derived from the experiment's stated conditions (a vapour pressure at the
//!   stated inlet temperature used as a boundary pressure, an initial flow
//!   guess).  These use [`REFERENCE_BACKEND`] (HEOS) whatever the report's
//!   backend, so a backend change moves only the model, never the yardstick
//!   or the inputs it is measured with.

use std::sync::Arc;

use indexmap::IndexMap;
pub use openflume_core::fluids::{DEFAULT_REAL_FLUID_BACKEND, PropertyBackend};
use openflume_core::fluids::{FluidModel, create_fluid_model};
use openflume_core::schema::{FluidModelKind, FluidParamValue, NetworkConfig};

use crate::error::Result;

/// Backend of references, data QC and experiment-derived solve inputs:
/// `openflume-heos`, verified against CoolProp-generated reference tables
/// (`crates/heos/tests/reference`).
pub const REFERENCE_BACKEND: PropertyBackend = PropertyBackend::Heos;

/// A `realFluid` model of `name` on `backend`, through the same constructor a
/// network's fluid spec goes through (`create_fluid_model` with
/// `params.backend`), so a property evaluated here is the one the solver sees.
pub fn real_fluid(name: &str, backend: PropertyBackend) -> Result<Arc<dyn FluidModel>> {
    let mut params = IndexMap::new();
    params.insert(
        "fluidName".to_string(),
        FluidParamValue::Text(name.to_string()),
    );
    params.insert(
        PropertyBackend::PARAM.to_string(),
        FluidParamValue::Text(backend.as_str().to_string()),
    );
    Ok(create_fluid_model(
        FluidModelKind::RealFluid,
        None,
        Some(&params),
    )?)
}

/// `config` with every real-fluid spec pinned to `backend`
/// (`fluid_assignment::set_real_fluid_backend`).
pub fn with_backend(config: &NetworkConfig, backend: PropertyBackend) -> NetworkConfig {
    let mut c = config.clone();
    openflume_core::fluid_assignment::set_real_fluid_backend(&mut c, backend);
    c
}

/// The backend a solved config's default fluid ran on (`params.backend`, or
/// the default when absent).
pub fn config_backend(config: &NetworkConfig) -> Result<PropertyBackend> {
    Ok(PropertyBackend::from_params(config.fluid.params.as_ref())?)
}

/// Provenance wording of a backend, as printed in a report header.
pub fn describe(backend: PropertyBackend) -> &'static str {
    match backend {
        PropertyBackend::Tabular => {
            "tabular backend (bicubic in P, h) over HEOS (openflume-heos, CoolProp a3c74302 port)"
        }
        PropertyBackend::Heos => "HEOS (openflume-heos, CoolProp a3c74302 port)",
        // Not real-fluid backends (`PropertyBackend::parse` never yields them).
        _ => backend.as_str(),
    }
}
