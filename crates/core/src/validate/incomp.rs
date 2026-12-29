//! `incompCoolant` checks: the spec (`fluidName`, `concentration`) and the
//! initial and boundary states of the nodes that use it.
//!
//! The INCOMP fits are valid on `[Tmin, Tmax]`, above the freezing curve of
//! a solution and, where the fluid has a vapour-pressure fit, at
//! `P ≥ P_sat(T)`.  The model does not extrapolate, so a node state outside
//! that box fails at the first property call; these checks reject it up
//! front with the node and the limit.  A state within
//! [`FREEZE_WARNING_MARGIN_K`] above the freezing point is legal but is
//! reported by [`incomp_coolant_warnings`] (readiness checklist and CLI
//! `warning:` lines), because a modest heat-rejection transient or a
//! colder boundary moves it out of the fits.

use openflume_heos::{FractionBasis, IncompError, parse_incomp_name};

use super::json_string;
use crate::fluid_assignment::{each_fluid_spec, resolve_fluid_spec};
use crate::fluids::incompressible::{
    INCOMP_CONCENTRATION_PARAM, INCOMP_NAME_PARAM, INCOMP_PARAMS, basis_label, suggest_incomp_names,
};
use crate::fluids::{FluidError, IncompConcentration, IncompCoolant, IncompParams};
use crate::js_compat::js_number_to_string;
use crate::model_advisor::{ReadinessTarget, ReadinessTargetKind, TransportWarning};
use crate::schema::NodeId;
use crate::schema::{FluidModelKind, FluidNode, FluidSpec, NetworkConfig, OptParamExt, Pair};

/// Margin above the freezing point inside which a node state draws a
/// warning \[K\].  2 K is the usual design margin on a glycol freeze point
/// and is larger than the freezing-curve fit scatter CoolProp reports for
/// the aqueous solutions (≲ 1 K).
pub const FREEZE_WARNING_MARGIN_K: f64 = 2.0;

/// Pressure and temperature the solver assumes for a node without them
/// (`create_initial_state`).
const DEFAULT_P: f64 = 1e5;
const DEFAULT_T: f64 = 300.0;

/// How many library names an unknown-name message suggests.
const SUGGESTIONS: usize = 3;

fn num(x: f64) -> String {
    js_number_to_string(x)
}

fn label_of(named: Option<&str>) -> String {
    match named {
        None => "Default fluid".to_string(),
        Some(n) => format!("Named fluid \"{n}\""),
    }
}

/// Spec checks for one `incompCoolant` [`FluidSpec`] (`named = None` is the
/// network default).  Empty when the spec builds.
pub fn incomp_spec_errors(spec: &FluidSpec, named: Option<&str>) -> Vec<String> {
    let label = label_of(named);
    let mut errors = Vec::new();
    let params = spec.params.as_ref();
    for key in params.into_iter().flat_map(|p| p.keys()) {
        if !INCOMP_PARAMS.contains(&key.as_str()) {
            errors.push(format!(
                "{label}: params.{key} is not an incompCoolant parameter (expected {INCOMP_NAME_PARAM}, {INCOMP_CONCENTRATION_PARAM})"
            ));
        }
    }
    let read = IncompParams::read(params);
    let name = match read.name {
        Some(s) if !s.is_empty() => s,
        _ => {
            errors.push(format!(
                "{label}: incompCoolant requires params.{INCOMP_NAME_PARAM} (a CoolProp INCOMP name such as \"MEG\" or \"T66\")"
            ));
            return errors;
        }
    };
    let x = match read.concentration {
        IncompConcentration::Absent => None,
        IncompConcentration::Fraction(x) => Some(x),
        IncompConcentration::Text(s) => {
            errors.push(format!(
                "{label}: params.{INCOMP_CONCENTRATION_PARAM} must be a number (a fraction, 0.4 for 40 %), got {}",
                json_string(s)
            ));
            return errors;
        }
        IncompConcentration::NotANumber => {
            errors.push(format!(
                "{label}: params.{INCOMP_CONCENTRATION_PARAM} must be a number (a fraction, 0.4 for 40 %)"
            ));
            return errors;
        }
    };
    let Err(e) = IncompCoolant::new(name, x) else {
        return errors;
    };
    let base = parse_incomp_name(name).map_or(name, |(b, _)| b);
    let shown = format!("INCOMP::{base}");
    let msg = match e {
        FluidError::Incomp(IncompError::UnknownFluid(_)) => {
            let near = suggest_incomp_names(base, SUGGESTIONS)
                .iter()
                .map(|s| format!("\"{s}\""))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "{label}: params.{INCOMP_NAME_PARAM} {} is not a CoolProp INCOMP fluid (names are case-sensitive). Closest: {near}. `openflume fluids list --incomp` lists them all.",
                json_string(name)
            )
        }
        FluidError::Incomp(IncompError::MissingConcentration {
            basis,
            x_min,
            x_max,
            ..
        }) => format!(
            "{label}: {shown} is a solution and requires params.{INCOMP_CONCENTRATION_PARAM}, a {basis} fraction in [{}, {}]",
            num(x_min),
            num(x_max)
        ),
        FluidError::Incomp(IncompError::UnexpectedConcentration { .. }) => {
            format!("{label}: {shown} is a pure fluid; remove params.{INCOMP_CONCENTRATION_PARAM}")
        }
        FluidError::Incomp(IncompError::ConcentrationOutOfRange { x, x_min, x_max }) => {
            let basis = IncompCoolant::new(base, Some(0.5 * (x_min + x_max)))
                .map(|f| basis_label(f.incomp().basis()))
                .unwrap_or(basis_label(FractionBasis::Mass));
            format!(
                "{label}: params.{INCOMP_CONCENTRATION_PARAM} {} is outside the {shown} fit range [{}, {}] ({basis})",
                num(x),
                num(x_min),
                num(x_max)
            )
        }
        other => format!("{label}: params.{INCOMP_NAME_PARAM}: {other}"),
    };
    errors.push(msg);
    errors
}

