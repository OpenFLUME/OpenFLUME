//! Versioned runtime boundary decoder for [`NetworkConfig`].
//!
//! Port of `src/core/config.ts`.  `validate_network` assumes a well-typed
//! `NetworkConfig`; [`decode_network_config`] is the boundary layer for
//! untrusted input — file uploads, autosave hydration, worker messages.
//!
//! Decoding is two stages:
//!
//! 1. A structural pre-pass over the raw JSON that reproduces the TypeScript
//!    decoder's checks, error codes and dotted paths exactly (the UI and the
//!    tests key off them), and applies the two legacy migrations (a
//!    top-level `z` is folded into `position.z`; `orificeCompressible` is
//!    renamed `orifice`).  It also rejects any JSON `null`: `null` is never
//!    a legal value in a `NetworkConfig` (it is the deletion marker of
//!    variant patches, which are exempt), so an optional field is either
//!    absent or has a value.
//! 2. Typed deserialisation into [`NetworkConfig`], whose serde derives
//!    enforce the leaf types the TypeScript decoder left to
//!    `validate_network`.
//!
//! # Unknown fields
//!
//! Unknown fields are **rejected** at every level (`deny_unknown_fields`),
//! with code `invalid-type` and the path of the unknown key.  The TypeScript
//! decoder passed unknown keys through untouched; a typed Rust model cannot
//! carry them, so the choices were to drop them silently (a typo in an
//! optional field, or a field written by a newer build, would vanish and
//! change the physics without notice) or to reject.  Rejecting is also what
//! the user manual promises ("Decoding rejects unknown structure before
//! validation runs").  The one exception is the legacy `z` alias on nodes and
//! solids, which is migrated rather than rejected.  Every TypeScript example
//! and fixture decodes under this policy.
//!
//! Missing required fields and wrongly-typed leaves are decode errors rather
//! than semantic-validation messages, since a typed config cannot represent
//! them.
//!
//! This is NOT exhaustive semantic validation: duplicate ids, ranges and
//! cross-references remain `validate_network`'s job.

use std::fmt;

use serde_json::{Map, Value};

use crate::schema::NetworkConfig;
pub use crate::schema::SUPPORTED_CONFIG_VERSION;
use crate::text::js::{js_string, js_stringify};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfigDecodeErrorCode {
    /// Top-level value (or a required object field) is not a plain object.
    NotAnObject,
    /// A required field is absent.
    MissingField,
    /// A field is present but has the wrong shape.
    InvalidType,
    /// `meta.version` is not a version this build supports.
    UnsupportedVersion,
}

impl ConfigDecodeErrorCode {
    /// The TypeScript code string (`"not-an-object"`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            ConfigDecodeErrorCode::NotAnObject => "not-an-object",
            ConfigDecodeErrorCode::MissingField => "missing-field",
            ConfigDecodeErrorCode::InvalidType => "invalid-type",
            ConfigDecodeErrorCode::UnsupportedVersion => "unsupported-version",
        }
    }
}

impl fmt::Display for ConfigDecodeErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured decode failure: `path` locates the value, `code` classifies the
/// problem.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ConfigDecodeError {
    pub code: ConfigDecodeErrorCode,
    /// Dotted path to the offending value, e.g. `"meta.version"` or
    /// `"nodes[2].component"`; empty for the top-level value.
    pub path: String,
    /// Full message, prefixed with the path (`"<path>: <detail>"`) like the
    /// TypeScript `Error.message`.
    pub message: String,
}

impl ConfigDecodeError {
    fn new(code: ConfigDecodeErrorCode, path: impl Into<String>, detail: impl AsRef<str>) -> Self {
        let path = path.into();
        let message = if path.is_empty() {
            detail.as_ref().to_string()
        } else {
            format!("{path}: {}", detail.as_ref())
        };
        ConfigDecodeError {
            code,
            path,
            message,
        }
    }

    fn invalid(path: impl Into<String>, detail: impl AsRef<str>) -> Self {
        Self::new(ConfigDecodeErrorCode::InvalidType, path, detail)
    }

    fn missing(path: impl Into<String>, detail: impl AsRef<str>) -> Self {
        Self::new(ConfigDecodeErrorCode::MissingField, path, detail)
    }
}

type Result<T> = std::result::Result<T, ConfigDecodeError>;

/// Per-element structural check of an object array.
type ElementCheck = fn(&Map<String, Value>, &str) -> Result<()>;

/* ------------------------------------------------------------------ */
/* Static formula-field tables (mirror formulaFields.ts)               */
/* ------------------------------------------------------------------ */

const BINDABLE_NODE_FIELDS: [&str; 4] = ["pressure", "temperature", "volume", "heatInput"];
const BINDABLE_SOLID_FIELDS: [&str; 3] = ["temperature", "mass", "heatInput"];
const BINDABLE_POSITION_AXES: [&str; 3] = ["x", "y", "z"];

