//! Pure, config-aware autocomplete for the formula editor's static model
//! bindings (`param_bindings` in core is the resolution authority, `Param` the
//! storage form).
//!
//! Built on the tolerant lexer of `usercode::formula_tokens` (tokens only: no
//! chips, no parsing, no evaluation) plus the PUBLIC core surface.  Nothing
//! here panics: malformed sources, out-of-range carets and partial configs
//! degrade to a plain toplevel completion (possibly with zero suggestions).
//!
//! The suggested reference properties mirror the STATIC SCOPE of
//! `param_bindings`:
//!
//! ```text
//! pipe('id')       length, diameter, roughness, elevationChange?, area, volume, surfaceArea
//! heatedPipe('id') pipe's set plus ua, wallTemperature
//! bend('id')       diameter, angle, rOverD, roughness?, area (derived)
//! branch('id')     the component's statically stored numeric properties
//! node('id')       configured pressure, temperature, volume, heatInput, position.{x,y,z}
//! conductor('id')  kind-specific numeric properties; convection correlation.* leaves
//! solid('id')      temperature, mass?, heatInput?, position.{x,y,z}?
//! reg('name')      initial registers only (no property chain)
//! ```
//!
//! plus the helpers circleArea / circleDiameter / cylinderVolume / cylinderArea
//! and the expression builtins.  Offsets are BYTE offsets.

use openflume_core::formula_fields::{
    BINDABLE_CORRELATION_FIELDS, BINDABLE_NODE_FIELDS, BINDABLE_POSITION_AXES,
    BINDABLE_SOLID_FIELDS, bindable_component_fields,
};
use openflume_core::schema::{
    BranchComponent, ConductionK, ConductorType, NetworkConfig, Param, SolidPropertySpec,
};
use openflume_core::usercode::expression::expression_builtin_names;
pub use openflume_core::usercode::formula_tokens::FormulaAccessor;
use openflume_core::usercode::formula_tokens::{
    FormulaToken, FormulaTokenKind, escape_formula_id, quote_formula_id, tokenize_formula,
};
use serde_json::Value;

/// Every accessor, in catalog order.
pub const ACCESSOR_ORDER: [FormulaAccessor; 8] = [
    FormulaAccessor::Pipe,
    FormulaAccessor::HeatedPipe,
    FormulaAccessor::Bend,
    FormulaAccessor::Branch,
    FormulaAccessor::Node,
    FormulaAccessor::Conductor,
    FormulaAccessor::Solid,
    FormulaAccessor::Reg,
];

fn accessor_index(a: FormulaAccessor) -> usize {
    ACCESSOR_ORDER
        .iter()
        .position(|x| *x == a)
        .expect("every accessor is listed")
}

fn accessor_meta(a: FormulaAccessor) -> (&'static str, &'static str) {
    match a {
        FormulaAccessor::Pipe => (
            "pipe('id')",
            "pipe branch geometry + derived area/volume/surfaceArea",
        ),
        FormulaAccessor::HeatedPipe => ("heatedPipe('id')", "pipe's set plus ua/wallTemperature"),
        FormulaAccessor::Bend => ("bend('id')", "bend diameter/angle/rOverD + derived area"),
        FormulaAccessor::Branch => (
            "branch('id')",
            "any branch's stored numeric component properties",
        ),
        FormulaAccessor::Node => ("node('id')", "fluid node volume/z (never solver state)"),
        FormulaAccessor::Conductor => (
            "conductor('id')",
            "conductor numeric properties (kind-specific)",
        ),
        FormulaAccessor::Solid => ("solid('id')", "solid node temperature/mass"),
        FormulaAccessor::Reg => (
            "reg('name')",
            "initial register value (logic writes not visible)",
        ),
    }
}

const HELPERS: [(&str, &str, &str); 4] = [
    ("circleArea", "circleArea(d)", "circle area π·d²/4"),
    (
        "circleDiameter",
        "circleDiameter(a)",
        "diameter from area √(4·a/π)",
    ),
    (
        "cylinderVolume",
        "cylinderVolume(L, d)",
        "cylinder volume L·π·d²/4",
    ),
    ("cylinderArea", "cylinderArea(L, d)", "lateral area π·d·L"),
];