fn model_of(spec: &FluidSpec) -> Option<IncompCoolant> {
    if spec.model != FluidModelKind::IncompCoolant {
        return None;
    }
    IncompCoolant::from_params(spec.params.as_ref()).ok()
}

/// The `(what, P, T)` states of a node that must lie in the fits: the
/// initial/boundary state and every schedule point.  A schedule point is
/// paired with the node's own value of the other variable.
fn node_states(node: &FluidNode) -> Vec<(String, f64, f64)> {
    let p0 = node.pressure.resolved();
    let t0 = node.temperature.resolved();
    let (p, t) = (p0.unwrap_or(DEFAULT_P), t0.unwrap_or(DEFAULT_T));
    let what = match (p0.is_some(), t0.is_some()) {
        (_, false) => format!("default temperature {} K", num(DEFAULT_T)),
        _ => format!("temperature {} K", num(t)),
    };
    let mut out = vec![(what, p, t)];
    let pts = |s: &Option<Vec<Pair>>| s.clone().unwrap_or_default();
    for pair in pts(&node.temperature_schedule) {
        out.push((
            format!(
                "temperatureSchedule value {} K at t = {} s",
                num(pair[1]),
                num(pair[0])
            ),
            p,
            pair[1],
        ));
    }
    for pair in pts(&node.pressure_schedule) {
        out.push((
            format!(
                "pressureSchedule value {} Pa at t = {} s",
                num(pair[1]),
                num(pair[0])
            ),
            pair[1],
            t,
        ));
    }
    out
}

/// Node initial and boundary states (and schedule points) against the fit
/// box of the node's `incompCoolant`: `[Tmin, Tmax]`, the freezing point,
/// and `P ≥ P_sat(T)`.
pub fn validate_incomp_nodes(config: &NetworkConfig) -> Vec<String> {
    let mut errors = Vec::new();
    for node in &config.nodes {
        let Some(f) = model_of(resolve_fluid_spec(config, node)) else {
            continue;
        };
        let lib = f.incomp();
        let name = f.canonical_name();
        for (what, p, t) in node_states(node) {
            if !(t >= lib.t_min() && t <= lib.t_max()) {
                errors.push(format!(
                    "Node {}: {what} is outside the {name} fit range [{}, {}] K",
                    node.id,
                    num(lib.t_min()),
                    num(lib.t_max())
                ));
                continue;
            }
            if let Ok(tf) = lib.freezing_temperature(p)
                && t < tf
            {
                errors.push(format!(
                    "Node {}: {what} is below the freezing point {} K of {name}",
                    node.id,
                    num(tf)
                ));
                continue;
            }
            if let Ok(psat) = lib.saturation_pressure(t)
                && psat > 0.0
                && p < psat
            {
                errors.push(format!(
                    "Node {}: pressure {} Pa is below the {name} saturation pressure {} Pa at {} K ({what}); the liquid would boil and the model is liquid-only",
                    node.id,
                    num(p),
                    num(psat),
                    num(t)
                ));
            }
        }
    }
    errors
}

/// Advisory findings on `incompCoolant` networks: node states within
/// [`FREEZE_WARNING_MARGIN_K`] of the freezing point, and library fluids
/// without a viscosity fit (the solver then runs with μ = 0, as for a HEOS
/// fluid without one).
pub fn incomp_coolant_warnings(config: &NetworkConfig) -> Vec<TransportWarning> {
    let mut out = Vec::new();
    let node_target = |id: &NodeId| ReadinessTarget {
        kind: ReadinessTargetKind::Node,
        id: id.to_string(),
    };
    for (named, spec) in each_fluid_spec(config) {
        let Some(f) = model_of(spec) else {
            continue;
        };
        let users: Vec<&FluidNode> = config
            .nodes
            .iter()
            .filter(|n| std::ptr::eq(resolve_fluid_spec(config, n), spec))
            .collect();
        if users.is_empty() {
            continue;
        }
        let lib = f.incomp();
        let name = f.canonical_name();
        if !lib.catalogue_entry().has_viscosity {
            let n = users.len();
            out.push(TransportWarning {
                message: format!(
                    "{}: {name} has no viscosity correlation, so the solver uses μ = 0 (the inviscid limit) at {n} node{}: viscous friction and Reynolds-number correlations are not physical there.",
                    label_of(named),
                    if n == 1 { "" } else { "s" }
                ),
                targets: users.iter().map(|n| node_target(&n.id)).collect(),
            });
        }
        for node in &users {
            for (what, p, t) in node_states(node) {
                let Ok(tf) = lib.freezing_temperature(p) else {
                    continue;
                };
                if t >= tf && t < tf + FREEZE_WARNING_MARGIN_K {
                    out.push(TransportWarning {
                        message: format!(
                            "Node {}: {what} is within {} K of the freezing point {} K of {name}; the fits end there and a colder state fails the solve.",
                            node.id,
                            num(FREEZE_WARNING_MARGIN_K),
                            num(tf)
                        ),
                        targets: vec![node_target(&node.id)],
                    });
                }
            }
        }
    }
    out
}