/// Formula-bindable component fields per component type; also the exact list
/// of known component types.
const BINDABLE_COMPONENT_FIELDS: &[(&str, &[&str])] = &[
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

const BINDABLE_CONDUCTOR_FIELDS: &[(&str, &[&str])] = &[
    ("conduction", &["area", "length"]),
    ("convection", &["h", "area"]),
    ("radiation", &["emissivity", "area", "viewFactor"]),
];

const BINDABLE_CORRELATION_FIELDS: [&str; 7] = [
    "diameter",
    "flowArea",
    "axialPosition",
    "inletLiquidReynolds",
    "segmentLength",
    "frontEnergyFactor",
    "rewetHysteresisOffsetK",
];

fn lookup<'a>(table: &'a [(&str, &[&str])], key: &str) -> Option<&'a [&'a str]> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/* ------------------------------------------------------------------ */
/* Structural helpers                                                  */
/* ------------------------------------------------------------------ */

/// JavaScript-`typeof`-style description used in messages.
fn describe(value: Option<&Value>) -> &'static str {
    match value {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Array(_)) => "an array",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Object(_)) => "object",
    }
}

/// Required plain-object field.
fn require_object<'a>(value: Option<&'a Value>, path: &str) -> Result<&'a Map<String, Value>> {
    match value {
        None => Err(ConfigDecodeError::missing(
            path,
            "required object is missing",
        )),
        Some(Value::Object(m)) => Ok(m),
        other => Err(ConfigDecodeError::invalid(
            path,
            format!("expected an object, got {}", describe(other)),
        )),
    }
}

/// Required array field.
fn require_array<'a>(value: Option<&'a Value>, path: &str) -> Result<&'a Vec<Value>> {
    match value {
        None => Err(ConfigDecodeError::missing(
            path,
            "required array is missing",
        )),
        Some(Value::Array(a)) => Ok(a),
        other => Err(ConfigDecodeError::invalid(
            path,
            format!("expected an array, got {}", describe(other)),
        )),
    }
}

/// Optional array field: absent is fine; present must be an array.
fn optional_array<'a>(value: Option<&'a Value>, path: &str) -> Result<Option<&'a Vec<Value>>> {
    match value {
        None => Ok(None),
        Some(Value::Array(a)) => Ok(Some(a)),
        other => Err(ConfigDecodeError::invalid(
            path,
            format!("expected an array, got {}", describe(other)),
        )),
    }
}

/// Optional plain-object field: absent is fine; present must be an object.
fn optional_object<'a>(
    value: Option<&'a Value>,
    path: &str,
) -> Result<Option<&'a Map<String, Value>>> {
    match value {
        None => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        other => Err(ConfigDecodeError::invalid(
            path,
            format!("expected an object, got {}", describe(other)),
        )),
    }
}

/// Every element of `arr` must be a plain object; `check` runs per element.
fn check_elements(arr: &[Value], path: &str, check: Option<ElementCheck>) -> Result<()> {
    for (i, el) in arr.iter().enumerate() {
        let el_path = format!("{path}[{i}]");
        match el {
            Value::Object(m) => {
                if let Some(check) = check {
                    check(m, &el_path)?;
                }
            }
            other => {
                return Err(ConfigDecodeError::invalid(
                    el_path,
                    format!("expected an object, got {}", describe(Some(other))),
                ));
            }
        }
    }
    Ok(())
}

/// Schedule/table field (`[[t, v], …]` pairs).  Validation indexes pair
/// elements, so a non-array pair is rejected here with a precise path.
fn check_pairs(value: Option<&Value>, path: &str) -> Result<()> {
    let Some(value) = value else { return Ok(()) };
    let Value::Array(items) = value else {
        return Err(ConfigDecodeError::invalid(
            path,
            format!("expected an array of pairs, got {}", describe(Some(value))),
        ));
    };
    for (i, item) in items.iter().enumerate() {
        if !item.is_array() {
            return Err(ConfigDecodeError::invalid(
                format!("{path}[{i}]"),
                format!("expected a pair array, got {}", describe(Some(item))),
            ));
        }
    }
    Ok(())
}

/// Solid-property spec (number | `{ table }` | `{ material }` |
/// `{ expression, tRange }` | `{ timeTable }`); only the table row shapes and
/// the `tRange` pair are checked here.
fn check_solid_property_spec(value: Option<&Value>, path: &str) -> Result<()> {
    let Some(Value::Object(m)) = value else {
        return Ok(());
    };
    check_pairs(m.get("table"), &format!("{path}.table"))?;
    check_pairs(m.get("timeTable"), &format!("{path}.timeTable"))?;
    if let Some(t_range) = m.get("tRange") {
        let ok = matches!(t_range, Value::Array(a) if a.len() == 2);
        if !ok {
            return Err(ConfigDecodeError::invalid(
                format!("{path}.tRange"),
                format!(
                    "expected a [Tmin, Tmax] pair, got {}",
                    describe(Some(t_range))
                ),
            ));
        }
    }
    Ok(())
}

