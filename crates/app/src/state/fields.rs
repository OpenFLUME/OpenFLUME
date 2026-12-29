//! Field tables for the property inspector: for every branch component type and
//! conductor kind, which scalar fields exist, their label, quantity (for unit
//! conversion) and whether they accept a formula.
//!
//! The persisted types are typed Rust enums, so the inspector edits them through
//! their JSON form (the same approach core's `repeat` uses for the bindable-field
//! walk): read a field with [`get_field`], write it with [`set_field`] (which
//! round-trips through serde and therefore can never produce an invalid entity:
//! a rejected write is an `Err`, not a corrupt model).  One table per kind keeps
//! the inspector data-driven instead of a 3 000-line match.

use openflume_core::schema::Param;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::units::QuantityKind;
use super::units::QuantityKind as Q;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A `Param`: a number or `{ expr }` (formula-capable).
    Param,
    /// A plain JSON number (not formula-bindable).
    Number,
    /// A plain number stored in DEGREES but shown through the angle unit.
    AngleDegrees,
}

#[derive(Debug, Clone, Copy)]
pub struct FieldDef {
    /// JSON (camelCase) key.
    pub key: &'static str,
    pub label: &'static str,
    pub quantity: QuantityKind,
    /// Unit shown for quantities outside the unit system (`N/m`, `W/K`…).
    pub unit_note: Option<&'static str>,
    /// Absent is meaningful (an unset optional field is shown blank).
    pub optional: bool,
    pub kind: FieldKind,
    /// Drag / arrow step in display units.
    pub step: f64,
}

impl FieldDef {
    /// A formula-capable `Param` field.
    pub const fn new(
        key: &'static str,
        label: &'static str,
        quantity: QuantityKind,
        step: f64,
    ) -> FieldDef {
        f(key, label, quantity, step)
    }
    /// Mark the field optional (absent is meaningful).
    pub const fn optional(self) -> FieldDef {
        opt(self)
    }
    /// A unit outside the unit system, shown beside the field.
    pub const fn with_note(self, n: &'static str) -> FieldDef {
        note(self, n)
    }
}

const fn f(key: &'static str, label: &'static str, quantity: QuantityKind, step: f64) -> FieldDef {
    FieldDef {
        key,
        label,
        quantity,
        unit_note: None,
        optional: false,
        kind: FieldKind::Param,
        step,
    }
}
const fn opt(mut d: FieldDef) -> FieldDef {
    d.optional = true;
    d
}
const fn note(mut d: FieldDef, n: &'static str) -> FieldDef {
    d.unit_note = Some(n);
    d
}
const fn num(mut d: FieldDef) -> FieldDef {
    d.kind = FieldKind::Number;
    d
}

const LEN: QuantityKind = Q::Length;
const AREA: QuantityKind = Q::Area;
const DIMLESS: QuantityKind = Q::Dimensionless;