fn builtin_meta(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "min" => ("min(a, b, …)", "smallest argument"),
        "max" => ("max(a, b, …)", "largest argument"),
        "abs" => ("abs(x)", "absolute value"),
        "sqrt" => ("sqrt(x)", "square root"),
        "exp" => ("exp(x)", "eˣ"),
        "log" => ("log(x)", "natural logarithm"),
        "sin" => ("sin(x)", "sine (radians)"),
        "cos" => ("cos(x)", "cosine (radians)"),
        "tanh" => ("tanh(x)", "hyperbolic tangent"),
        "clamp" => ("clamp(x, lo, hi)", "x clamped to [lo, hi]"),
        "smoothstep" => ("smoothstep(e0, e1, x)", "smooth 0→1 step between edges"),
        "pi" => ("pi", "π ≈ 3.141592653589793"),
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormulaNameInfo {
    pub name: String,
    pub signature: String,
    pub detail: String,
}

/// A LEAF reference property of one entity.  `path` is the full property chain
/// after the accessor call (nested correlation fields: `["correlation",
/// "diameter"]`).
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaPropertyInfo {
    pub name: String,
    pub path: Vec<String>,
    /// Static numeric value, when known as a plain literal (or derived from
    /// plain literals).  Absent for formula-bound fields.
    pub value: Option<f64>,
    /// Geometry derived from other fields (area / volume / surfaceArea).
    pub derived: bool,
    pub detail: String,
}

/// One addressable model entity.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaEntityInfo {
    pub id: String,
    pub accessor: FormulaAccessor,
    pub detail: String,
    pub properties: Vec<FormulaPropertyInfo>,
}

/// The full completion catalog for one config.  Entities are sorted by id.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaCatalog {
    pub accessors: Vec<FormulaNameInfo>,
    pub helpers: Vec<FormulaNameInfo>,
    pub builtins: Vec<FormulaNameInfo>,
    /// Indexed by [`ACCESSOR_ORDER`].
    pub entities: [Vec<FormulaEntityInfo>; 8],
}