/// Formula-bindable field (schema `Param`): a finite number or a formula
/// object `{ expr: string }` with no extra keys.  Anything else at an
/// allowlisted position is malformed structural input.
fn check_number_or_expression(value: Option<&Value>, path: &str) -> Result<()> {
    let Some(value) = value else { return Ok(()) };
    match value {
        Value::Number(n) => {
            if n.as_f64().is_some_and(f64::is_finite) {
                Ok(())
            } else {
                Err(ConfigDecodeError::invalid(
                    path,
                    "expected a finite number, got number",
                ))
            }
        }
        Value::Object(m) => {
            if matches!(m.get("expr"), Some(Value::String(_))) && m.len() == 1 {
                return Ok(());
            }
            if let Some(expr) = m.get("expr") {
                if !expr.is_string() {
                    return Err(ConfigDecodeError::invalid(
                        format!("{path}.expr"),
                        format!(
                            "expression object's \"expr\" must be a string, got {}",
                            describe(Some(expr))
                        ),
                    ));
                }
                // The TypeScript decoder reported this case with the same
                // "must be a string" text even though it is a string; say
                // what is actually wrong.
                let extra = m.keys().find(|k| *k != "expr").map_or("", String::as_str);
                return Err(ConfigDecodeError::invalid(
                    path,
                    format!(
                        "expression object has unexpected key {} (only \"expr\" is allowed)",
                        js_string(extra)
                    ),
                ));
            }
            Err(ConfigDecodeError::invalid(
                path,
                "expected a number or { expr: string }, got object",
            ))
        }
        other => Err(ConfigDecodeError::invalid(
            path,
            format!(
                "expected a number or {{ expr: string }}, got {}",
                describe(Some(other))
            ),
        )),
    }
}

fn check_physical_position(value: Option<&Value>, path: &str) -> Result<()> {
    if value.is_none() {
        return Ok(());
    }
    let pos = require_object(value, path)?;
    for axis in BINDABLE_POSITION_AXES {
        check_number_or_expression(pos.get(axis), &format!("{path}.{axis}"))?;
    }
    Ok(())
}

/// Stage-1 `nodes[].z` alias → `position.z`.  The alias is always removed;
/// a non-finite or non-numeric value is dropped, an existing `position.z`
/// wins.
fn migrate_legacy_elevation(node: &mut Map<String, Value>) {
    let z = node.remove("z");
    let Some(z) = z.as_ref().and_then(Value::as_f64).filter(|z| z.is_finite()) else {
        return;
    };
    let mut pos = match node.remove("position") {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    if !pos.contains_key("z") {
        pos.insert("z".into(), Value::from(z));
    }
    node.insert("position".into(), Value::Object(pos));
}

/// Pre-unification configs authored a separate `orificeCompressible`
/// component type. `orifice` now picks the same isentropic closure
/// automatically from the branch's fluid model, so the two types are
/// behaviorally identical — this only renames the type string, run before
/// validation so old saved networks keep loading.
fn migrate_legacy_orifice_compressible(branch: &mut Map<String, Value>) {
    if let Some(Value::Object(component)) = branch.get_mut("component")
        && component.get("type").and_then(Value::as_str) == Some("orificeCompressible")
    {
        component.insert("type".into(), Value::String("orifice".into()));
    }
}

fn check_fluid_spec(spec: &Map<String, Value>, path: &str) -> Result<()> {
    let known = matches!(
        spec.get("model").and_then(Value::as_str),
        Some("incompressible" | "idealGas" | "expandableLiquid" | "realFluid")
    );
    if !known {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.model"),
            format!("unknown fluid model {}", describe(spec.get("model"))),
        ));
    }
    Ok(())
}

fn check_node(node: &Map<String, Value>, path: &str) -> Result<()> {
    let ty = node.get("type");
    if !matches!(ty.and_then(Value::as_str), Some("internal" | "boundary")) {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.type"),
            format!(
                "expected \"internal\" or \"boundary\", got {}",
                describe(ty)
            ),
        ));
    }
    if let Some(fluid) = node.get("fluid")
        && !fluid.is_string()
    {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.fluid"),
            format!("expected a string, got {}", describe(Some(fluid))),
        ));
    }
    check_pairs(
        node.get("pressureSchedule"),
        &format!("{path}.pressureSchedule"),
    )?;
    check_pairs(
        node.get("temperatureSchedule"),
        &format!("{path}.temperatureSchedule"),
    )?;
    check_physical_position(node.get("position"), &format!("{path}.position"))?;
    for field in BINDABLE_NODE_FIELDS {
        check_number_or_expression(node.get(field), &format!("{path}.{field}"))?;
    }
    if let Some(Value::Object(cushion)) = node.get("gasCushion") {
        for field in ["initialGasVolume", "polytropicIndex"] {
            check_number_or_expression(cushion.get(field), &format!("{path}.gasCushion.{field}"))?;
        }
    }
    Ok(())
}

fn check_solid_node(node: &Map<String, Value>, path: &str) -> Result<()> {
    let ty = node.get("type");
    if !matches!(ty.and_then(Value::as_str), Some("solid" | "ambient")) {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.type"),
            format!("expected \"solid\" or \"ambient\", got {}", describe(ty)),
        ));
    }
    check_pairs(
        node.get("temperatureSchedule"),
        &format!("{path}.temperatureSchedule"),
    )?;
    check_solid_property_spec(node.get("cp"), &format!("{path}.cp"))?;
    check_physical_position(node.get("position"), &format!("{path}.position"))?;
    for field in BINDABLE_SOLID_FIELDS {
        check_number_or_expression(node.get(field), &format!("{path}.{field}"))?;
    }
    Ok(())
}

