//! External-transport real fluids.
//!
//! Some CoolProp HEOS fluids (for example R21, the Shuttle radiator coolant)
//! ship density, specific heat and enthalpy but no viscosity or thermal
//! conductivity.  By default validation rejects them ([`super::fluid_spec`])
//! because a solve would silently use zero transport.  A network that never
//! needs the fluid's own viscosity or conductivity — imposed-flow
//! (flowSource) branches and a custom convection expression that carries its
//! own mu(T) and k(T) — can opt in with `fluid.params.transport = "external"`.
//!
//! Opting in is a promise, so this pass enforces it.  On a fluid with
//! external transport every branch component must be one that never reads
//! viscosity, and every convection conductor must either use a literal h or
//! the `custom` model with an expression that does not read the built-in
//! `mu`, `k`, `Pr` or `Re` (those identifiers are zero or absent for a fluid
//! without a transport model, and an expression reading them would silently
//! fall back to the conductor's fallback h).

use std::collections::{HashMap, HashSet};

use crate::fluid_assignment::resolve_fluid_spec;
use crate::fluids::RealFluidParams;
use crate::schema::{
    ComponentKind, ConductorType, CorrelationModel, FluidModelKind, FluidNode,
    ResolvedNetworkConfig,
};
use crate::usercode::expression::{ExprNode, parse_expression};

/// Value of `fluid.params.transport` that declares user-supplied transport.
pub use crate::fluids::EXTERNAL_TRANSPORT;

/// Branch component types whose closures depend on density and flow only,
/// never on viscosity (checked against `components`).  Everything else is
/// rejected on an external-transport fluid, including any component type
/// added later until it is reviewed and listed here.
pub const VISCOSITY_FREE_COMPONENTS: [ComponentKind; 12] = [
    ComponentKind::FlowSource,
    ComponentKind::Orifice,
    ComponentKind::Resistance,
    ComponentKind::Valve,
    ComponentKind::CheckValve,
    ComponentKind::DynamicCheckValve,
    ComponentKind::ReliefValve,
    ComponentKind::Pump,
    ComponentKind::AreaChange,
    ComponentKind::Regulator,
    ComponentKind::CavitatingVenturi,
    ComponentKind::DpTable,
];

/// Scope identifiers that carry the fluid's built-in transport.
const BUILTIN_TRANSPORT_IDENTIFIERS: [&str; 4] = ["mu", "k", "Pr", "Re"];

fn identifiers<'a>(node: &'a ExprNode, out: &mut HashSet<&'a str>) {
    match node {
        ExprNode::Ident(name) => {
            out.insert(name);
        }
        ExprNode::Unary { arg, .. } => identifiers(arg, out),
        ExprNode::Binary { left, right, .. } => {
            identifiers(left, out);
            identifiers(right, out);
        }
        ExprNode::Cond { cond, then, else_ } => {
            identifiers(cond, out);
            identifiers(then, out);
            identifiers(else_, out);
        }
        ExprNode::Call { callee, args } => {
            // The callee is a builtin or scope function name, not a quantity.
            if !matches!(**callee, ExprNode::Ident(_)) {
                identifiers(callee, out);
            }
            for a in args {
                identifiers(a, out);
            }
        }
        ExprNode::Prop { object, .. } => identifiers(object, out),
        ExprNode::Num(_) | ExprNode::Str(_) => {}
    }
}

/// The `names` that the expression `source` reads as identifiers, in the
/// order of `names`.  An expression that does not parse reads nothing: the
/// conductor validator reports the parse error.
pub(crate) fn expression_reads<'n>(source: &str, names: &[&'n str]) -> Vec<&'n str> {
    let Ok(ast) = parse_expression(source) else {
        return Vec::new();
    };
    let mut ids = HashSet::new();
    identifiers(&ast, &mut ids);
    names.iter().copied().filter(|n| ids.contains(n)).collect()
}

pub fn validate_external_transport(config: &ResolvedNetworkConfig) -> Vec<String> {
    let is_external = |node: &FluidNode| {
        let spec = resolve_fluid_spec(config, node);
        spec.model == FluidModelKind::RealFluid
            && RealFluidParams::read(spec.params.as_ref()).declares_external_transport()
    };
    if !config.nodes.iter().any(is_external) {
        return Vec::new();
    }

    let mut errors: Vec<String> = Vec::new();
    // `new Map(nodes.map(...))`: the LAST node with an id wins.
    let node_by_id: HashMap<&str, &FluidNode> =
        config.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    for b in &config.branches {
        let Some(from) = node_by_id.get(b.from.as_str()) else {
            continue;
        };
        if !is_external(from) {
            continue;
        }
        let kind = b.component.kind();
        if !VISCOSITY_FREE_COMPONENTS.contains(&kind) {
            let ty = kind.as_str();
            errors.push(format!(
                "Branch {}: component \"{ty}\" needs the fluid viscosity, but the fluid has params.transport = \"{EXTERNAL_TRANSPORT}\" \
                 (no built-in transport). Use a flowSource (or another viscosity-free component) or pick a fluid with a transport model.",
                b.id
            ));
        }
    }

    for c in config.conductors.iter().flatten() {
        let ConductorType::Convection { correlation, .. } = &c.spec else {
            continue;
        };
        let fluid_end = [
            node_by_id.get(c.from.as_str()),
            node_by_id.get(c.to.as_str()),
        ]
        .into_iter()
        .flatten()
        .find(|n| is_external(n));
        let Some(fluid_end) = fluid_end else {
            continue;
        };
        let Some(corr) = correlation else {
            continue; // literal h needs no transport
        };
        if corr.model != CorrelationModel::Custom {
            errors.push(format!(
                "Conductor {}: convection model \"{}\" needs the fluid viscosity and conductivity, but fluid node {} \
                 has params.transport = \"{EXTERNAL_TRANSPORT}\". Use the \"custom\" model with your own mu(T) and k(T), or a literal h.",
                c.id,
                correlation_model_name(corr.model),
                fluid_end.id
            ));
            continue;
        }
        let found = expression_reads(
            corr.expression.as_deref().unwrap_or(""),
            &BUILTIN_TRANSPORT_IDENTIFIERS,
        );
        if !found.is_empty() {
            errors.push(format!(
                "Conductor {}: the custom h expression reads {}, which is not available for fluid node {} \
                 (params.transport = \"{EXTERNAL_TRANSPORT}\" means no built-in viscosity or conductivity). Compute them in the expression \
                 from Tf and params.",
                c.id,
                found.join(", "),
                fluid_end.id
            ));
        }
    }
    errors
}

pub(crate) fn correlation_model_name(model: CorrelationModel) -> &'static str {
    match model {
        CorrelationModel::DittusBoelter => "dittusBoelter",
        CorrelationModel::Miropolskii => "miropolskii",
        CorrelationModel::DarrHartwig => "darrHartwig",
        CorrelationModel::TtWf => "ttWf",
        CorrelationModel::Custom => "custom",
    }
}