impl FormulaCatalog {
    pub fn entities_of(&self, a: FormulaAccessor) -> &[FormulaEntityInfo] {
        &self.entities[accessor_index(a)]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestionKind {
    Accessor,
    Helper,
    Builtin,
    Id,
    Property,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormulaSuggestion {
    pub kind: SuggestionKind,
    /// Matched against the typed prefix (also the display label).
    pub label: String,
    /// Source text inserted when accepted.  Ids are quote-escaped (and fully
    /// quoted when the caret is not already inside a string literal);
    /// properties gain a leading `.` when no dot has been typed yet.
    pub insert_text: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Toplevel,
    Id,
    Property,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormulaCompletion {
    pub kind: CompletionKind,
    /// Replace range (byte offsets) an accepted suggestion overwrites.
    pub replace_start: usize,
    pub replace_end: usize,
    /// Typed text between `replace_start` and the caret (already filtered on).
    pub prefix: String,
    pub accessor: Option<FormulaAccessor>,
    /// Decoded id argument ('property' context only).
    pub id: Option<String>,
    /// Property chain completed before the caret, e.g. `["correlation"]`.
    pub property_chain: Vec<String>,
    pub suggestions: Vec<FormulaSuggestion>,
}

// ── catalog construction ───────────────────────────────────────────────

const PI: f64 = std::f64::consts::PI;

fn circle_area(d: f64) -> f64 {
    PI * d * d / 4.0
}

fn stored_prop(name: &str, path: &[&str], value: Option<&Param>) -> Option<FormulaPropertyInfo> {
    let path: Vec<String> = path.iter().map(|s| s.to_string()).collect();
    match value? {
        Param::Value(v) if v.is_finite() => Some(FormulaPropertyInfo {
            name: name.into(),
            path,
            derived: false,
            value: Some(*v),
            detail: format!("= {}", openflume_core::js_compat::js_number_to_string(*v)),
        }),
        Param::Value(_) => None,
        Param::Expr { .. } => Some(FormulaPropertyInfo {
            name: name.into(),
            path,
            derived: false,
            value: None,
            detail: "formula-bound (resolved before solve)".into(),
        }),
    }
}

fn literal_prop(name: &str, v: f64) -> FormulaPropertyInfo {
    stored_prop(name, &[name], Some(&Param::Value(v))).expect("finite literal")
}

fn derived_prop(name: &str, formula: &str, value: Option<f64>) -> FormulaPropertyInfo {
    FormulaPropertyInfo {
        name: name.into(),
        path: vec![name.into()],
        derived: true,
        value,
        detail: match value {
            Some(v) => format!(
                "derived {formula} = {}",
                openflume_core::js_compat::js_number_to_string(v)
            ),
            None => format!("derived {formula}"),
        },
    }
}

fn pipe_like_properties(
    length: &Param,
    diameter: &Param,
    roughness: &Param,
    elevation: Option<&Param>,
) -> Vec<FormulaPropertyInfo> {
    let mut props = Vec::new();
    props.extend(stored_prop("length", &["length"], Some(length)));
    props.extend(stored_prop("diameter", &["diameter"], Some(diameter)));
    props.extend(stored_prop("roughness", &["roughness"], Some(roughness)));
    if let Some(e) = elevation {
        props.extend(stored_prop(
            "elevationChange",
            &["elevationChange"],
            Some(e),
        ));
    }
    let l = length.value().filter(|v| v.is_finite());
    let d = diameter.value().filter(|v| v.is_finite());
    props.push(derived_prop("area", "π·d²/4", d.map(circle_area)));
    props.push(derived_prop(
        "volume",
        "L·π·d²/4",
        l.zip(d).map(|(l, d)| l * circle_area(d)),
    ));
    props.push(derived_prop(
        "surfaceArea",
        "π·d·L",
        l.zip(d).map(|(l, d)| PI * d * l),
    ));
    props
}

/// `branch('id')`: statically STORED numeric component properties (no derived
/// values).  Tables, schedules, strings, booleans and params are not static
/// numeric properties and are not exposed, mirroring the core scope.
fn generic_branch_properties(component: &BranchComponent) -> Vec<FormulaPropertyInfo> {
    let bindable = bindable_component_fields(component.type_name()).unwrap_or(&[]);
    let Value::Object(map) = serde_json::to_value(component).unwrap_or(Value::Null) else {
        return Vec::new();
    };
    let mut props = Vec::new();
    for (key, v) in &map {
        if key == "type" {
            continue;
        }
        match v {
            Value::Number(n) => {
                if let Some(x) = n.as_f64().filter(|x| x.is_finite()) {
                    props.push(literal_prop(key, x));
                }
            }
            Value::Object(o)
                if bindable.contains(&key.as_str()) && o.len() == 1 && o.contains_key("expr") =>
            {
                props.push(FormulaPropertyInfo {
                    name: key.clone(),
                    path: vec![key.clone()],
                    derived: false,
                    value: None,
                    detail: "formula-bound (resolved before solve)".into(),
                });
            }
            _ => {}
        }
    }
    props
}

fn node_properties(node: &openflume_core::schema::FluidNode) -> Vec<FormulaPropertyInfo> {
    let mut props = Vec::new();
    let fields: [(&str, Option<&Param>); 4] = [
        ("pressure", node.pressure.as_ref()),
        ("temperature", node.temperature.as_ref()),
        ("volume", node.volume.as_ref()),
        ("heatInput", node.heat_input.as_ref()),
    ];
    debug_assert_eq!(BINDABLE_NODE_FIELDS.len(), fields.len());
    for (name, v) in fields {
        props.extend(stored_prop(name, &[name], v));
    }
    position_properties(node.position.as_ref(), true, &mut props);
    props
}

fn position_properties(
    pos: Option<&openflume_core::schema::PhysicalPosition>,
    z_alias: bool,
    props: &mut Vec<FormulaPropertyInfo>,
) {
    let Some(pos) = pos else { return };
    for axis in BINDABLE_POSITION_AXES {
        let value = match axis {
            "x" => pos.x.as_ref(),
            "y" => pos.y.as_ref(),
            _ => pos.z.as_ref(),
        };
        let Some(value) = value else { continue };
        props.extend(stored_prop(axis, &["position", axis], Some(value)));
        if axis == "z" && z_alias {
            props.extend(stored_prop("z", &["z"], Some(value)));
        }
    }
}

fn conductor_properties(conductor: &openflume_core::schema::Conductor) -> Vec<FormulaPropertyInfo> {
    let mut props = Vec::new();
    match &conductor.spec {
        ConductorType::Conduction { k, area, length } => {
            // k only when a plain number (table / material / expression forms
            // are not statically readable: mirrors core).
            if let ConductionK::Property(SolidPropertySpec::Constant(v)) = k
                && v.is_finite()
            {
                props.push(literal_prop("k", *v));
            }
            props.extend(stored_prop("area", &["area"], Some(area)));
            props.extend(stored_prop("length", &["length"], Some(length)));
        }
        ConductorType::Convection {
            h,
            area,
            correlation,
        } => {
            props.extend(stored_prop("area", &["area"], Some(area)));
            if let Some(h) = h {
                props.extend(stored_prop("h", &["h"], Some(h)));
            }
            if let Some(corr) = correlation {
                let fields: [(&str, Option<&Param>); 7] = [
                    ("diameter", corr.diameter.as_ref()),
                    ("flowArea", corr.flow_area.as_ref()),
                    ("axialPosition", corr.axial_position.as_ref()),
                    ("inletLiquidReynolds", corr.inlet_liquid_reynolds.as_ref()),
                    ("segmentLength", corr.segment_length.as_ref()),
                    ("frontEnergyFactor", corr.front_energy_factor.as_ref()),
                    (
                        "rewetHysteresisOffsetK",
                        corr.rewet_hysteresis_offset_k.as_ref(),
                    ),
                ];
                debug_assert_eq!(BINDABLE_CORRELATION_FIELDS.len(), fields.len());
                for (name, v) in fields {
                    props.extend(stored_prop(name, &["correlation", name], v));
                }
            }
        }
        ConductorType::Radiation {
            emissivity,
            area,
            view_factor,
        } => {
            props.extend(stored_prop("emissivity", &["emissivity"], Some(emissivity)));
            props.extend(stored_prop("area", &["area"], Some(area)));
            props.extend(stored_prop(
                "viewFactor",
                &["viewFactor"],
                Some(view_factor),
            ));
        }
        ConductorType::HeatPipe(hp) => {
            for (name, v) in hp.params() {
                props.extend(stored_prop(name, &[name], v));
            }
        }
        ConductorType::Thermoelectric(te) => {
            for (name, v) in te.params() {
                props.extend(stored_prop(name, &[name], v));
            }
        }
    }
    props
}

fn solid_properties(solid: &openflume_core::schema::SolidNode) -> Vec<FormulaPropertyInfo> {
    let mut props = Vec::new();
    let fields: [(&str, Option<&Param>); 3] = [
        ("temperature", Some(&solid.temperature)),
        ("mass", solid.mass.as_ref()),
        ("heatInput", solid.heat_input.as_ref()),
    ];
    debug_assert_eq!(BINDABLE_SOLID_FIELDS.len(), fields.len());
    for (name, v) in fields {
        props.extend(stored_prop(name, &[name], v));
    }
    position_properties(solid.position.as_ref(), false, &mut props);
    props
}

/// Build the completion catalog for `config`.  Pure and tolerant: partial
/// configs simply yield fewer entries.  Entity lists are sorted by id so
/// ranking is fully deterministic for a given config.
pub fn build_formula_catalog(config: &NetworkConfig) -> FormulaCatalog {
    let mut entities: [Vec<FormulaEntityInfo>; 8] = Default::default();
    let push =
        |entities: &mut [Vec<FormulaEntityInfo>; 8], a: FormulaAccessor, e: FormulaEntityInfo| {
            entities[accessor_index(a)].push(e);
        };

    for branch in &config.branches {
        let type_name = branch.component.type_name();
        push(
            &mut entities,
            FormulaAccessor::Branch,
            FormulaEntityInfo {
                id: branch.id.to_string(),
                accessor: FormulaAccessor::Branch,
                detail: format!("{type_name} branch"),
                properties: generic_branch_properties(&branch.component),
            },
        );
        let special = match &branch.component {
            BranchComponent::Pipe {
                length,
                diameter,
                roughness,
                elevation_change,
                ..
            } => Some((
                FormulaAccessor::Pipe,
                pipe_like_properties(length, diameter, roughness, elevation_change.as_ref()),
            )),
            BranchComponent::HeatedPipe {
                length,
                diameter,
                roughness,
                elevation_change,
                ua,
                wall_temperature,
                ..
            } => {
                let mut props =
                    pipe_like_properties(length, diameter, roughness, elevation_change.as_ref());
                props.extend(stored_prop("ua", &["ua"], Some(ua)));
                props.extend(stored_prop(
                    "wallTemperature",
                    &["wallTemperature"],
                    Some(wall_temperature),
                ));
                Some((FormulaAccessor::HeatedPipe, props))
            }
            BranchComponent::Bend {
                diameter,
                angle,
                r_over_d,
                roughness,
            } => {
                let mut props = Vec::new();
                props.extend(stored_prop("diameter", &["diameter"], Some(diameter)));
                props.extend(stored_prop(
                    "angle",
                    &["angle"],
                    Some(&Param::Value(*angle)),
                ));
                props.extend(stored_prop("rOverD", &["rOverD"], Some(r_over_d)));
                if let Some(r) = roughness {
                    props.extend(stored_prop("roughness", &["roughness"], Some(r)));
                }
                let d = diameter.value().filter(|v| v.is_finite());
                props.push(derived_prop("area", "π·d²/4", d.map(circle_area)));
                Some((FormulaAccessor::Bend, props))
            }
            _ => None,
        };
        if let Some((accessor, properties)) = special {
            push(
                &mut entities,
                accessor,
                FormulaEntityInfo {
                    id: branch.id.to_string(),
                    accessor,
                    detail: format!("{type_name} branch"),
                    properties,
                },
            );
        }
    }
    for node in &config.nodes {
        let kind = match node.node_type {
            openflume_core::schema::NodeKind::Internal => "internal",
            openflume_core::schema::NodeKind::Boundary => "boundary",
        };
        push(
            &mut entities,
            FormulaAccessor::Node,
            FormulaEntityInfo {
                id: node.id.to_string(),
                accessor: FormulaAccessor::Node,
                detail: format!("{kind} node"),
                properties: node_properties(node),
            },
        );
    }
    for conductor in config.conductors.iter().flatten() {
        push(
            &mut entities,
            FormulaAccessor::Conductor,
            FormulaEntityInfo {
                id: conductor.id.to_string(),
                accessor: FormulaAccessor::Conductor,
                detail: format!("{} conductor", conductor.spec.kind()),
                properties: conductor_properties(conductor),
            },
        );
    }
    for solid in config.solid_nodes.iter().flatten() {
        let kind = match solid.solid_type {
            openflume_core::schema::SolidKind::Solid => "solid",
            openflume_core::schema::SolidKind::Ambient => "ambient",
        };
        push(
            &mut entities,
            FormulaAccessor::Solid,
            FormulaEntityInfo {
                id: solid.id.to_string(),
                accessor: FormulaAccessor::Solid,
                detail: format!("{kind} solid node"),
                properties: solid_properties(solid),
            },
        );
    }
    for (name, v) in config.registers.iter().flatten() {
        if !v.is_finite() {
            continue; // mirrors the core scope check
        }
        push(
            &mut entities,
            FormulaAccessor::Reg,
            FormulaEntityInfo {
                id: name.clone(),
                accessor: FormulaAccessor::Reg,
                detail: format!(
                    "register = {}",
                    openflume_core::js_compat::js_number_to_string(*v)
                ),
                properties: Vec::new(),
            },
        );
    }
    for list in &mut entities {
        list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    FormulaCatalog {
        accessors: ACCESSOR_ORDER
            .iter()
            .map(|a| {
                let (signature, detail) = accessor_meta(*a);
                FormulaNameInfo {
                    name: a.as_str().into(),
                    signature: signature.into(),
                    detail: detail.into(),
                }
            })
            .collect(),
        helpers: HELPERS
            .iter()
            .map(|(n, s, d)| FormulaNameInfo {
                name: (*n).into(),
                signature: (*s).into(),
                detail: (*d).into(),
            })
            .collect(),
        builtins: expression_builtin_names()
            .into_iter()
            .map(|name| {
                let (signature, detail) =
                    builtin_meta(name).unwrap_or((name, "expression builtin"));
                FormulaNameInfo {
                    name: name.into(),
                    signature: signature.into(),
                    detail: detail.into(),
                }
            })
            .collect(),
        entities,
    }
}

// ── insertion text ─────────────────────────────────────────────────────

/// Complete reference source, e.g. `pipe('seg1').volume` or `reg('gain')`.
pub fn reference_source(
    accessor: FormulaAccessor,
    id: &str,
    property_path: &[&str],
    quote: char,
) -> String {
    let mut out = format!("{}({})", accessor.as_str(), quote_formula_id(id, quote));
    for p in property_path {
        out.push('.');
        out.push_str(p);
    }
    out
}

/// Apply a suggestion to `source`, replacing the completion's range with its
/// insert text.  Returns the new source and the caret at the end of the
/// inserted text.  Never panics: ranges are clamped to char boundaries.
pub fn apply_formula_completion(
    source: &str,
    completion: &FormulaCompletion,
    suggestion: &FormulaSuggestion,
) -> (String, usize) {
    let clamp = |n: usize| {
        let mut n = n.min(source.len());
        while !source.is_char_boundary(n) {
            n -= 1;
        }
        n
    };
    let start = clamp(completion.replace_start);
    let end = clamp(completion.replace_end).max(start);
    let mut out = String::with_capacity(source.len() + suggestion.insert_text.len());
    out.push_str(&source[..start]);
    out.push_str(&suggestion.insert_text);
    out.push_str(&source[end..]);
    (out, start + suggestion.insert_text.len())
}

// ── context detection + ranking ────────────────────────────────────────

/// Decode a string literal's raw inner text (`\n` and `\t` special, any other
/// escaped char stands for itself).
fn decode_literal_inner(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(esc) = chars.next()
        {
            out.push(match esc {
                'n' => '\n',
                't' => '\t',
                other => other,
            });
        } else {
            out.push(c);
        }
    }
    out
}

fn accessor_from(value: &str) -> Option<FormulaAccessor> {
    ACCESSOR_ORDER.iter().copied().find(|a| a.as_str() == value)
}

/// True when the string token has a closing quote (≥ 2 chars, ends on it).
fn is_terminated_string(source: &str, token: &FormulaToken) -> bool {
    token.end - token.start >= 2
        && source.as_bytes()[token.end - 1] == source.as_bytes()[token.start]
}

/// Prefix-filter + deterministic rank: an exact match floats to the top and the
/// remaining order is the (fixed) catalog order — stable, locale independent.
fn rank_suggestions(prefix: &str, items: Vec<FormulaSuggestion>) -> Vec<FormulaSuggestion> {
    let mut filtered: Vec<FormulaSuggestion> = if prefix.is_empty() {
        items
    } else {
        items
            .into_iter()
            .filter(|s| s.label.starts_with(prefix))
            .collect()
    };
    filtered.sort_by_key(|s| u8::from(!(s.label == prefix && !prefix.is_empty())));
    filtered
}

fn id_suggestion(entity: &FormulaEntityInfo, quoted: bool) -> FormulaSuggestion {
    FormulaSuggestion {
        kind: SuggestionKind::Id,
        label: entity.id.clone(),
        insert_text: if quoted {
            quote_formula_id(&entity.id, '\'')
        } else {
            escape_formula_id(&entity.id, '\'')
        },
        detail: entity.detail.clone(),
    }
}

fn property_suggestion(
    prop: &FormulaPropertyInfo,
    chain_depth: usize,
    needs_dot: bool,
) -> FormulaSuggestion {
    // At the accessor root suggest the whole (possibly nested) path so every
    // suggestion is a COMPLETE valid reference; inside a typed chain suggest
    // just the next segment.
    let text = if chain_depth == 0 {
        prop.path.join(".")
    } else {
        prop.name.clone()
    };
    FormulaSuggestion {
        kind: SuggestionKind::Property,
        insert_text: format!("{}{text}", if needs_dot { "." } else { "" }),
        label: text,
        detail: prop.detail.clone(),
    }
}

fn toplevel_items(catalog: &FormulaCatalog) -> Vec<FormulaSuggestion> {
    let mut items = Vec::new();
    for a in &catalog.accessors {
        items.push(FormulaSuggestion {
            kind: SuggestionKind::Accessor,
            label: a.name.clone(),
            insert_text: a.name.clone(),
            detail: format!("{} — {}", a.signature, a.detail),
        });
    }
    for h in &catalog.helpers {
        items.push(FormulaSuggestion {
            kind: SuggestionKind::Helper,
            label: h.name.clone(),
            insert_text: h.name.clone(),
            detail: format!("{} — {}", h.signature, h.detail),
        });
    }
    for b in &catalog.builtins {
        items.push(FormulaSuggestion {
            kind: SuggestionKind::Builtin,
            label: b.name.clone(),
            insert_text: b.name.clone(),
            detail: if b.signature == b.name {
                b.detail.clone()
            } else {
                format!("{} — {}", b.signature, b.detail)
            },
        });
    }
    items
}

fn empty_completion(kind: CompletionKind, pos: usize) -> FormulaCompletion {
    FormulaCompletion {
        kind,
        replace_start: pos,
        replace_end: pos,
        prefix: String::new(),
        accessor: None,
        id: None,
        property_chain: Vec::new(),
        suggestions: Vec::new(),
    }
}

fn is_punct(t: &FormulaToken, value: &str) -> bool {
    t.kind == FormulaTokenKind::Punct && t.value == value
}

fn compute_completion(source: &str, pos: usize, catalog: &FormulaCatalog) -> FormulaCompletion {
    let tokens = tokenize_formula(source);
    let before: Vec<&FormulaToken> = tokens.iter().filter(|t| t.start < pos).collect();
    let last = before.last().copied();

    // ── id-string context: accessor ( '…|
    if let Some(last) = last
        && last.kind == FormulaTokenKind::String
        && pos > last.start
    {
        if before.len() >= 3 {
            let open = before[before.len() - 2];
            let head = before[before.len() - 3];
            if is_punct(open, "(")
                && head.kind == FormulaTokenKind::Ident
                && let Some(accessor) = accessor_from(&head.value)
            {
                let inner_start = last.start + 1;
                let inner_end = if is_terminated_string(source, last) {
                    last.end - 1
                } else {
                    last.end
                };
                let prefix = source[inner_start..pos.min(inner_end).max(inner_start)].to_string();
                // Already inside a string literal: insert the escaped id, no quotes.
                let items = catalog
                    .entities_of(accessor)
                    .iter()
                    .map(|e| id_suggestion(e, false))
                    .collect();
                return FormulaCompletion {
                    kind: CompletionKind::Id,
                    replace_start: inner_start,
                    replace_end: inner_end,
                    suggestions: rank_suggestions(&prefix, items),
                    prefix,
                    accessor: Some(accessor),
                    id: None,
                    property_chain: Vec::new(),
                };
            }
        }
        // Inside a string that is not an accessor argument: nothing meaningful.
        return empty_completion(CompletionKind::Toplevel, pos);
    }

    // ── id context right after the opening paren: accessor( |
    if let Some(last) = last
        && is_punct(last, "(")
        && before.len() >= 2
    {
        let head = before[before.len() - 2];
        if head.kind == FormulaTokenKind::Ident
            && let Some(accessor) = accessor_from(&head.value)
        {
            // Swallow an existing complete string starting at the caret so the
            // replacement does not duplicate it.
            let replace_end = tokens
                .iter()
                .find(|t| t.start == pos)
                .filter(|t| t.kind == FormulaTokenKind::String)
                .map_or(pos, |t| t.end);
            // No quote typed yet: insert a fully quoted, escaped id literal.
            let items = catalog
                .entities_of(accessor)
                .iter()
                .map(|e| id_suggestion(e, true))
                .collect();
            return FormulaCompletion {
                kind: CompletionKind::Id,
                replace_start: pos,
                replace_end,
                prefix: String::new(),
                accessor: Some(accessor),
                id: None,
                property_chain: Vec::new(),
                suggestions: rank_suggestions("", items),
            };
        }
    }

    // ── property-chain context: accessor('id')(.prop)*
    // Find the rightmost accessor( <string> ) head whose following tokens form a
    // property-chain suffix: ('.' ident)* then optionally '.' or a partial ident.
    for i in (0..before.len().saturating_sub(3)).rev() {
        let head = before[i];
        if head.kind != FormulaTokenKind::Ident {
            continue;
        }
        let Some(accessor) = accessor_from(&head.value) else {
            continue;
        };
        let (open, arg, close) = (before[i + 1], before[i + 2], before[i + 3]);
        if !is_punct(open, "(")
            || arg.kind != FormulaTokenKind::String
            || !is_terminated_string(source, arg)
        {
            continue;
        }
        if !is_punct(close, ")") {
            continue;
        }
        let rest = &before[i + 4..];
        let mut chain: Vec<String> = Vec::new();
        let mut partial: Option<&FormulaToken> = None;
        let mut valid = true;
        let mut j = 0;
        while j < rest.len() {
            let dot = rest[j];
            if !is_punct(dot, ".") {
                valid = false;
                break;
            }
            let Some(name) = rest.get(j + 1) else { break }; // dangling trailing dot
            if name.kind != FormulaTokenKind::Ident {
                valid = false;
                break;
            }
            if j + 2 == rest.len() {
                partial = Some(name);
            } else {
                chain.push(name.value.clone());
            }
            j += 2;
        }
        if !valid {
            continue;
        }

        let id = decode_literal_inner(&source[arg.start + 1..arg.end - 1]);
        let replace_start = partial.map_or(pos, |p| p.start);
        let mut replace_end = partial.map_or(pos, |p| p.end);
        // Extend over an ident starting exactly at the caret (mid-token edits).
        if partial.is_none()
            && let Some(next) = tokens.iter().find(|t| t.start == pos)
            && next.kind == FormulaTokenKind::Ident
        {
            replace_end = next.end;
        }
        let prefix = partial.map_or(String::new(), |p| {
            source[p.start..pos.max(p.start)].to_string()
        });
        let needs_dot = replace_start == 0 || source.as_bytes()[replace_start - 1] != b'.';

        // At the reference root offer EVERY leaf (nested correlation leaves keep
        // their full dotted path, so each suggestion is a complete reference);
        // inside a typed chain offer only its direct children.
        let candidates: Vec<&FormulaPropertyInfo> = catalog
            .entities_of(accessor)
            .iter()
            .find(|e| e.id == id)
            .map(|e| {
                e.properties
                    .iter()
                    .filter(|p| {
                        chain.is_empty()
                            || (p.path.len() == chain.len() + 1
                                && chain.iter().enumerate().all(|(k, seg)| &p.path[k] == seg))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let items = candidates
            .into_iter()
            .map(|p| property_suggestion(p, chain.len(), needs_dot))
            .collect();
        return FormulaCompletion {
            kind: CompletionKind::Property,
            replace_start,
            replace_end,
            suggestions: rank_suggestions(&prefix, items),
            prefix,
            accessor: Some(accessor),
            id: Some(id),
            property_chain: chain,
        };
    }

    // ── toplevel: accessor / helper / builtin prefix
    let (mut replace_start, mut replace_end, mut prefix) = (pos, pos, String::new());
    if let Some(last) = last
        && last.kind == FormulaTokenKind::Ident
    {
        replace_start = last.start;
        replace_end = last.end;
        prefix = source[last.start..pos.max(last.start)].to_string();
    } else if let Some(next) = tokens.iter().find(|t| t.start == pos)
        && next.kind == FormulaTokenKind::Ident
    {
        replace_end = next.end;
    }
    FormulaCompletion {
        kind: CompletionKind::Toplevel,
        replace_start,
        replace_end,
        suggestions: rank_suggestions(&prefix, toplevel_items(catalog)),
        prefix,
        accessor: None,
        id: None,
        property_chain: Vec::new(),
    }
}

/// Detect the completion context of `caret` in `source` and return ranked,
/// prefix-filtered suggestions from the catalog.  An out-of-range caret is
/// clamped (to a char boundary); every irregular context degrades to a plain
/// toplevel completion.
pub fn completion_context(
    source: &str,
    caret: usize,
    catalog: &FormulaCatalog,
) -> FormulaCompletion {
    let mut pos = caret.min(source.len());
    while !source.is_char_boundary(pos) {
        pos -= 1;
    }
    compute_completion(source, pos, catalog)
}
