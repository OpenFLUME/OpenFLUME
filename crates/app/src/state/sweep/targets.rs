//! The sweep-target registry: which fields of a `NetworkConfig` are sweepable,
//! plus the pure resolve / apply functions.
//!
//! The persisted types are typed Rust enums, so a config is read and written
//! through its JSON form (the approach of `state::fields`): a write goes through
//! serde and therefore can never yield an invalid entity; a rejected write is an
//! `Err`.
//!
//! Two axis kinds live here:
//!
//! **NUMERIC** — the field tables below, the single source of truth.  Only
//! finite scalar numbers that actually exist on the config are enumerated or
//! resolved; arrays and tables (pump curve, dpTable points, kTable, schedules)
//! and user-component dynamic params are excluded.  Union-typed scalar-or-table
//! fields (`customResistance.k`, conduction `k`, solid-node `cp`) are sweepable
//! only while the current value is a plain number (`scalar_only`).  A
//! formula-bound field is never a target: a sweep writes literal numbers, and
//! silently overwriting a binding would lose the formula.  Sweeping a literal
//! that a formula REFERENCES is fine; the binding re-resolves per variant.
//!
//! **OPTIONS** — categorical choices: which correlation a convection conductor
//! uses, which registry material supplies a wall's cp or k, whether a pipe
//! carries fluid inertia.  They are asked side by side, not over a range.  An
//! option apply may DROP companion fields the chosen value makes illegal
//! (switching a correlation away from `custom` removes the custom `expression` /
//! `params`; away from `ttWf` removes the ttWf-only `fluidFront`): otherwise
//! every such variant would be reported invalid for a reason that has nothing to
//! do with the comparison being asked for.  Variant configs are throwaway
//! snapshots, never an edit to the user's model.

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::NetworkConfig;
use openflume_core::solid_properties::solid_materials;
use serde_json::{Map, Value};

use super::types::{
    NumericSweepDescriptor, OptionSweepDescriptor, SweepBounds, SweepOption, SweepTarget,
    SweepTargetDescriptor, SweepValue,
};
use crate::state::component_registry::{component_label, conductor_label, interface_label};
use crate::state::format::format_sig;
use crate::state::solid_property_ui::{material_label, spec_summary_short};
use crate::state::units::{QuantityKind as Q, QuantityKind, units};

/// Option id meaning "whatever the model already holds": the baseline a
/// material comparison exists to challenge.  Not a registry material name, so
/// it can never collide with one.
pub const CURRENT_OPTION_ID: &str = "current";

/* ------------------------------------------------------------------ */
/* Static field tables                                                 */
/* ------------------------------------------------------------------ */

/// Static description of one sweepable field.
#[derive(Debug, Clone, Copy)]
struct FieldSpec {
    quantity: QuantityKind,
    min: Option<f64>,
    max: Option<f64>,
    /// Display-unit override for raw-SI fields whose quantity reports
    /// `Dimensionless` (mass in kg, cp in J/(kg·K), …); defaults to the
    /// quantity's base-unit symbol.
    unit: Option<&'static str>,
    /// The schema type is `number | <table / material form>`: sweepable only
    /// while the current value is a finite number.
    scalar_only: bool,
}

const fn fs(quantity: QuantityKind) -> FieldSpec {
    FieldSpec {
        quantity,
        min: None,
        max: None,
        unit: None,
        scalar_only: false,
    }
}

impl FieldSpec {
    /// Strictly > 0 per `validate` (the bound is reported as `min: 0`).
    const fn positive(mut self) -> Self {
        self.min = Some(0.0);
        self
    }
    /// ≥ 0 per `validate`.
    const fn nonneg(mut self) -> Self {
        self.min = Some(0.0);
        self
    }
    const fn range(mut self, lo: f64, hi: f64) -> Self {
        self.min = Some(lo);
        self.max = Some(hi);
        self
    }
    const fn raw(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }
    const fn scalar_only(mut self) -> Self {
        self.scalar_only = true;
        self
    }
}