static PIPE: [FieldDef; 4] = [
    f("length", "Length", LEN, 0.1),
    f("diameter", "Diameter", LEN, 0.001),
    f("roughness", "Roughness", LEN, 1e-6),
    opt(f("elevationChange", "Elevation change", LEN, 0.1)),
];
static VALVE: [FieldDef; 4] = [
    f("area", "Area", AREA, 1e-4),
    f("cd", "Cd", DIMLESS, 0.01),
    f("position", "Position", DIMLESS, 0.01),
    opt(f(
        "leakage",
        "Leakage (fraction of open CdA)",
        DIMLESS,
        1e-6,
    )),
];
static ORIFICE: [FieldDef; 2] = [
    f("area", "Area", AREA, 1e-4),
    f("cd", "Discharge coeff", DIMLESS, 0.01),
];
static CAV_VENTURI: [FieldDef; 3] = [
    f("throatArea", "Throat area", AREA, 1e-6),
    f("cd", "Discharge coeff", DIMLESS, 0.01),
    opt(f("recoveryFactor", "Recovery factor", DIMLESS, 0.01)),
];
static INJECTOR: [FieldDef; 2] = [f("area", "Area", AREA, 1e-6), f("cd", "Cd", DIMLESS, 0.01)];
static NOZZLE: [FieldDef; 4] = [
    f("throatArea", "Throat area", AREA, 1e-6),
    f("areaRatio", "Area ratio", DIMLESS, 0.5),
    opt(f("dischargeCoefficient", "Discharge coeff", DIMLESS, 0.01)),
    opt(f("thrustEfficiency", "Thrust efficiency", DIMLESS, 0.01)),
];
static RESISTANCE: [FieldDef; 2] = [
    f("k", "K factor", DIMLESS, 0.1),
    f("area", "Area", AREA, 1e-4),
];
static CHECK_VALVE: [FieldDef; 2] = [f("area", "Area", AREA, 1e-4), f("cd", "Cd", DIMLESS, 0.01)];
static DYNAMIC_CHECK: [FieldDef; 10] = [
    f("area", "Area", AREA, 1e-4),
    f("cd", "Cd", DIMLESS, 0.01),
    opt(f("discArea", "Disc area (defaults to area)", AREA, 1e-4)),
    note(f("mass", "Mass", DIMLESS, 0.001), "kg"),
    note(f("springRate", "Spring rate", DIMLESS, 10.0), "N/m"),
    note(f("preload", "Preload", DIMLESS, 1.0), "N"),
    note(f("damping", "Damping", DIMLESS, 0.1), "N·s/m"),
    f("stroke", "Stroke", LEN, 1e-4),
    opt(f(
        "initialPosition",
        "Initial position (0-1)",
        DIMLESS,
        0.01,
    )),
    opt(f(
        "leakage",
        "Leakage (fraction of open CdA)",
        DIMLESS,
        1e-6,
    )),
];
static RELIEF: [FieldDef; 4] = [
    f("crackPressure", "Crack pressure", Q::Pressure, 1e3),
    f("fullOpenPressure", "Full open pressure", Q::Pressure, 1e3),
    f("area", "Area", AREA, 1e-4),
    f("cd", "Cd", DIMLESS, 0.01),
];
static PUMP: [FieldDef; 5] = [
    opt(note(f("ratedSpeed", "Rated speed", DIMLESS, 100.0), "rpm")),
    opt(note(f("speed", "Speed", DIMLESS, 100.0), "rpm")),
    opt(f("efficiency", "Efficiency", DIMLESS, 0.01)),
    opt(f("lockedRotorK", "Locked-rotor K", DIMLESS, 0.1)),
    opt(f("lockedRotorArea", "Locked-rotor area", AREA, 1e-5)),
];
static TURBINE: [FieldDef; 10] = [
    note(f("speed", "Speed", DIMLESS, 100.0), "rpm"),
    opt(f("designMassFlow", "Design mass flow", Q::MassFlow, 0.001)),
    opt(f(
        "designInletPressure",
        "Design inlet pressure",
        Q::Pressure,
        1000.0,
    )),
    opt(f(
        "designInletTemperature",
        "Design inlet temperature",
        Q::Temperature,
        1.0,
    )),
    opt(f(
        "designPressureRatio",
        "Design pressure ratio",
        DIMLESS,
        0.1,
    )),
    opt(f("nozzleArea", "Nozzle area", AREA, 1e-6)),
    opt(f("dischargeCoefficient", "Discharge coeff", DIMLESS, 0.01)),
    opt(f("efficiency", "Efficiency", DIMLESS, 0.01)),
    opt(f("meanDiameter", "Mean diameter", LEN, 0.001)),
    opt(f(
        "designVelocityRatio",
        "Design velocity ratio U/c0",
        DIMLESS,
        0.01,
    )),
];
static COMPRESSOR: [FieldDef; 1] = [note(f("speed", "Speed", DIMLESS, 100.0), "rpm")];
static BEND: [FieldDef; 4] = [
    f("diameter", "Diameter", LEN, 0.001),
    num({
        let mut d = f("angle", "Angle", Q::Angle, 1.0);
        d.kind = FieldKind::AngleDegrees;
        d
    }),
    f("rOverD", "R/D", DIMLESS, 0.1),
    opt(f("roughness", "Roughness", LEN, 1e-6)),
];
static AREA_CHANGE: [FieldDef; 2] = [
    f("areaIn", "Area in", AREA, 1e-4),
    f("areaOut", "Area out", AREA, 1e-4),
];
static FLOW_SOURCE: [FieldDef; 1] = [f("massFlow", "Mass flow", Q::MassFlow, 0.01)];
static REGULATOR: [FieldDef; 2] = [
    f("setPressure", "Set pressure", Q::Pressure, 1e3),
    f("maxCdA", "Max CdA", AREA, 1e-4),
];
static HEATED_PIPE: [FieldDef; 6] = [
    f("length", "Length", LEN, 0.1),
    f("diameter", "Diameter", LEN, 0.001),
    f("roughness", "Roughness", LEN, 1e-6),
    opt(f("elevationChange", "Elevation change", LEN, 0.1)),
    note(f("ua", "UA", DIMLESS, 0.1), "W/K"),
    f("wallTemperature", "Wall temperature", Q::Temperature, 1.0),
];
static DP_TABLE: [FieldDef; 0] = [];
static CUSTOM_RESISTANCE: [FieldDef; 1] = [f("area", "Area", AREA, 1e-4)];
static RECT_CHANNEL: [FieldDef; 5] = [
    f("width", "Width", LEN, 1e-5),
    f("height", "Height (depth)", LEN, 1e-5),
    f("length", "Length", LEN, 1e-3),
    opt(f("roughness", "Roughness", LEN, 1e-7)),
    opt(f("elevationChange", "Elevation change", LEN, 1e-3)),
];
static CAPILLARY: [FieldDef; 11] = [
    f("width", "Width", LEN, 1e-5),
    f("height", "Height (depth)", LEN, 1e-5),
    f("length", "Length", LEN, 1e-3),
    opt(f("elevationChange", "Elevation change", LEN, 1e-3)),
    note(f("contactAngle", "Contact angle", DIMLESS, 1.0), "deg"),
    opt(note(
        f("contactAngleTop", "Contact angle, top wall", DIMLESS, 1.0),
        "deg",
    )),
    opt(note(
        f(
            "contactAngleBottom",
            "Contact angle, bottom wall",
            DIMLESS,
            1.0,
        ),
        "deg",
    )),
    opt(note(
        f(
            "contactAngleSides",
            "Contact angle, sidewalls",
            DIMLESS,
            1.0,
        ),
        "deg",
    )),
    opt(note(
        f("surfaceTension", "Surface tension", DIMLESS, 0.001),
        "N/m (blank = 0.072)",
    )),
    opt(f(
        "capillaryPressure",
        "Capillary pressure override",
        Q::Pressure,
        10.0,
    )),
    opt(f("gasViscosity", "Gas viscosity", Q::Viscosity, 1e-6)),
];
static HEAT_EXCHANGER: [FieldDef; 3] = [
    note(f("ua", "UA", DIMLESS, 10.0), "W/K"),
    f("k", "K factor, this side", DIMLESS, 0.1),
    f("area", "Flow area, this side", AREA, 1e-4),
];
static USER_COMPONENT: [FieldDef; 1] = [opt(f("area", "Area", AREA, 1e-4))];