fn check_branch(branch: &Map<String, Value>, path: &str) -> Result<()> {
    let c_path = format!("{path}.component");
    // Validation reads branch.component.type unconditionally.
    let component = require_object(branch.get("component"), &c_path)?;
    let ty = component
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| lookup(BINDABLE_COMPONENT_FIELDS, t).is_some());
    let Some(ty) = ty else {
        return Err(ConfigDecodeError::invalid(
            format!("{c_path}.type"),
            format!(
                "unknown branch component type {}",
                describe(component.get("type"))
            ),
        ));
    };
    check_pairs(
        component.get("positionSchedule"),
        &format!("{c_path}.positionSchedule"),
    )?;
    check_pairs(
        component.get("massFlowSchedule"),
        &format!("{c_path}.massFlowSchedule"),
    )?;
    check_pairs(component.get("curve"), &format!("{c_path}.curve"))?;
    check_pairs(component.get("points"), &format!("{c_path}.points"))?;
    if let Some(params) = component.get("params")
        && !params.is_object()
    {
        return Err(ConfigDecodeError::invalid(
            format!("{c_path}.params"),
            format!("expected an object, got {}", describe(Some(params))),
        ));
    }
    if let Some(Value::Object(k)) = component.get("k") {
        check_pairs(k.get("kTable"), &format!("{c_path}.k.kTable"))?;
    }
    // Formula-bindable geometry fields: number | { expr: string }.
    for field in lookup(BINDABLE_COMPONENT_FIELDS, ty).unwrap_or(&[]) {
        check_number_or_expression(component.get(*field), &format!("{c_path}.{field}"))?;
    }
    Ok(())
}

fn check_conductor(conductor: &Map<String, Value>, path: &str) -> Result<()> {
    // Validation reads conductor.type.kind unconditionally.
    let type_path = format!("{path}.type");
    let ty = require_object(conductor.get("type"), &type_path)?;
    let kind = ty
        .get("kind")
        .and_then(Value::as_str)
        .filter(|k| lookup(BINDABLE_CONDUCTOR_FIELDS, k).is_some());
    let Some(kind) = kind else {
        return Err(ConfigDecodeError::invalid(
            format!("{type_path}.kind"),
            format!("unknown conductor kind {}", describe(ty.get("kind"))),
        ));
    };
    if kind == "conduction" {
        // Constant-k formulas (`{ expr }`) resolve in param_bindings before
        // semantic validation; the T-dependent SolidPropertySpec shapes are
        // checked here so a malformed table cannot crash validation.
        let k = ty.get("k");
        let is_formula = matches!(k, Some(Value::Object(m))
            if m.len() == 1 && matches!(m.get("expr"), Some(Value::String(_))));
        if !is_formula {
            check_solid_property_spec(k, &format!("{type_path}.k"))?;
        }
    }
    for field in lookup(BINDABLE_CONDUCTOR_FIELDS, kind).unwrap_or(&[]) {
        check_number_or_expression(ty.get(*field), &format!("{type_path}.{field}"))?;
    }
    if let Some(Value::Object(correlation)) = ty.get("correlation") {
        let c_path = format!("{type_path}.correlation");
        for field in BINDABLE_CORRELATION_FIELDS {
            check_number_or_expression(correlation.get(field), &format!("{c_path}.{field}"))?;
        }
        // 'custom' model: validation's finite-number walk needs a plain object.
        if let Some(params) = correlation.get("params")
            && !params.is_object()
        {
            return Err(ConfigDecodeError::invalid(
                format!("{c_path}.params"),
                format!("expected an object, got {}", describe(Some(params))),
            ));
        }
    }
    Ok(())
}

/// Structural shape of one simulation variant (see `variants`).
fn check_variant(variant: &Map<String, Value>, path: &str) -> Result<()> {
    let name = variant.get("name");
    if !matches!(name, Some(Value::String(s)) if !s.is_empty()) {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.name"),
            format!("expected a non-empty string, got {}", describe(name)),
        ));
    }
    let Some(patch) = variant.get("patch") else {
        return Ok(());
    };
    let patch = require_object(Some(patch), &format!("{path}.patch"))?;
    for key in [
        "settings",
        "fluid",
        "fields",
        "nodes",
        "branches",
        "solidNodes",
        "conductors",
        "added",
    ] {
        // The path omits ".patch" like the TypeScript decoder it mirrors.
        optional_object(patch.get(key), &format!("{path}.{key}"))?;
    }
    if let Some(removed) = patch.get("removed") {
        let removed = require_array(Some(removed), &format!("{path}.patch.removed"))?;
        for (i, id) in removed.iter().enumerate() {
            if !id.is_string() {
                return Err(ConfigDecodeError::invalid(
                    format!("{path}.patch.removed[{i}]"),
                    format!("expected a string id, got {}", describe(Some(id))),
                ));
            }
        }
    }
    Ok(())
}