type Table = [(&'static str, FieldSpec)];

const SETTINGS_FIELDS: &Table = &[
    ("dt", fs(Q::Time).positive()),
    ("endTime", fs(Q::Time).positive()),
    ("tolerance", fs(Q::Dimensionless).positive()),
    ("relaxation", fs(Q::Dimensionless)),
];

const FLUID_NODE_FIELDS: &Table = &[
    ("pressure", fs(Q::Pressure)),
    ("temperature", fs(Q::Temperature)),
    ("volume", fs(Q::Volume).positive()),
    ("heatInput", fs(Q::Power)),
];

// No 'mass' QuantityKind exists: report dimensionless (raw SI) with a
// truthful display unit instead of inventing a unit kind.
const SOLID_NODE_FIELDS: &Table = &[
    ("temperature", fs(Q::Temperature)),
    ("mass", fs(Q::Dimensionless).raw("kg").positive()),
    ("heatInput", fs(Q::Power)),
    ("cp", fs(Q::SpecificHeat).positive().scalar_only()),
];

const LEN: FieldSpec = fs(Q::Length);
const AREA: FieldSpec = fs(Q::Area);
const DIMLESS: FieldSpec = fs(Q::Dimensionless);

const PIPE: &Table = &[
    ("length", LEN.positive()),
    ("diameter", LEN.positive()),
    ("roughness", LEN.nonneg()),
    ("elevationChange", LEN),
    // inertia: boolean — an option axis.
];
const ORIFICE: &Table = &[("area", AREA.positive()), ("cd", DIMLESS.positive())];
const CAV_VENTURI: &Table = &[
    ("throatArea", AREA.positive()),
    ("cd", DIMLESS.positive()),
    ("recoveryFactor", DIMLESS),
];
const INJECTOR: &Table = &[("area", AREA.positive()), ("cd", DIMLESS.positive())];
const NOZZLE: &Table = &[
    ("throatArea", AREA.positive()),
    ("areaRatio", DIMLESS.positive()),
    ("dischargeCoefficient", DIMLESS.positive()),
    ("thrustEfficiency", DIMLESS.positive()),
];
const RESISTANCE: &Table = &[("k", DIMLESS.nonneg()), ("area", AREA.positive())];
const VALVE: &Table = &[
    ("area", AREA.positive()),
    ("cd", DIMLESS.positive()),
    ("position", DIMLESS.range(0.0, 1.0)),
    // positionSchedule: array — excluded.
    ("leakage", DIMLESS.range(0.0, 1.0)),
];
const CHECK_VALVE: &Table = &[("area", AREA.positive()), ("cd", DIMLESS.positive())];
const DYNAMIC_CHECK_VALVE: &Table = &[
    ("area", AREA.positive()),
    ("cd", DIMLESS.positive()),
    ("discArea", AREA.positive()),
    // No exact QuantityKind exists for mass / stiffness / damping / force: raw SI.
    ("mass", DIMLESS.raw("kg").positive()),
    ("springRate", DIMLESS.raw("N/m").positive()),
    ("preload", DIMLESS.raw("N").nonneg()),
    ("damping", DIMLESS.raw("N·s/m").nonneg()),
    ("stroke", LEN.positive()),
    ("initialPosition", DIMLESS.range(0.0, 1.0)),
    ("leakage", DIMLESS.range(0.0, 1.0)),
];
const RELIEF_VALVE: &Table = &[
    ("crackPressure", fs(Q::Pressure).nonneg()),
    ("fullOpenPressure", fs(Q::Pressure).positive()),
    ("area", AREA.positive()),
    ("cd", DIMLESS.positive()),
];
/// The curve is tabular; the speeds are scalar.
const PUMP: &Table = &[
    ("ratedSpeed", DIMLESS.raw("rpm").positive()),
    ("speed", DIMLESS.raw("rpm").nonneg()),
    ("efficiency", DIMLESS.positive()),
    ("lockedRotorK", DIMLESS.positive()),
    ("lockedRotorArea", AREA.positive()),
];
const TURBINE: &Table = &[
    ("speed", DIMLESS.raw("rpm").nonneg()),
    ("designMassFlow", fs(Q::MassFlow).positive()),
    ("designInletPressure", fs(Q::Pressure).positive()),
    ("designInletTemperature", fs(Q::Temperature).positive()),
    ("designPressureRatio", DIMLESS.positive()),
    ("nozzleArea", AREA.positive()),
    ("dischargeCoefficient", DIMLESS.positive()),
    ("efficiency", DIMLESS.positive()),
    ("meanDiameter", LEN.positive()),
    ("designVelocityRatio", DIMLESS.positive()),
];
/// The map is tabular; the speed is scalar.
const COMPRESSOR: &Table = &[("speed", DIMLESS.raw("rpm").nonneg())];
const BEND: &Table = &[
    ("diameter", LEN.positive()),
    // The schema stores bend angle in degrees (0 < angle ≤ 180); the unit system
    // treats 'deg' as the angle base unit, so values stay as stored.
    ("angle", fs(Q::Angle).range(0.0, 180.0)),
    ("rOverD", DIMLESS.nonneg()),
    ("roughness", LEN.nonneg()),
];
const AREA_CHANGE: &Table = &[("areaIn", AREA.positive()), ("areaOut", AREA.positive())];
const FLOW_SOURCE: &Table = &[("massFlow", fs(Q::MassFlow))];
const REGULATOR: &Table = &[
    ("setPressure", fs(Q::Pressure).positive()),
    ("maxCdA", AREA.positive()),
];
const HEATED_PIPE: &Table = &[
    ("length", LEN.positive()),
    ("diameter", LEN.positive()),
    ("roughness", LEN.nonneg()),
    ("elevationChange", LEN),
    // ua is a W/K conductance: no exact QuantityKind; raw SI.
    ("ua", DIMLESS.raw("W/K").nonneg()),
    ("wallTemperature", fs(Q::Temperature)),
    // boilingModel: enum — an option axis.
];
/// points: table; extrapolate: enum (option axis).
const DP_TABLE: &Table = &[];
const CUSTOM_RESISTANCE: &Table = &[
    ("k", DIMLESS.nonneg().scalar_only()), // { kTable } form excluded
    ("area", AREA.positive()),
    ("diameter", LEN.positive()),
];
const USER_COMPONENT: &Table = &[("area", AREA.positive())];
const RECT_CHANNEL: &Table = &[
    ("width", LEN.positive()),
    ("height", LEN.positive()),
    ("length", LEN.positive()),
    ("roughness", LEN.nonneg()),
    ("elevationChange", LEN),
];
const CAPILLARY_CHANNEL: &Table = &[
    ("width", LEN.positive()),
    ("height", LEN.positive()),
    ("length", LEN.positive()),
    ("elevationChange", LEN),
    // Contact angles are stored in degrees, like bend.angle.
    ("contactAngle", fs(Q::Angle).range(0.0, 180.0)),
    ("contactAngleTop", fs(Q::Angle).range(0.0, 180.0)),
    ("contactAngleBottom", fs(Q::Angle).range(0.0, 180.0)),
    ("contactAngleSides", fs(Q::Angle).range(0.0, 180.0)),
    // No surface-tension QuantityKind: raw SI.
    ("surfaceTension", DIMLESS.raw("N/m").nonneg()),
    ("capillaryPressure", fs(Q::Pressure)),
    ("gasViscosity", fs(Q::Viscosity).positive()),
    ("initialFill", DIMLESS.range(0.0, 1.0)),
];

const HEAT_EXCHANGER: &Table = &[
    ("ua", DIMLESS.raw("W/K").nonneg()),
    ("k", DIMLESS.nonneg()),
    ("area", AREA.positive()),
];

/// Sweepable scalar fields per branch component type.  `None` is an unknown
/// type (a registry test keeps this in step with `BRANCH_COMPONENTS`).
fn component_fields(type_name: &str) -> Option<&'static Table> {
    Some(match type_name {
        "pipe" => PIPE,
        "orifice" => ORIFICE,
        "cavitatingVenturi" => CAV_VENTURI,
        "injector" => INJECTOR,
        "nozzle" => NOZZLE,
        "turbine" => TURBINE,
        "compressor" => COMPRESSOR,
        "resistance" => RESISTANCE,
        "valve" => VALVE,
        "checkValve" => CHECK_VALVE,
        "dynamicCheckValve" => DYNAMIC_CHECK_VALVE,
        "reliefValve" => RELIEF_VALVE,
        "pump" => PUMP,
        "bend" => BEND,
        "areaChange" => AREA_CHANGE,
        "flowSource" => FLOW_SOURCE,
        "regulator" => REGULATOR,
        "heatedPipe" => HEATED_PIPE,
        "dpTable" => DP_TABLE,
        "customResistance" => CUSTOM_RESISTANCE,
        "userComponent" => USER_COMPONENT,
        "rectChannel" => RECT_CHANNEL,
        "capillaryChannel" => CAPILLARY_CHANNEL,
        "heatExchanger" => HEAT_EXCHANGER,
        _ => return None,
    })
}

const CONDUCTION: &Table = &[
    ("k", fs(Q::ThermalConductivity).positive().scalar_only()),
    ("area", AREA.positive()),
    ("length", LEN.positive()),
];
const CONVECTION: &Table = &[
    ("h", fs(Q::HeatTransferCoeff).positive()),
    ("area", AREA.positive()),
];
const RADIATION: &Table = &[
    ("emissivity", DIMLESS.range(0.0, 1.0)),
    ("area", AREA.positive()),
    ("viewFactor", DIMLESS.range(0.0, 1.0)),
];

const HEAT_PIPE: &Table = &[
    ("evaporatorLength", LEN.positive()),
    ("adiabaticLength", LEN.nonneg()),
    ("condenserLength", LEN.positive()),
    ("outerDiameter", LEN.positive()),
    ("wallThickness", LEN.positive()),
    ("wickThickness", LEN.positive()),
    ("tiltAngle", DIMLESS.range(-90.0, 90.0)),
    ("count", DIMLESS.positive()),
];
const THERMOELECTRIC: &Table = &[("current", DIMLESS), ("count", DIMLESS.positive())];

/// Sweepable direct scalar fields per conductor kind (the convection
/// `correlation` sub-fields are [`CORRELATION_FIELDS`]).
fn conductor_fields(kind: &str) -> Option<&'static Table> {
    Some(match kind {
        "conduction" => CONDUCTION,
        "convection" => CONVECTION,
        "radiation" => RADIATION,
        "heatPipe" => HEAT_PIPE,
        "thermoelectric" => THERMOELECTRIC,
        _ => return None,
    })
}

