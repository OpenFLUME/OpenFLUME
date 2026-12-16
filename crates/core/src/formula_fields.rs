//! Static formula fields shared by decoding, resolution, and UI discovery.
//!
//! Port of `formulaFields.ts`. These lists are the TypeScript decoder's
//! allowlist of formula-bindable (`{ expr }`) scalar fields. The typed schema
//! expresses the same set as `schema::Param` fields and
//! [`NetworkConfig::visit_params_mut`](crate::schema::NetworkConfig::visit_params_mut)
//! walks them; the tests in `config` check the two agree. The per-component
//! and per-conductor lists live on
//! [`ComponentKind::bindable_fields`] and [`ConductorKind::bindable_fields`]
//! (exhaustive `match`es); they remain the shared source for the dynamic
//! (JSON-level) decoder, the `branch('id')` accessor of `param_bindings`, and
//! UI field discovery.

use crate::schema::{Axis, ComponentKind, ConductorKind};

pub const BINDABLE_NODE_FIELDS: [&str; 4] = ["pressure", "temperature", "volume", "heatInput"];
pub const BINDABLE_SOLID_FIELDS: [&str; 3] = ["temperature", "mass", "heatInput"];
/// Persisted names of the physical-position axes, in [`Axis::ALL`] order.
pub const BINDABLE_POSITION_AXES: [&str; 3] =
    [Axis::X.as_str(), Axis::Y.as_str(), Axis::Z.as_str()];

pub const BINDABLE_CORRELATION_FIELDS: [&str; 7] = [
    "diameter",
    "flowArea",
    "axialPosition",
    "inletLiquidReynolds",
    "segmentLength",
    "frontEnergyFactor",
    "rewetHysteresisOffsetK",
];

/// Bindable fields of a component type; `None` when the type is unknown.
pub fn bindable_component_fields(component_type: &str) -> Option<&'static [&'static str]> {
    ComponentKind::from_name(component_type).map(ComponentKind::bindable_fields)
}

/// Bindable fields of a conductor kind; `None` when the kind is unknown.
pub fn bindable_conductor_fields(kind: &str) -> Option<&'static [&'static str]> {
    ConductorKind::from_name(kind).map(ConductorKind::bindable_fields)
}
