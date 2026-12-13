//! Static formula fields shared by decoding, resolution, and UI discovery.
//!
//! Port of `formulaFields.ts`. These tables are the TypeScript decoder's
//! allowlist of formula-bindable (`{ expr }`) scalar fields. The typed schema
//! expresses the same set as `schema::Param` fields and
//! [`NetworkConfig::visit_params_mut`](crate::schema::NetworkConfig::visit_params_mut)
//! walks them; the tests in `config` check the two agree. The string tables
//! remain the shared source for the dynamic (JSON-level) decoder, the
//! `branch('id')` accessor of `param_bindings`, and UI field discovery.

pub const BINDABLE_NODE_FIELDS: [&str; 4] = ["pressure", "temperature", "volume", "heatInput"];
pub const BINDABLE_SOLID_FIELDS: [&str; 3] = ["temperature", "mass", "heatInput"];
pub const BINDABLE_POSITION_AXES: [&str; 3] = ["x", "y", "z"];

/// Formula-bindable component fields per component type; also the exact list
/// of known component types.
pub const BINDABLE_COMPONENT_FIELDS: &[(&str, &[&str])] = &[
    (
        "pipe",
        &["length", "diameter", "roughness", "elevationChange"],
    ),
    (
        "heatedPipe",
        &[
            "length",
            "diameter",
            "roughness",
            "elevationChange",
            "ua",
            "wallTemperature",
        ],
    ),
    ("bend", &["diameter", "rOverD", "roughness"]),
    ("orifice", &["area", "cd"]),
    ("cavitatingVenturi", &["throatArea", "cd", "recoveryFactor"]),
    ("resistance", &["k", "area"]),
    ("valve", &["area", "cd", "position"]),
    ("checkValve", &["area", "cd"]),
    (
        "dynamicCheckValve",
        &[
            "area",
            "cd",
            "discArea",
            "mass",
            "springRate",
            "preload",
            "damping",
            "stroke",
            "initialPosition",
        ],
    ),
    (
        "reliefValve",
        &["crackPressure", "fullOpenPressure", "area", "cd"],
    ),
    ("pump", &[]),
    ("areaChange", &["areaIn", "areaOut"]),
    ("flowSource", &["massFlow"]),
    ("regulator", &["setPressure", "maxCdA"]),
    ("dpTable", &[]),
    ("customResistance", &["area", "diameter"]),
    ("userComponent", &["area"]),
    (
        "rectChannel",
        &["width", "height", "length", "roughness", "elevationChange"],
    ),
    (
        "capillaryChannel",
        &[
            "width",
            "height",
            "length",
            "elevationChange",
            "contactAngle",
            "contactAngleTop",
            "contactAngleBottom",
            "contactAngleSides",
            "surfaceTension",
            "capillaryPressure",
            "gasViscosity",
            "initialFill",
        ],
    ),
];

pub const BINDABLE_CONDUCTOR_FIELDS: &[(&str, &[&str])] = &[
    ("conduction", &["area", "length"]),
    ("convection", &["h", "area"]),
    ("radiation", &["emissivity", "area", "viewFactor"]),
];

pub const BINDABLE_CORRELATION_FIELDS: [&str; 7] = [
    "diameter",
    "flowArea",
    "axialPosition",
    "inletLiquidReynolds",
    "segmentLength",
    "frontEnergyFactor",
    "rewetHysteresisOffsetK",
];

/// Table lookup by key (`BINDABLE_*_FIELDS[key]` in TS); `None` for an
/// unknown key.
pub fn lookup<'a>(table: &'a [(&str, &[&str])], key: &str) -> Option<&'a [&'a str]> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Bindable fields of a component type; `None` when the type is unknown.
pub fn bindable_component_fields(component_type: &str) -> Option<&'static [&'static str]> {
    lookup(BINDABLE_COMPONENT_FIELDS, component_type)
}

/// Bindable fields of a conductor kind; `None` when the kind is unknown.
pub fn bindable_conductor_fields(kind: &str) -> Option<&'static [&'static str]> {
    lookup(BINDABLE_CONDUCTOR_FIELDS, kind)
}