/// Sweepable interface fields (plain numbers; only those present on the
/// interface are enumerated, so a field its type rejects never is).  The
/// stops are left out: a sweep moves one value, and a stop swept past the
/// other or past `initialPosition` only produces invalid variants.
const INTERFACE_FIELDS: &Table = &[
    ("area", AREA.positive()),
    ("mass", DIMLESS.raw("kg").nonneg()),
    ("springRate", DIMLESS.raw("N/m").nonneg()),
    ("preload", DIMLESS.raw("N")),
    ("pressureDifference", fs(Q::Pressure)),
    ("damping", DIMLESS.raw("N·s/m").nonneg()),
    ("frictionForce", DIMLESS.raw("N").nonneg()),
    ("frictionVelocity", fs(Q::Velocity).positive()),
    ("initialPosition", LEN),
    ("initialVelocity", fs(Q::Velocity)),
];

/// Sweepable shaft fields (formula-capable; a formula-bound one is reported,
/// not swept).  Gear ratios live on the members and are not swept here.
const SHAFT_FIELDS: &Table = &[
    ("speed", DIMLESS.raw("rpm").nonneg()),
    ("inertia", DIMLESS.raw("kg·m²").positive()),
    ("frictionTorque", DIMLESS.raw("N·m").nonneg()),
    ("damping", DIMLESS.raw("N·m·s/rad").nonneg()),
    ("motorTorque", DIMLESS.raw("N·m")),
];

/// Sweepable tank fields (plain numbers; nested ones by path; only those
/// present on the tank are enumerated).  The interfacial coefficients are
/// empirical, so a sweep over them is the sensitivity study a tank model
/// needs.  The fill limits are left out: swept past the initial fill they
/// only produce invalid variants.
const TANK_FIELDS: &Table = &[
    ("interface.liquidSide.h", fs(Q::HeatTransferCoeff).nonneg()),
    ("interface.vaporSide.h", fs(Q::HeatTransferCoeff).nonneg()),
    ("acceleration", DIMLESS.raw("m/s²").nonneg()),
    ("geometry.diameter", LEN.positive()),
    ("geometry.headHeight", LEN.positive()),
];

/// The value at dotted `path` inside `el`.
fn at_path<'a>(el: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(el, |v, k| v.get(k))
}

/// The value slot at dotted `path` inside `el`.
fn at_path_mut<'a>(el: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(el, |v, k| v.get_mut(k))
}

fn tank_name(tank: &Value) -> String {
    format!("Tank {}", element_name(tank))
}

/// Numeric sub-fields of a convection `correlation` block (target field path
/// `correlation.<name>`).  `model` (enum) and `fluidFront` (boolean) are option
/// axes.
const CORRELATION_FIELDS: &Table = &[
    ("diameter", LEN.positive()),
    ("flowArea", AREA.positive()),
    ("axialPosition", LEN.nonneg()),
    ("inletLiquidReynolds", DIMLESS.positive()),
    ("frontEnergyFactor", DIMLESS.range(0.25, 4.0)),
    ("rewetHysteresisOffsetK", fs(Q::Temperature).range(0.0, 5.0)),
];

/// The sweepable scalar field names of a branch component type (`None` for a type
/// the catalogue does not know: a registry test keeps this in step with
/// `BRANCH_COMPONENTS`).
pub fn sweepable_component_fields(type_name: &str) -> Option<Vec<&'static str>> {
    component_fields(type_name).map(|t| t.iter().map(|(k, _)| *k).collect())
}

/// Same for a conductor kind (direct fields; the correlation sub-fields are
/// separate).
pub fn sweepable_conductor_fields(kind: &str) -> Option<Vec<&'static str>> {
    conductor_fields(kind).map(|t| t.iter().map(|(k, _)| *k).collect())
}

fn lookup(table: &Table, field: &str) -> Option<FieldSpec> {
    table.iter().find(|(k, _)| *k == field).map(|(_, s)| *s)
}

/* ------------------------------------------------------------------ */
/* JSON helpers                                                        */
/* ------------------------------------------------------------------ */

fn finite(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|x| x.is_finite())
}

/// `{ expr: string }`: a formula-bound parameter.
fn expr_of(v: Option<&Value>) -> Option<&str> {
    v?.as_object()?.get("expr")?.as_str()
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn formula_bound_error(what: &str, expr: &str) -> String {
    format!(
        "{what} is bound to a formula ({}) — formula-bound fields cannot be swept directly; sweep \
         a referenced literal field instead",
        js(expr)
    )
}

fn unit_symbol(spec: &FieldSpec) -> String {
    spec.unit
        .map(str::to_string)
        .or_else(|| units(spec.quantity).first().map(|d| d.symbol.to_string()))
        .unwrap_or_else(|| "-".into())
}

fn descriptor(
    target: SweepTarget,
    label: String,
    spec: &FieldSpec,
    current: f64,
) -> NumericSweepDescriptor {
    NumericSweepDescriptor {
        target,
        label,
        quantity: spec.quantity,
        unit: unit_symbol(spec),
        current_value: current,
        bounds: (spec.min.is_some() || spec.max.is_some()).then_some(SweepBounds {
            min: spec.min,
            max: spec.max,
        }),
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn element_name(el: &Value) -> String {
    str_of(el, "label")
        .or_else(|| str_of(el, "id"))
        .unwrap_or("")
        .to_string()
}

fn list<'a>(root: &'a Value, key: &str) -> &'a [Value] {
    root.get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn find<'a>(root: &'a Value, key: &str, id: &str) -> Option<&'a Value> {
    list(root, key).iter().find(|e| str_of(e, "id") == Some(id))
}

/* Element prefixes shared by the listing and resolution paths, so a target
 * reads identically however it was reached. */
fn solid_node_name(node: &Value) -> String {
    format!(
        "{} {}",
        if str_of(node, "type") == Some("ambient") {
            "Ambient node"
        } else {
            "Solid node"
        },
        element_name(node)
    )
}