/// The scalar fields of a branch component type, in display order.
pub fn branch_fields(type_name: &str) -> &'static [FieldDef] {
    match type_name {
        "pipe" => &PIPE,
        "valve" => &VALVE,
        "orifice" => &ORIFICE,
        "cavitatingVenturi" => &CAV_VENTURI,
        "injector" => &INJECTOR,
        "nozzle" => &NOZZLE,
        "turbine" => &TURBINE,
        "compressor" => &COMPRESSOR,
        "resistance" => &RESISTANCE,
        "checkValve" => &CHECK_VALVE,
        "dynamicCheckValve" => &DYNAMIC_CHECK,
        "reliefValve" => &RELIEF,
        "pump" => &PUMP,
        "bend" => &BEND,
        "areaChange" => &AREA_CHANGE,
        "flowSource" => &FLOW_SOURCE,
        "regulator" => &REGULATOR,
        "heatedPipe" => &HEATED_PIPE,
        "dpTable" => &DP_TABLE,
        "customResistance" => &CUSTOM_RESISTANCE,
        "rectChannel" => &RECT_CHANNEL,
        "capillaryChannel" => &CAPILLARY,
        "heatExchanger" => &HEAT_EXCHANGER,
        "userComponent" => &USER_COMPONENT,
        _ => &[],
    }
}