fn check_note(note: &Map<String, Value>, path: &str) -> Result<()> {
    // The canvas and the text projection both render `text` as a string.
    let text = note.get("text");
    if !matches!(text, Some(Value::String(_))) {
        return Err(ConfigDecodeError::invalid(
            format!("{path}.text"),
            format!("expected a string, got {}", describe(text)),
        ));
    }
    // Absent size means "auto"; a present size is used directly as a px box.
    for field in ["width", "height"] {
        let Some(value) = note.get(field) else {
            continue;
        };
        let ok = value.as_f64().is_some_and(|v| v.is_finite() && v > 0.0);
        if !ok {
            return Err(ConfigDecodeError::invalid(
                format!("{path}.{field}"),
                format!(
                    "expected a positive finite number, got {}",
                    describe(Some(value))
                ),
            ));
        }
    }
    Ok(())
}

fn check_controller(controller: &Map<String, Value>, path: &str) -> Result<()> {
    // Validation reads controller.limits.min/max without a null guard.
    optional_object(controller.get("limits"), &format!("{path}.limits"))?;
    Ok(())
}

fn require_string(map: &Map<String, Value>, field: &str, path: &str) -> Result<()> {
    match map.get(field) {
        Some(Value::String(_)) => Ok(()),
        other => Err(ConfigDecodeError::invalid(
            format!("{path}.{field}"),
            format!("expected a string, got {}", describe(other)),
        )),
    }
}

fn check_junction(junction: &Map<String, Value>, path: &str) -> Result<()> {
    // Validation string-indexes every reference field unconditionally.
    for field in ["node", "productFluid"] {
        require_string(junction, field, path)?;
    }
    let inlets = match junction.get("inlets") {
        Some(Value::Array(a)) => a,
        other => {
            return Err(ConfigDecodeError::invalid(
                format!("{path}.inlets"),
                format!("expected an array, got {}", describe(other)),
            ));
        }
    };
    for (i, inlet) in inlets.iter().enumerate() {
        let inlet_path = format!("{path}.inlets[{i}]");
        let Value::Object(inlet) = inlet else {
            return Err(ConfigDecodeError::invalid(
                inlet_path,
                format!("expected an object, got {}", describe(Some(inlet))),
            ));
        };
        for field in ["branch", "role"] {
            require_string(inlet, field, &inlet_path)?;
        }
    }
    let model = match junction.get("model") {
        Some(Value::Object(m)) => m,
        other => {
            return Err(ConfigDecodeError::invalid(
                format!("{path}.model"),
                format!("expected an object, got {}", describe(other)),
            ));
        }
    };
    for field in ["type", "propellants"] {
        require_string(model, field, &format!("{path}.model"))?;
    }
    Ok(())
}

fn check_species(species: &Map<String, Value>, path: &str) -> Result<()> {
    for key in [
        "names",
        "molecularWeights",
        "cp",
        "formationEnthalpy",
        "viscosity",
    ] {
        if let Some(v) = species.get(key)
            && !v.is_array()
        {
            return Err(ConfigDecodeError::invalid(
                format!("{path}.{key}"),
                format!("expected an array, got {}", describe(Some(v))),
            ));
        }
    }
    let reactions_path = format!("{path}.reactions");
    if let Some(reactions) = optional_array(species.get("reactions"), &reactions_path)? {
        for (i, reaction) in reactions.iter().enumerate() {
            let r_path = format!("{reactions_path}[{i}]");
            let Value::Object(reaction) = reaction else {
                return Err(ConfigDecodeError::invalid(
                    r_path,
                    format!("expected an object, got {}", describe(Some(reaction))),
                ));
            };
            require_object(reaction.get("reactants"), &format!("{r_path}.reactants"))?;
            require_object(reaction.get("products"), &format!("{r_path}.products"))?;
        }
    }
    Ok(())
}

/* ------------------------------------------------------------------ */
/* Null scan                                                           */
/* ------------------------------------------------------------------ */

/// Variant patch buckets whose `null` values are deletion markers.
const PATCH_MARKER_BUCKETS: [&str; 6] = [
    "settings",
    "fields",
    "nodes",
    "branches",
    "solidNodes",
    "conductors",
];