fn branch_name(branch: &Value) -> String {
    let ty = branch
        .get("component")
        .and_then(|c| str_of(c, "type"))
        .unwrap_or("");
    format!("{} {}", component_label(ty), element_name(branch))
}

fn interface_name(itf: &Value) -> String {
    let kind = str_of(itf, "type")
        .and_then(openflume_core::schema::InterfaceKind::from_name)
        .map_or("Interface", interface_label);
    format!("{kind} {}", element_name(itf))
}

fn shaft_name(shaft: &Value) -> String {
    format!("Shaft {}", element_name(shaft))
}

fn conductor_name(conductor: &Value) -> String {
    let kind = conductor
        .get("type")
        .and_then(|t| str_of(t, "kind"))
        .unwrap_or("");
    format!("{} {}", conductor_label(kind), element_name(conductor))
}

type Found = Result<(FieldSpec, f64), String>;

/// Field spec and current value for a branch component target, or an error.
fn component_field(branch: &Value, field: &str) -> Found {
    let id = str_of(branch, "id").unwrap_or("");
    let comp = branch.get("component").unwrap_or(&Value::Null);
    let ty = str_of(comp, "type").unwrap_or("");
    let table = component_fields(ty).unwrap_or(&[]);
    let Some(spec) = lookup(table, field) else {
        let mut valid: Vec<String> = table.iter().map(|(k, _)| (*k).to_string()).collect();
        valid.extend(branch_option_axes(branch).into_iter().map(|(k, _)| k));
        return Err(if valid.is_empty() {
            format!("Branch {id} ({ty}) has no sweepable fields")
        } else {
            format!(
                "Branch {id} ({ty}) has no sweepable field {} (sweepable: {})",
                js(field),
                valid.join(", ")
            )
        });
    };
    let value = comp.get(field);
    if let Some(expr) = expr_of(value) {
        return Err(formula_bound_error(
            &format!("Branch {id} field {field}"),
            expr,
        ));
    }
    match finite(value) {
        Some(v) => Ok((spec, v)),
        None => Err(if spec.scalar_only {
            format!(
                "Branch {id} field {field} is not a plain number (table/material forms are not \
                 sweepable)"
            )
        } else {
            format!("Branch {id} field {field} is not set to a finite number")
        }),
    }
}

/// Field spec and current value for a conductor target, or an error.
fn conductor_field(conductor: &Value, field: &str) -> Found {
    let id = str_of(conductor, "id").unwrap_or("");
    let t = conductor.get("type").unwrap_or(&Value::Null);
    let kind = str_of(t, "kind").unwrap_or("");
    if let Some(sub) = field.strip_prefix("correlation.") {
        if kind != "convection" {
            return Err(format!("Conductor {id} ({kind}) has no correlation block"));
        }
        let value = t.get("correlation").and_then(|c| c.get(sub));
        if let Some(expr) = expr_of(value) {
            return Err(formula_bound_error(
                &format!("Conductor {id} correlation field {sub}"),
                expr,
            ));
        }
        let Some(spec) = lookup(CORRELATION_FIELDS, sub) else {
            let names: Vec<&str> = CORRELATION_FIELDS.iter().map(|(k, _)| *k).collect();
            return Err(format!(
                "Conductor {id} correlation has no sweepable field {} (sweepable: {})",
                js(sub),
                names.join(", ")
            ));
        };
        return match finite(value) {
            Some(v) => Ok((spec, v)),
            None => Err(format!(
                "Conductor {id} correlation field {sub} is not set to a finite number"
            )),
        };
    }
    let table = conductor_fields(kind).unwrap_or(&[]);
    let Some(spec) = lookup(table, field) else {
        let mut valid: Vec<String> = table.iter().map(|(k, _)| (*k).to_string()).collect();
        valid.extend(conductor_option_axes(conductor).into_iter().map(|(k, _)| k));
        return Err(format!(
            "Conductor {id} ({kind}) has no sweepable field {} (sweepable: {})",
            js(field),
            valid.join(", ")
        ));
    };
    let value = t.get(field);
    if let Some(expr) = expr_of(value) {
        return Err(formula_bound_error(
            &format!("Conductor {id} field {field}"),
            expr,
        ));
    }
    match finite(value) {
        Some(v) => Ok((spec, v)),
        None => Err(if spec.scalar_only {
            format!(
                "Conductor {id} field {field} is not a plain number (table/material forms are \
                 not sweepable)"
            )
        } else {
            format!("Conductor {id} field {field} is not set to a finite number")
        }),
    }
}

/* ------------------------------------------------------------------ */
/* Option (categorical) axes                                           */
/* ------------------------------------------------------------------ */

/// One write into the object that owns an option field.
#[derive(Debug, Clone)]
enum Mutation {
    Set(&'static str, Value),
    Remove(&'static str),
}

/// Where in a cloned config the object owning an option field lives.
#[derive(Debug, Clone)]
enum Holder {
    SolidNode(String),
    BranchComponent(String),
    ConductorType(String),
    Correlation(String),
}

fn holder_mut<'a>(root: &'a mut Value, holder: &Holder) -> Option<&'a mut Map<String, Value>> {
    fn by_id<'a>(root: &'a mut Value, key: &str, id: &str) -> Option<&'a mut Value> {
        root.get_mut(key)?
            .as_array_mut()?
            .iter_mut()
            .find(|e| str_of(e, "id") == Some(id))
    }
    match holder {
        Holder::SolidNode(id) => by_id(root, "solidNodes", id)?.as_object_mut(),
        Holder::BranchComponent(id) => by_id(root, "branches", id)?
            .get_mut("component")?
            .as_object_mut(),
        Holder::ConductorType(id) => by_id(root, "conductors", id)?
            .get_mut("type")?
            .as_object_mut(),
        Holder::Correlation(id) => {
            let t = by_id(root, "conductors", id)?.get_mut("type")?;
            if str_of(t, "kind") != Some("convection") {
                return None;
            }
            t.get_mut("correlation")?.as_object_mut()
        }
    }
}

/// One choice, plus how to write it into a cloned config.
#[derive(Debug, Clone)]
struct OptionChoice {
    id: String,
    label: String,
    hint: Option<String>,
    mutations: Vec<Mutation>,
}

/// A resolved categorical axis: its choices and where they get written.
#[derive(Debug, Clone)]
struct OptionAxis {
    /// Field label, shown after `· ` in the target label.
    label: &'static str,
    choices: Vec<OptionChoice>,
    current_option_id: Option<String>,
    holder: Holder,
}