static CONDUCTION: [FieldDef; 2] = [
    f("area", "Area", AREA, 1e-3),
    f("length", "Length", LEN, 0.01),
];
static CONVECTION: [FieldDef; 1] = [f("area", "Area", AREA, 1e-3)];
static RADIATION: [FieldDef; 3] = [
    f("emissivity", "Emissivity", DIMLESS, 0.01),
    f("area", "Area", AREA, 1e-3),
    f("viewFactor", "View factor", DIMLESS, 0.01),
];

static HEAT_PIPE: [FieldDef; 18] = [
    f("evaporatorLength", "Evaporator length", LEN, 0.01),
    f("adiabaticLength", "Adiabatic length", LEN, 0.01),
    f("condenserLength", "Condenser length", LEN, 0.01),
    f("outerDiameter", "Outer diameter", LEN, 0.001),
    f("wallThickness", "Wall thickness", LEN, 1e-4),
    f(
        "wallConductivity",
        "Wall conductivity",
        Q::ThermalConductivity,
        1.0,
    ),
    f("wickThickness", "Wick thickness", LEN, 1e-4),
    opt(note(f("meshNumber", "Mesh number", DIMLESS, 100.0), "1/m")),
    opt(f("wireDiameter", "Wire diameter", LEN, 1e-5)),
    opt(f("particleDiameter", "Particle diameter", LEN, 1e-5)),
    opt(f("porosity", "Porosity", DIMLESS, 0.01)),
    opt(note(
        f("permeability", "Permeability", DIMLESS, 1e-12),
        "m²",
    )),
    opt(f("poreRadius", "Pore radius", LEN, 1e-5)),
    opt(f(
        "wickSolidConductivity",
        "Wick solid conductivity",
        Q::ThermalConductivity,
        1.0,
    )),
    opt(f(
        "wickEffectiveConductivity",
        "Wick effective conductivity",
        Q::ThermalConductivity,
        1.0,
    )),
    opt(note(
        f("tiltAngle", "Tilt (evaporator up)", DIMLESS, 1.0),
        "deg",
    )),
    opt(f("nucleationRadius", "Nucleation radius", LEN, 1e-7)),
    opt(f("count", "Number of pipes", DIMLESS, 1.0)),
];
static THERMOELECTRIC: [FieldDef; 9] = [
    opt(note(
        f("seebeck", "Seebeck coefficient", DIMLESS, 0.001),
        "V/K",
    )),
    opt(note(
        f("resistance", "Electrical resistance", DIMLESS, 0.1),
        "Ω",
    )),
    opt(note(
        f("conductance", "Thermal conductance", DIMLESS, 0.01),
        "W/K",
    )),
    opt(note(f("imax", "Rated current Imax", DIMLESS, 0.1), "A")),
    opt(note(f("vmax", "Rated voltage Vmax", DIMLESS, 0.1), "V")),
    opt(note(f("deltaTmax", "Rated ΔTmax", DIMLESS, 1.0), "K")),
    opt(f(
        "ratedHotTemperature",
        "Rated hot-side temperature",
        Q::Temperature,
        1.0,
    )),
    note(f("current", "Drive current", DIMLESS, 0.1), "A"),
    opt(f("count", "Number of modules", DIMLESS, 1.0)),
];

/// Heat-pipe fields that belong to one wick type only; the others apply to
/// every wick.
pub fn heat_pipe_field_applies(wick: openflume_core::schema::HeatPipeWick, key: &str) -> bool {
    use openflume_core::schema::HeatPipeWick as W;
    match key {
        "meshNumber" | "wireDiameter" => wick == W::Screen,
        "particleDiameter" | "porosity" => wick == W::SinteredPowder,
        "permeability" | "poreRadius" | "wickEffectiveConductivity" => wick == W::Custom,
        "wickSolidConductivity" => wick != W::Custom,
        _ => true,
    }
}

/// The scalar fields of a conductor kind (conduction's `k` and convection's
/// model editor are separate widgets).
pub fn conductor_fields(kind: &str) -> &'static [FieldDef] {
    match kind {
        "conduction" => &CONDUCTION,
        "convection" => &CONVECTION,
        "radiation" => &RADIATION,
        "heatPipe" => &HEAT_PIPE,
        "thermoelectric" => &THERMOELECTRIC,
        _ => &[],
    }
}