fn join_key(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

fn reject_nulls(value: &Value, path: &str) -> Result<()> {
    match value {
        Value::Null => Err(ConfigDecodeError::invalid(
            path,
            "null is not a valid value (omit the field instead)",
        )),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                reject_nulls(item, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (key, item) in map {
                let child = join_key(path, key);
                // `variants[i].patch.<bucket>` legitimately holds nulls.
                if is_variant_marker_bucket(path, key) {
                    continue;
                }
                reject_nulls(item, &child)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn is_variant_marker_bucket(parent_path: &str, key: &str) -> bool {
    PATCH_MARKER_BUCKETS.contains(&key)
        && parent_path.starts_with("variants[")
        && parent_path.ends_with(".patch")
}

/* ------------------------------------------------------------------ */
/* Typed stage                                                         */
/* ------------------------------------------------------------------ */

fn typed_decode(value: Value) -> Result<NetworkConfig> {
    match serde_path_to_error::deserialize::<_, NetworkConfig>(value) {
        Ok(config) => Ok(config),
        Err(e) => {
            let path = e.path().to_string();
            let path = if path == "." { String::new() } else { path };
            let detail = e.inner().to_string();
            Err(map_serde_error(path, &detail))
        }
    }
}

/// Backtick-quoted token of a serde message: ``missing field `x` `` → `x`.
fn quoted(detail: &str) -> Option<&str> {
    let start = detail.find('`')? + 1;
    let end = start + detail[start..].find('`')?;
    Some(&detail[start..end])
}

fn map_serde_error(path: String, detail: &str) -> ConfigDecodeError {
    if let Some(rest) = detail.strip_prefix("missing field ")
        && let Some(field) = quoted(rest)
    {
        return ConfigDecodeError::missing(join_key(&path, field), "required field is missing");
    }
    if let Some(rest) = detail.strip_prefix("unknown field ")
        && let Some(field) = quoted(rest)
    {
        // The tracked path already ends at the offending key when serde could
        // attribute it (plain structs); otherwise (buffered tagged enums) the
        // key is appended.
        let located = path.rsplit('.').next() == Some(field);
        return ConfigDecodeError::invalid(
            if located {
                path
            } else {
                join_key(&path, field)
            },
            format!("unknown field \"{field}\""),
        );
    }
    if detail.starts_with("unsupported config version") {
        return ConfigDecodeError::new(ConfigDecodeErrorCode::UnsupportedVersion, path, detail);
    }
    ConfigDecodeError::invalid(path, detail)
}

/* ------------------------------------------------------------------ */
/* Public API                                                          */
/* ------------------------------------------------------------------ */

/// Decode untrusted JSON into a [`NetworkConfig`], returning a
/// [`ConfigDecodeError`] (structured path/code/message) on any structural
/// problem.  On success the result is safe to pass to `validate_network`.
///
/// Schema versioning: any `meta.version` other than
/// [`SUPPORTED_CONFIG_VERSION`] is rejected with an `unsupported-version`
/// error.  This is a structural boundary check only — duplicate ids,
/// parameter ranges and cross-references remain `validate_network`'s job.
///
/// The input is cloned before migrations are applied; use
/// [`decode_network_config_owned`] to avoid the copy.
pub fn decode_network_config(input: &Value) -> Result<NetworkConfig> {
    decode_network_config_owned(input.clone())
}

/// [`decode_network_config`] taking ownership of the JSON value.
pub fn decode_network_config_owned(mut input: Value) -> Result<NetworkConfig> {
    precheck(&input)?;
    migrate(&mut input);
    reject_nulls(&input, "")?;
    typed_decode(input)
}

/// [`decode_network_config`] from JSON text.  Syntax errors are reported as
/// an `invalid-type` error at the top-level path.
pub fn decode_network_config_str(text: &str) -> Result<NetworkConfig> {
    let value: Value = serde_json::from_str(text)
        .map_err(|e| ConfigDecodeError::invalid("", format!("invalid JSON: {e}")))?;
    decode_network_config_owned(value)
}

fn precheck(input: &Value) -> Result<()> {
    let Value::Object(root) = input else {
        return Err(ConfigDecodeError::new(
            ConfigDecodeErrorCode::NotAnObject,
            "",
            format!("expected a config object, got {}", describe(Some(input))),
        ));
    };

    // meta: object, string name, a supported schema version.
    let meta = require_object(root.get("meta"), "meta")?;
    match meta.get("name") {
        None => {
            return Err(ConfigDecodeError::missing(
                "meta.name",
                "required field is missing",
            ));
        }
        Some(Value::String(_)) => {}
        other => {
            return Err(ConfigDecodeError::invalid(
                "meta.name",
                format!("expected a string, got {}", describe(other)),
            ));
        }
    }
    let Some(version) = meta.get("version") else {
        return Err(ConfigDecodeError::missing(
            "meta.version",
            "required field is missing",
        ));
    };
    if version.as_f64() != Some(f64::from(SUPPORTED_CONFIG_VERSION)) {
        return Err(ConfigDecodeError::new(
            ConfigDecodeErrorCode::UnsupportedVersion,
            "meta.version",
            format!(
                "unsupported config version {} — this build supports version {SUPPORTED_CONFIG_VERSION}",
                js_stringify(version)
            ),
        ));
    }

    // Required top-level structure validation walks unconditionally.
    let settings = require_object(root.get("settings"), "settings")?;
    match settings.get("mode") {
        None => {
            return Err(ConfigDecodeError::missing(
                "settings.mode",
                "required field is missing",
            ));
        }
        Some(Value::String(m)) if m == "steady" || m == "transient" => {}
        other => {
            return Err(ConfigDecodeError::invalid(
                "settings.mode",
                format!(
                    "expected \"steady\" or \"transient\", got {}",
                    describe(other)
                ),
            ));
        }
    }
    let fluid = require_object(root.get("fluid"), "fluid")?;
    check_fluid_spec(fluid, "fluid")?;
    if let Some(fluids) = optional_object(root.get("fluids"), "fluids")? {
        for (key, spec) in fluids {
            let path = format!("fluids.{key}");
            check_fluid_spec(require_object(Some(spec), &path)?, &path)?;
        }
    }
    check_elements(
        require_array(root.get("nodes"), "nodes")?,
        "nodes",
        Some(check_node),
    )?;
    // The legacy `orificeCompressible` rename happens before the branch check
    // in the TypeScript decoder; the check below must see the migrated name.
    let branches = require_array(root.get("branches"), "branches")?;
    for (i, branch) in branches.iter().enumerate() {
        if let Value::Object(branch) = branch {
            let mut branch = branch.clone();
            migrate_legacy_orifice_compressible(&mut branch);
            check_branch(&branch, &format!("branches[{i}]"))?;
        } else {
            return Err(ConfigDecodeError::invalid(
                format!("branches[{i}]"),
                format!("expected an object, got {}", describe(Some(branch))),
            ));
        }
    }

    // Optional collections.
    if let Some(a) = optional_array(root.get("solidNodes"), "solidNodes")? {
        check_elements(a, "solidNodes", Some(check_solid_node))?;
    }
    if let Some(a) = optional_array(root.get("conductors"), "conductors")? {
        check_elements(a, "conductors", Some(check_conductor))?;
    }
    if let Some(a) = optional_array(root.get("groups"), "groups")? {
        check_elements(a, "groups", None)?;
    }
    if let Some(a) = optional_array(root.get("notes"), "notes")? {
        check_elements(a, "notes", Some(check_note))?;
    }
    if let Some(a) = optional_array(root.get("variants"), "variants")? {
        check_elements(a, "variants", Some(check_variant))?;
    }
    if let Some(a) = optional_array(root.get("logic"), "logic")? {
        check_elements(a, "logic", None)?;
    }
    if let Some(a) = optional_array(root.get("controllers"), "controllers")? {
        check_elements(a, "controllers", Some(check_controller))?;
    }
    if let Some(a) = optional_array(root.get("junctions"), "junctions")? {
        check_elements(a, "junctions", Some(check_junction))?;
    }
    if let Some(species) = optional_object(root.get("species"), "species")? {
        check_species(species, "species")?;
    }
    optional_object(root.get("registers"), "registers")?;
    optional_object(root.get("closureParams"), "closureParams")?;
    if let Some(library) = optional_object(root.get("componentLibrary"), "componentLibrary")? {
        for (key, entry) in library {
            require_object(Some(entry), &format!("componentLibrary.{key}"))?;
        }
    }
    Ok(())
}

/// Apply the legacy migrations to a prechecked document.
fn migrate(input: &mut Value) {
    let Value::Object(root) = input else { return };
    if let Some(Value::Array(branches)) = root.get_mut("branches") {
        for branch in branches {
            if let Value::Object(branch) = branch {
                migrate_legacy_orifice_compressible(branch);
            }
        }
    }
    // Structural safety is established.  Fold the Stage-1 `nodes[].z` alias
    // into `position.z` so the rest of the pipeline sees one field.
    for key in ["nodes", "solidNodes"] {
        if let Some(Value::Array(nodes)) = root.get_mut(key) {
            for node in nodes {
                if let Value::Object(node) = node {
                    migrate_legacy_elevation(node);
                }
            }
        }
    }
}

/// Result of [`decode_and_validate_network`].
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedNetwork {
    pub config: NetworkConfig,
    /// Semantic validation errors from `validate_network` (empty = runnable).
    pub errors: Vec<String>,
}

/// Boundary decode + full semantic validation in one call.  Returns a
/// [`ConfigDecodeError`] for malformed input; otherwise the decoded config
/// together with `validate_network`'s error strings.
pub fn decode_and_validate_network(input: &Value) -> Result<DecodedNetwork> {
    decode_and_validate_network_with(input, &crate::validate::validate_network)
}

/// [`decode_and_validate_network`] with an explicit semantic validator.
pub fn decode_and_validate_network_with(
    input: &Value,
    validator: &dyn Fn(&NetworkConfig) -> Vec<String>,
) -> Result<DecodedNetwork> {
    let config = decode_network_config(input)?;
    let errors = validator(&config);
    Ok(DecodedNetwork { config, errors })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ParamSlot;
    use serde_json::json;

    /// Minimal valid component JSON per type with every bindable field set to
    /// a formula and the non-bindable required fields filled.
    fn component_with_all_bindable_as_formulas(ty: &str) -> Value {
        let mut m = Map::new();
        m.insert("type".into(), json!(ty));
        for f in lookup(BINDABLE_COMPONENT_FIELDS, ty).unwrap() {
            m.insert((*f).into(), json!({ "expr": "1" }));
        }
        match ty {
            "bend" => {
                m.insert("angle".into(), json!(90));
            }
            "pump" => {
                m.insert("curve".into(), json!([[0, 1]]));
            }
            "dpTable" => {
                m.insert("points".into(), json!([[0, 1]]));
            }
            "customResistance" => {
                m.insert("k".into(), json!(1));
            }
            "userComponent" => {
                m.insert("component".into(), json!("c"));
            }
            _ => {}
        }
        Value::Object(m)
    }

    fn doc_with_component(component: Value) -> Value {
        json!({
            "meta": {"name": "t", "version": 2},
            "settings": {"mode": "steady", "tolerance": 1e-6, "maxIterations": 10},
            "fluid": {"model": "incompressible"},
            "nodes": [],
            "branches": [{"id": "b", "from": "a", "to": "c", "component": component}],
        })
    }

    #[test]
    fn bindable_tables_match_typed_schema() {
        // Every field the TypeScript allowlist makes bindable accepts a
        // formula in the typed schema, and the visitor reaches exactly those.
        for (ty, fields) in BINDABLE_COMPONENT_FIELDS {
            let doc = doc_with_component(component_with_all_bindable_as_formulas(ty));
            let mut config = decode_network_config(&doc).unwrap_or_else(|e| panic!("{ty}: {e}"));
            let mut visited: Vec<String> = Vec::new();
            config.visit_params_mut(&mut |path, slot| {
                assert!(matches!(slot, ParamSlot::Param(_)));
                visited.push(path.rsplit('.').next().unwrap().to_string());
            });
            let mut want: Vec<String> = fields.iter().map(|s| s.to_string()).collect();
            want.sort();
            visited.sort();
            assert_eq!(visited, want, "bindable fields of {ty}");
        }
    }

    #[test]
    fn bindable_conductor_fields_match_typed_schema() {
        for (kind, fields) in BINDABLE_CONDUCTOR_FIELDS {
            let mut ty = Map::new();
            ty.insert("kind".into(), json!(kind));
            for f in *fields {
                ty.insert((*f).into(), json!({ "expr": "1" }));
            }
            if *kind == "conduction" {
                ty.insert("k".into(), json!({ "expr": "1" }));
            }
            let mut doc = doc_with_component(json!({"type": "pump", "curve": []}));
            doc["solidNodes"] = json!([]);
            doc["conductors"] = json!([{"id": "c", "from": "a", "to": "b", "type": ty}]);
            let mut config = decode_network_config(&doc).unwrap_or_else(|e| panic!("{kind}: {e}"));
            let mut visited = Vec::new();
            config.visit_params_mut(&mut |path, _| {
                visited.push(path.rsplit('.').next().unwrap().to_string())
            });
            let mut want: Vec<String> = fields.iter().map(|s| s.to_string()).collect();
            if *kind == "conduction" {
                want.push("k".into());
            }
            want.sort();
            visited.sort();
            assert_eq!(visited, want, "bindable fields of {kind}");
        }
    }

    #[test]
    fn correlation_fields_match_typed_schema() {
        let mut corr = Map::new();
        corr.insert("model".into(), json!("darrHartwig"));
        for f in BINDABLE_CORRELATION_FIELDS {
            corr.insert(f.into(), json!({ "expr": "1" }));
        }
        let mut doc = doc_with_component(json!({"type": "pump", "curve": []}));
        doc["conductors"] = json!([{
            "id": "c", "from": "a", "to": "b",
            "type": {"kind": "convection", "area": 1, "correlation": corr},
        }]);
        let mut config = decode_network_config(&doc).unwrap();
        let mut visited = Vec::new();
        config.visit_params_mut(&mut |path, _| {
            visited.push(path.rsplit('.').next().unwrap().to_string())
        });
        visited.retain(|f| *f != "area");
        let mut want: Vec<String> = BINDABLE_CORRELATION_FIELDS
            .iter()
            .map(|s| s.to_string())
            .collect();
        want.sort();
        visited.sort();
        assert_eq!(visited, want);
    }

    #[test]
    fn node_and_solid_bindable_fields_match_typed_schema() {
        let mut node = json!({"id": "n", "type": "internal", "x": 0, "y": 0,
            "position": {}, "gasCushion": {"initialGasVolume": {"expr": "1"}, "polytropicIndex": {"expr": "1"}}});
        for f in BINDABLE_NODE_FIELDS {
            node[f] = json!({ "expr": "1" });
        }
        for a in BINDABLE_POSITION_AXES {
            node["position"][a] = json!({ "expr": "1" });
        }
        let mut solid = json!({"id": "s", "type": "solid", "x": 0, "y": 0, "position": {}});
        for f in BINDABLE_SOLID_FIELDS {
            solid[f] = json!({ "expr": "1" });
        }
        for a in BINDABLE_POSITION_AXES {
            solid["position"][a] = json!({ "expr": "1" });
        }
        let mut doc = doc_with_component(json!({"type": "pump", "curve": []}));
        doc["nodes"] = json!([node]);
        doc["solidNodes"] = json!([solid]);
        let mut config = decode_network_config(&doc).unwrap();
        let mut count = 0;
        config.visit_params_mut(&mut |_, slot| {
            assert!(slot.formula().is_some());
            count += 1;
        });
        // 4 node fields + 3 axes + 2 cushion fields; 3 solid fields + 3 axes.
        assert_eq!(count, 4 + 3 + 2 + 3 + 3);
    }
}