/// The convection correlations in the schema's declaration order.  Hints state
/// each model's validity envelope and its required companion fields, because
/// those are exactly what decides whether a variant will validate.
const CONVECTION_MODELS: [(&str, &str, &str); 5] = [
    (
        "dittusBoelter",
        "Dittus–Boelter",
        "single-phase forced convection",
    ),
    ("miropolskii", "Miropolskii", "film boiling"),
    (
        "darrHartwig",
        "Darr–Hartwig",
        "LH₂ chilldown regime map (NB/TB/FB); needs axialPosition, LH₂ vertical upflow only",
    ),
    (
        "ttWf",
        "Two-temperature / wetted fraction",
        "proposed chilldown closure; needs axialPosition + segmentLength, transient mode, a solid wall",
    ),
    (
        "custom",
        "Specified h equation",
        "the h equation already on this conductor",
    ),
];

fn is_material_spec(spec: &Value) -> bool {
    spec.as_object().is_some_and(|m| m.contains_key("material"))
}

/// Named-material axis for a solid property (solid-node cp, conduction k).  The
/// current value leads the list as an explicit baseline whenever it is not
/// already a registry material: comparing materials is only meaningful next to
/// the constant they are replacing.
fn material_axis(
    property: &'static str,
    label: &'static str,
    current: Option<&Value>,
    holder: Holder,
) -> OptionAxis {
    let mut choices = Vec::new();
    if let Some(cur) = current.filter(|c| !is_material_spec(c)) {
        let summary = match cur.as_f64() {
            Some(n) => format!(
                "{} {}",
                format_sig(n, 4),
                if property == "cp" {
                    "J/(kg·K)"
                } else {
                    "W/(m·K)"
                }
            ),
            None => spec_summary_short(Some(cur)),
        };
        choices.push(OptionChoice {
            id: CURRENT_OPTION_ID.into(),
            label: format!("Current — {summary}"),
            hint: Some("the model as it stands, kept in the comparison".into()),
            mutations: vec![Mutation::Set(property_key(property), cur.clone())],
        });
    }
    for (key, material) in solid_materials() {
        if property == "k" && material.k_table.is_none() {
            continue;
        }
        let [lo, hi] = material.provenance.validity_range_k;
        choices.push(OptionChoice {
            id: (*key).to_string(),
            label: material_label(key).to_string(),
            hint: Some(format!(
                "{property}(T) fit, valid {}–{} K (clamped outside)",
                js_number_to_string(lo),
                js_number_to_string(hi)
            )),
            mutations: vec![Mutation::Set(
                property_key(property),
                serde_json::json!({ "material": key }),
            )],
        });
    }
    let current_material = current
        .and_then(|c| c.get("material"))
        .and_then(Value::as_str)
        .filter(|m| solid_materials().iter().any(|(k, _)| k == m))
        .map(str::to_string);
    OptionAxis {
        label,
        choices,
        current_option_id: current_material,
        holder,
    }
}

fn property_key(property: &str) -> &'static str {
    if property == "cp" { "cp" } else { "k" }
}

/// Two-state axis for an optional flag / enum field: `off` removes the field
/// (the schema default), the other id writes `on_value`.
#[allow(clippy::too_many_arguments)]
fn toggle_axis(
    label: &'static str,
    field: &'static str,
    off: (&str, Option<&str>),
    on: (&str, &str, Option<&str>),
    on_value: Value,
    is_on: bool,
    holder: Holder,
) -> OptionAxis {
    let (on_id, on_label, on_hint) = on;
    OptionAxis {
        label,
        current_option_id: Some(if is_on {
            on_id.to_string()
        } else {
            "off".into()
        }),
        holder,
        choices: vec![
            OptionChoice {
                id: "off".into(),
                label: off.0.into(),
                hint: off.1.map(str::to_string),
                mutations: vec![Mutation::Remove(field)],
            },
            OptionChoice {
                id: on_id.into(),
                label: on_label.into(),
                hint: on_hint.map(str::to_string),
                mutations: vec![Mutation::Set(field, on_value)],
            },
        ],
    }
}

/// Categorical axes of one solid node, keyed by target field name.
fn solid_node_option_axes(node: &Value) -> Vec<(String, OptionAxis)> {
    // Ambient nodes are infinite reservoirs: no thermal mass, so no cp.
    if str_of(node, "type") == Some("ambient") {
        return Vec::new();
    }
    let id = str_of(node, "id").unwrap_or("").to_string();
    vec![(
        "cp.material".into(),
        material_axis("cp", "cp material", node.get("cp"), Holder::SolidNode(id)),
    )]
}

/// Categorical axes of one branch, keyed by target field name.
fn branch_option_axes(branch: &Value) -> Vec<(String, OptionAxis)> {
    let id = str_of(branch, "id").unwrap_or("").to_string();
    let comp = branch.get("component").unwrap_or(&Value::Null);
    let holder = Holder::BranchComponent(id);
    match str_of(comp, "type").unwrap_or("") {
        "pipe" => vec![(
            "inertia".into(),
            toggle_axis(
                "fluid inertia",
                "inertia",
                ("Quasi-steady", Some("no ρL/A · d(mdot)/dt term")),
                (
                    "on",
                    "Fluid inertia",
                    Some("transient momentum storage in the line"),
                ),
                Value::Bool(true),
                comp.get("inertia").and_then(Value::as_bool) == Some(true),
                holder,
            ),
        )],
        "heatedPipe" => vec![(
            "boilingModel".into(),
            toggle_axis(
                "boiling model",
                "boilingModel",
                ("UA·ΔT fallback", Some("crude two-phase treatment")),
                (
                    "miropolskii",
                    "Miropolskii film boiling",
                    Some("needs the realFluid model to engage"),
                ),
                Value::String("miropolskii".into()),
                str_of(comp, "boilingModel") == Some("miropolskii"),
                holder,
            ),
        )],
        "dpTable" => vec![(
            "extrapolate".into(),
            OptionAxis {
                label: "extrapolation",
                current_option_id: Some(str_of(comp, "extrapolate").unwrap_or("clamp").to_string()),
                holder,
                choices: vec![
                    OptionChoice {
                        id: "clamp".into(),
                        label: "Clamp".into(),
                        hint: Some("hold the end knot beyond the table".into()),
                        mutations: vec![Mutation::Set("extrapolate", "clamp".into())],
                    },
                    OptionChoice {
                        id: "linear".into(),
                        label: "Linear".into(),
                        hint: Some("continue the end slope beyond the table".into()),
                        mutations: vec![Mutation::Set("extrapolate", "linear".into())],
                    },
                ],
            },
        )],
        _ => Vec::new(),
    }
}