static INTERFACE: [FieldDef; 12] = [
    num(f("area", "Area", AREA, 1e-4)),
    opt(num(note(f("mass", "Mass", DIMLESS, 0.1), "kg"))),
    opt(num(note(
        f("springRate", "Spring rate", DIMLESS, 100.0),
        "N/m",
    ))),
    opt(num(note(f("preload", "Preload", DIMLESS, 1.0), "N"))),
    opt(num(note(f("damping", "Damping", DIMLESS, 1.0), "N·s/m"))),
    opt(num(note(
        f("frictionForce", "Seal friction", DIMLESS, 1.0),
        "N",
    ))),
    opt(num(f(
        "frictionVelocity",
        "Friction velocity (blank = 1e-3 m/s)",
        Q::Velocity,
        1e-4,
    ))),
    opt(num(f(
        "pressureDifference",
        "Pressure difference held",
        Q::Pressure,
        1e3,
    ))),
    opt(num(f("initialPosition", "Initial position", LEN, 1e-3))),
    opt(num(f(
        "initialVelocity",
        "Initial velocity",
        Q::Velocity,
        1e-3,
    ))),
    num(f("minPosition", "Lower stop", LEN, 1e-3)),
    num(f("maxPosition", "Upper stop", LEN, 1e-3)),
];

/// The fields of an interface of `kind`, in display order: the required
/// area and stops, and the optional fields the type accepts
/// (`InterfaceKind::accepts`).  All are plain numbers in SI.
pub fn interface_fields(kind: openflume_core::schema::InterfaceKind) -> Vec<FieldDef> {
    INTERFACE
        .iter()
        .filter(|d| !d.optional || kind.accepts(d.key))
        .copied()
        .collect()
}

/// The `Param` stored under `key`, when present and a number / `{ expr }`.
pub fn get_param(entity: &impl Serialize, key: &str) -> Option<Param> {
    serde_json::to_value(entity)
        .ok()?
        .get(key)
        .and_then(json_to_param)
}

/// A plain number stored under `key`.
pub fn get_number(entity: &impl Serialize, key: &str) -> Option<f64> {
    serde_json::to_value(entity).ok()?.get(key)?.as_f64()
}

/// The raw JSON under `key`.
pub fn get_field(entity: &impl Serialize, key: &str) -> Option<Value> {
    serde_json::to_value(entity).ok()?.get(key).cloned()
}

pub fn json_to_param(v: &Value) -> Option<Param> {
    match v {
        Value::Number(n) => n.as_f64().map(Param::Value),
        Value::Object(o) => match (o.len(), o.get("expr")) {
            (1, Some(Value::String(e))) => Some(Param::expr(e.clone())),
            _ => None,
        },
        _ => None,
    }
}

pub fn param_to_json(p: &Param) -> Value {
    match p {
        Param::Value(v) => json!(v),
        Param::Expr { expr } => json!({ "expr": expr }),
    }
}

/// Set (`Some`) or clear (`None`, the key is removed) one field of an entity by
/// its JSON key.  The entity is rebuilt through serde, so an invalid value is an
/// `Err` and leaves the entity untouched.
pub fn set_field<T: Serialize + DeserializeOwned>(
    entity: &mut T,
    key: &str,
    value: Option<Value>,
) -> Result<(), String> {
    let Value::Object(mut map) = serde_json::to_value(&*entity).map_err(|e| e.to_string())? else {
        return Err("entity is not an object".into());
    };
    patch_map(&mut map, key, value);
    *entity = serde_json::from_value(Value::Object(map)).map_err(|e| e.to_string())?;
    Ok(())
}

/// Set a nested field one level down (`correlation.diameter`).
pub fn set_nested_field<T: Serialize + DeserializeOwned>(
    entity: &mut T,
    outer: &str,
    key: &str,
    value: Option<Value>,
) -> Result<(), String> {
    let Value::Object(mut map) = serde_json::to_value(&*entity).map_err(|e| e.to_string())? else {
        return Err("entity is not an object".into());
    };
    let mut inner = match map.remove(outer) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    };
    patch_map(&mut inner, key, value);
    map.insert(outer.to_string(), Value::Object(inner));
    *entity = serde_json::from_value(Value::Object(map)).map_err(|e| e.to_string())?;
    Ok(())
}

fn patch_map(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(v) => {
            map.insert(key.to_string(), v);
        }
        None => {
            map.shift_remove(key);
        }
    }
}