/// Categorical axes of one conductor, keyed by target field name.
fn conductor_option_axes(conductor: &Value) -> Vec<(String, OptionAxis)> {
    let id = str_of(conductor, "id").unwrap_or("").to_string();
    let t = conductor.get("type").unwrap_or(&Value::Null);
    match str_of(t, "kind") {
        Some("conduction") => {
            return vec![(
                "k.material".into(),
                material_axis("k", "k material", t.get("k"), Holder::ConductorType(id)),
            )];
        }
        Some("convection") => {}
        _ => return Vec::new(),
    }
    let Some(corr) = t.get("correlation").filter(|c| c.is_object()) else {
        return Vec::new();
    };
    let has_expression = corr.get("expression").is_some_and(Value::is_string);
    let model_choices = CONVECTION_MODELS
        .iter()
        // 'custom' is a correlation the user has to have WRITTEN: offering it
        // without an expression can only produce an invalid variant.
        .filter(|(m, _, _)| *m != "custom" || has_expression)
        .map(|(m, label, hint)| {
            let mut mutations = vec![Mutation::Set("model", Value::String((*m).into()))];
            // Companion fields the target model rejects (validate).
            if *m != "custom" {
                mutations.push(Mutation::Remove("expression"));
                mutations.push(Mutation::Remove("params"));
            }
            if *m != "ttWf" {
                mutations.push(Mutation::Remove("fluidFront"));
            }
            OptionChoice {
                id: (*m).into(),
                label: (*label).into(),
                hint: Some((*hint).into()),
                mutations,
            }
        })
        .collect();
    let mut axes = vec![(
        "correlation.model".to_string(),
        OptionAxis {
            label: "heat-transfer model",
            current_option_id: str_of(corr, "model").map(str::to_string),
            holder: Holder::Correlation(id.clone()),
            choices: model_choices,
        },
    )];
    // The front gate is a TT-WF state; it is meaningless on any other model.
    if str_of(corr, "model") == Some("ttWf") {
        axes.push((
            "correlation.fluidFront".to_string(),
            toggle_axis(
                "fluid-front gate",
                "fluidFront",
                (
                    "Ungated",
                    Some("dry-side exchange independent of the transported front"),
                ),
                (
                    "on",
                    "Front-gated dry side",
                    Some("q_dry scaled by the transported cryogenic fraction"),
                ),
                Value::Bool(true),
                corr.get("fluidFront").and_then(Value::as_bool) == Some(true),
                Holder::Correlation(id),
            ),
        ));
    }
    axes
}

/// Every categorical axis of a target's element, keyed by field name.
fn option_axes_for(root: &Value, target: &SweepTarget) -> Vec<(String, OptionAxis)> {
    match target {
        SweepTarget::SolidNode { id, .. } => find(root, "solidNodes", id)
            .map(solid_node_option_axes)
            .unwrap_or_default(),
        SweepTarget::Branch { id, .. } => find(root, "branches", id)
            .map(branch_option_axes)
            .unwrap_or_default(),
        SweepTarget::Conductor { id, .. } => find(root, "conductors", id)
            .map(conductor_option_axes)
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Public view of an axis (no mutations) for a resolved descriptor.
fn option_descriptor(
    target: SweepTarget,
    element_label: &str,
    axis: &OptionAxis,
) -> OptionSweepDescriptor {
    OptionSweepDescriptor {
        target,
        label: format!("{element_label} · {}", axis.label),
        options: axis
            .choices
            .iter()
            .map(|c| SweepOption {
                id: c.id.clone(),
                label: c.label.clone(),
                hint: c.hint.clone(),
            })
            .collect(),
        current_option_id: axis.current_option_id.clone(),
    }
}

/* ------------------------------------------------------------------ */
/* Public API                                                          */
/* ------------------------------------------------------------------ */

fn config_json(config: &NetworkConfig) -> Value {
    serde_json::to_value(config).expect("a NetworkConfig always serializes")
}

/// All currently sweepable targets of a config (numeric fields holding a finite
/// scalar, plus the categorical axes of each element), in a stable order:
/// settings, fluid nodes, solid nodes, branches, conductors, interfaces, each
/// in config order and each element's numeric fields before its option axes.
pub fn list_sweep_targets(config: &NetworkConfig) -> Vec<SweepTargetDescriptor> {
    list_sweep_targets_json(&config_json(config))
}

fn list_sweep_targets_json(root: &Value) -> Vec<SweepTargetDescriptor> {
    let mut out = Vec::new();
    let num = |d: NumericSweepDescriptor| SweepTargetDescriptor::Numeric(d);
    let opt = |d: OptionSweepDescriptor| SweepTargetDescriptor::Options(d);

    let settings = root.get("settings").unwrap_or(&Value::Null);
    for (field, spec) in SETTINGS_FIELDS {
        if let Some(v) = finite(settings.get(field)) {
            out.push(num(descriptor(
                SweepTarget::settings(field),
                format!("Settings · {field}"),
                spec,
                v,
            )));
        }
    }

    for node in list(root, "nodes") {
        let id = str_of(node, "id").unwrap_or("");
        for (field, spec) in FLUID_NODE_FIELDS {
            if let Some(v) = finite(node.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::node(id, field),
                    format!("Node {} · {field}", element_name(node)),
                    spec,
                    v,
                )));
            }
        }
    }

    for s_node in list(root, "solidNodes") {
        let id = str_of(s_node, "id").unwrap_or("");
        let name = solid_node_name(s_node);
        let ambient = str_of(s_node, "type") == Some("ambient");
        for (field, spec) in SOLID_NODE_FIELDS {
            // mass / cp are meaningful only for type:'solid'.
            if ambient && (*field == "mass" || *field == "cp") {
                continue;
            }
            if let Some(v) = finite(s_node.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::solid_node(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
        for (field, axis) in solid_node_option_axes(s_node) {
            out.push(opt(option_descriptor(
                SweepTarget::solid_node(id, &field),
                &name,
                &axis,
            )));
        }
    }

    for branch in list(root, "branches") {
        let id = str_of(branch, "id").unwrap_or("");
        let name = branch_name(branch);
        let comp = branch.get("component").unwrap_or(&Value::Null);
        let table = component_fields(str_of(comp, "type").unwrap_or("")).unwrap_or(&[]);
        for (field, spec) in table {
            if let Some(v) = finite(comp.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::branch(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
        for (field, axis) in branch_option_axes(branch) {
            out.push(opt(option_descriptor(
                SweepTarget::branch(id, &field),
                &name,
                &axis,
            )));
        }
    }

    for conductor in list(root, "conductors") {
        let id = str_of(conductor, "id").unwrap_or("");
        let name = conductor_name(conductor);
        let t = conductor.get("type").unwrap_or(&Value::Null);
        let kind = str_of(t, "kind").unwrap_or("");
        for (field, spec) in conductor_fields(kind).unwrap_or(&[]) {
            if let Some(v) = finite(t.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::conductor(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
        if kind == "convection"
            && let Some(corr) = t.get("correlation").filter(|c| c.is_object())
        {
            for (sub, spec) in CORRELATION_FIELDS {
                if let Some(v) = finite(corr.get(sub)) {
                    out.push(num(descriptor(
                        SweepTarget::conductor(id, &format!("correlation.{sub}")),
                        format!("{name} · correlation.{sub}"),
                        spec,
                        v,
                    )));
                }
            }
        }
        for (field, axis) in conductor_option_axes(conductor) {
            out.push(opt(option_descriptor(
                SweepTarget::conductor(id, &field),
                &name,
                &axis,
            )));
        }
    }

    for itf in list(root, "interfaces") {
        let id = str_of(itf, "id").unwrap_or("");
        let name = interface_name(itf);
        for (field, spec) in INTERFACE_FIELDS {
            if let Some(v) = finite(itf.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::interface(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
    }

    for tank in list(root, "tanks") {
        let id = str_of(tank, "id").unwrap_or("");
        let name = tank_name(tank);
        for (field, spec) in TANK_FIELDS {
            if let Some(v) = finite(at_path(tank, field)) {
                out.push(num(descriptor(
                    SweepTarget::tank(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
    }

    for shaft in list(root, "shafts") {
        let id = str_of(shaft, "id").unwrap_or("");
        let name = shaft_name(shaft);
        for (field, spec) in SHAFT_FIELDS {
            if let Some(v) = finite(shaft.get(field)) {
                out.push(num(descriptor(
                    SweepTarget::shaft(id, field),
                    format!("{name} · {field}"),
                    spec,
                    v,
                )));
            }
        }
    }
    out
}

/// Resolve a target against a config.  The element must exist, and the field
/// must either be one of the element's categorical axes or currently hold a
/// finite scalar number.
pub fn resolve_sweep_target(
    config: &NetworkConfig,
    target: &SweepTarget,
) -> Result<SweepTargetDescriptor, String> {
    resolve_json(&config_json(config), target)
}

fn resolve_json(root: &Value, target: &SweepTarget) -> Result<SweepTargetDescriptor, String> {
    if matches!(
        target,
        SweepTarget::SolidNode { .. } | SweepTarget::Branch { .. } | SweepTarget::Conductor { .. }
    ) && let Some((_, axis)) = option_axes_for(root, target)
        .into_iter()
        .find(|(k, _)| k == target.field())
    {
        if axis.choices.is_empty() {
            return Err(format!(
                "{} on {} offers no options in this model",
                target.field(),
                target.id().unwrap_or("settings")
            ));
        }
        let name = match target {
            SweepTarget::SolidNode { id, .. } => {
                solid_node_name(find(root, "solidNodes", id).unwrap_or(&Value::Null))
            }
            SweepTarget::Branch { id, .. } => {
                branch_name(find(root, "branches", id).unwrap_or(&Value::Null))
            }
            SweepTarget::Conductor { id, .. } => {
                conductor_name(find(root, "conductors", id).unwrap_or(&Value::Null))
            }
            _ => String::new(),
        };
        return Ok(SweepTargetDescriptor::Options(option_descriptor(
            target.clone(),
            &name,
            &axis,
        )));
    }

    let num = |d: NumericSweepDescriptor| Ok(SweepTargetDescriptor::Numeric(d));
    match target {
        SweepTarget::Settings { field } => {
            let Some(spec) = lookup(SETTINGS_FIELDS, field) else {
                return Err(format!("Unknown settings sweep field {}", js(field)));
            };
            let Some(v) = finite(root.get("settings").and_then(|s| s.get(field))) else {
                return Err(format!("settings.{field} is not set to a finite number"));
            };
            num(descriptor(
                target.clone(),
                format!("Settings · {field}"),
                &spec,
                v,
            ))
        }
        SweepTarget::Node { id, field } => {
            let Some(node) = find(root, "nodes", id) else {
                return Err(format!("Unknown fluid node: {id}"));
            };
            let Some(spec) = lookup(FLUID_NODE_FIELDS, field) else {
                return Err(format!("Node {id} has no sweepable field {}", js(field)));
            };
            if let Some(expr) = expr_of(node.get(field)) {
                return Err(formula_bound_error(
                    &format!("Node {id} field {field}"),
                    expr,
                ));
            }
            let Some(v) = finite(node.get(field)) else {
                return Err(format!(
                    "Node {id} field {field} is not set to a finite number"
                ));
            };
            num(descriptor(
                target.clone(),
                format!("Node {} · {field}", element_name(node)),
                &spec,
                v,
            ))
        }
        SweepTarget::SolidNode { id, field } => {
            let Some(s_node) = find(root, "solidNodes", id) else {
                return Err(format!("Unknown solid node: {id}"));
            };
            // The node's option fields were handled above; anything left must be
            // one of the numeric fields.
            let Some(spec) = lookup(SOLID_NODE_FIELDS, field) else {
                let mut valid: Vec<String> = SOLID_NODE_FIELDS
                    .iter()
                    .map(|(k, _)| (*k).to_string())
                    .collect();
                valid.extend(solid_node_option_axes(s_node).into_iter().map(|(k, _)| k));
                return Err(format!(
                    "Solid node {id} has no sweepable field {} (sweepable: {})",
                    js(field),
                    valid.join(", ")
                ));
            };
            if str_of(s_node, "type") == Some("ambient") && (field == "mass" || field == "cp") {
                return Err(format!(
                    "Ambient node {id} has no thermal-mass field {field}"
                ));
            }
            let Some(v) = finite(s_node.get(field)) else {
                return Err(if field == "cp" {
                    format!(
                        "Solid node {id} cp is not a plain number (table/material forms are not \
                         sweepable)"
                    )
                } else {
                    format!("Solid node {id} field {field} is not set to a finite number")
                });
            };
            num(descriptor(
                target.clone(),
                format!("{} · {field}", solid_node_name(s_node)),
                &spec,
                v,
            ))
        }
        SweepTarget::Branch { id, field } => {
            let Some(branch) = find(root, "branches", id) else {
                return Err(format!("Unknown branch: {id}"));
            };
            let (spec, v) = component_field(branch, field)?;
            num(descriptor(
                target.clone(),
                format!("{} · {field}", branch_name(branch)),
                &spec,
                v,
            ))
        }
        SweepTarget::Conductor { id, field } => {
            let Some(conductor) = find(root, "conductors", id) else {
                return Err(format!("Unknown conductor: {id}"));
            };
            let (spec, v) = conductor_field(conductor, field)?;
            num(descriptor(
                target.clone(),
                format!("{} · {field}", conductor_name(conductor)),
                &spec,
                v,
            ))
        }
        SweepTarget::Interface { id, field } => {
            let Some(itf) = find(root, "interfaces", id) else {
                return Err(format!("Unknown interface: {id}"));
            };
            let Some(spec) = lookup(INTERFACE_FIELDS, field) else {
                let valid: Vec<&str> = INTERFACE_FIELDS.iter().map(|(k, _)| *k).collect();
                return Err(format!(
                    "Interface {id} has no sweepable field {} (sweepable: {})",
                    js(field),
                    valid.join(", ")
                ));
            };
            let Some(v) = finite(itf.get(field)) else {
                return Err(format!(
                    "Interface {id} field {field} is not set to a finite number"
                ));
            };
            num(descriptor(
                target.clone(),
                format!("{} · {field}", interface_name(itf)),
                &spec,
                v,
            ))
        }
        SweepTarget::Tank { id, field } => {
            let Some(tank) = find(root, "tanks", id) else {
                return Err(format!("Unknown tank: {id}"));
            };
            let Some(spec) = lookup(TANK_FIELDS, field) else {
                let valid: Vec<&str> = TANK_FIELDS.iter().map(|(k, _)| *k).collect();
                return Err(format!(
                    "Tank {id} has no sweepable field {} (sweepable: {})",
                    js(field),
                    valid.join(", ")
                ));
            };
            let Some(v) = finite(at_path(tank, field)) else {
                return Err(format!(
                    "Tank {id} field {field} is not set to a finite number"
                ));
            };
            num(descriptor(
                target.clone(),
                format!("{} · {field}", tank_name(tank)),
                &spec,
                v,
            ))
        }
        SweepTarget::Shaft { id, field } => {
            let Some(shaft) = find(root, "shafts", id) else {
                return Err(format!("Unknown shaft: {id}"));
            };
            let Some(spec) = lookup(SHAFT_FIELDS, field) else {
                let valid: Vec<&str> = SHAFT_FIELDS.iter().map(|(k, _)| *k).collect();
                return Err(format!(
                    "Shaft {id} has no sweepable field {} (sweepable: {})",
                    js(field),
                    valid.join(", ")
                ));
            };
            let value = shaft.get(field);
            if let Some(expr) = expr_of(value) {
                return Err(formula_bound_error(
                    &format!("Shaft {id} field {field}"),
                    expr,
                ));
            }
            let Some(v) = finite(value) else {
                return Err(format!(
                    "Shaft {id} field {field} is not set to a finite number"
                ));
            };
            num(descriptor(
                target.clone(),
                format!("{} · {field}", shaft_name(shaft)),
                &spec,
                v,
            ))
        }
    }
}

/// A deep-new config with exactly the target field set to `value`: a finite SI
/// number for a numeric target, a registry option id for a categorical one.  The
/// input is never mutated.  Errors when the target does not currently resolve or
/// the value does not suit its axis: callers handling user input should use
/// [`resolve_sweep_target`] / `validate_sweep_definition` first.
pub fn apply_sweep_value(
    config: &NetworkConfig,
    target: &SweepTarget,
    value: &SweepValue,
) -> Result<NetworkConfig, String> {
    let root = config_json(config);
    let resolved = resolve_json(&root, target).map_err(|e| format!("applySweepValue: {e}"))?;
    let mut next = root.clone();

    if let SweepTargetDescriptor::Options(_) = resolved {
        let (_, axis) = option_axes_for(&root, target)
            .into_iter()
            .find(|(k, _)| k == target.field())
            .expect("an option descriptor comes from an option axis");
        let wanted = match value {
            SweepValue::Option(id) => id.clone(),
            SweepValue::Number(n) => js_number_to_string(*n),
        };
        let choice = match value {
            SweepValue::Option(_) => axis.choices.iter().find(|c| c.id == wanted),
            SweepValue::Number(_) => None,
        };
        let Some(choice) = choice else {
            let ids: Vec<&str> = axis.choices.iter().map(|c| c.id.as_str()).collect();
            return Err(format!(
                "applySweepValue: {} is not an option of {} (options: {})",
                js(&wanted),
                target.field(),
                ids.join(", ")
            ));
        };
        let Some(holder) = holder_mut(&mut next, &axis.holder) else {
            return Err(format!(
                "applySweepValue: could not locate {} on {}",
                target.field(),
                target.id().unwrap_or("settings")
            ));
        };
        for m in &choice.mutations {
            match m {
                Mutation::Set(k, v) => {
                    holder.insert((*k).into(), v.clone());
                }
                Mutation::Remove(k) => {
                    holder.remove(*k);
                }
            }
        }
        return rebuild(next);
    }

    let number = match value {
        SweepValue::Number(n) if n.is_finite() => *n,
        SweepValue::Number(n) => {
            return Err(format!(
                "applySweepValue: value must be finite (got {})",
                js_number_to_string(*n)
            ));
        }
        SweepValue::Option(s) => {
            return Err(format!("applySweepValue: value must be finite (got {s})"));
        }
    };
    let json_number = serde_json::Number::from_f64(number)
        .map(Value::Number)
        .expect("finite");
    let slot: Option<&mut Value> = match target {
        SweepTarget::Settings { field } => next.get_mut("settings").and_then(|s| s.get_mut(field)),
        SweepTarget::Node { id, field } => entity_mut(&mut next, "nodes", id, None, field),
        SweepTarget::SolidNode { id, field } => {
            entity_mut(&mut next, "solidNodes", id, None, field)
        }
        SweepTarget::Branch { id, field } => {
            entity_mut(&mut next, "branches", id, Some("component"), field)
        }
        SweepTarget::Conductor { id, field } => {
            if let Some(sub) = field.strip_prefix("correlation.") {
                entity_mut(&mut next, "conductors", id, Some("type"), "correlation")
                    .and_then(|c| c.get_mut(sub))
            } else {
                entity_mut(&mut next, "conductors", id, Some("type"), field)
            }
        }
        SweepTarget::Interface { id, field } => {
            entity_mut(&mut next, "interfaces", id, None, field)
        }
        SweepTarget::Shaft { id, field } => entity_mut(&mut next, "shafts", id, None, field),
        SweepTarget::Tank { id, field } => next
            .get_mut("tanks")
            .and_then(Value::as_array_mut)
            .and_then(|l| l.iter_mut().find(|e| str_of(e, "id") == Some(id.as_str())))
            .and_then(|el| at_path_mut(el, field)),
    };
    match slot {
        Some(s) => *s = json_number,
        None => {
            return Err(format!(
                "applySweepValue: could not locate {} on {}",
                target.field(),
                target.id().unwrap_or("settings")
            ));
        }
    }
    rebuild(next)
}

/// The value slot `field` of element `id` of list `key` (inside `inner`, a
/// nested object, when given).
fn entity_mut<'a>(
    root: &'a mut Value,
    key: &str,
    id: &str,
    inner: Option<&str>,
    field: &str,
) -> Option<&'a mut Value> {
    let el = root
        .get_mut(key)?
        .as_array_mut()?
        .iter_mut()
        .find(|e| str_of(e, "id") == Some(id))?;
    let holder = match inner {
        Some(k) => el.get_mut(k)?,
        None => el,
    };
    holder.as_object_mut()?.get_mut(field)
}

/// Back to a typed config: a rejected write is an error, never a corrupt model.
fn rebuild(value: Value) -> Result<NetworkConfig, String> {
    serde_json::from_value(value)
        .map_err(|e| format!("applySweepValue: the modified config is not valid: {e}"))
}
