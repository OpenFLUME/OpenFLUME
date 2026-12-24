//! `realMixture` checks: the mixture specs, the composition of every mixture
//! node, and the features a mixture node does not support.
//!
//! A mixture node carries its composition as unknowns of the Newton system
//! (`solver::kernel` species rows), and its properties come from the Dalton
//! model at that composition (`fluids::real_mixture`).  The capillary
//! channel needs an incompressible liquid, and the phase-selective draw and
//! the correlation layer read the node through one fixed fluid model, so
//! they are refused at a mixture node instead of being evaluated at a
//! composition the node no longer has.

use std::collections::HashSet;

use super::issue::{MixtureCompositionProblem, MixtureSpecProblem, ValidationIssue};
use crate::fluid_assignment::{mixture_components, resolved_fluid_name};
use crate::fluids::{RealFluidParams, RealMixtureParams, canonicalize_fluid_name};
use crate::schema::{
    BranchComponent, ComponentKind, ConductorType, FluidModelKind, FluidNode, NodeKind,
    ResolvedNetworkConfig,
};

/// The branch components a mixture node supports: the ones whose closure
/// reads the upstream density, viscosity and frozen sound speed, or only the
/// pressures and the imposed flow (design §1.5 of the mixing work); the
/// heated pipe and heat exchanger, which read T(P, h) and c_p of the stream
/// at its composition; the nozzle and the turbine, which expand the mixture
/// on its isentrope at frozen composition; and the cavitating venturi and
/// the injector, which read the vapor pressure of the mixture's single
/// condensable component (`FluidModel::vapor_pressure`); and the pump,
/// whose rise reads the volumetric flow at the upstream mixture density.
/// The turbomachines read the inlet at the iterate's composition.  Each
/// matches the pure fluid at Y = 0 of the other components
/// (`tests/mixture_pure_limit.rs`).  The compressor is refused: fed by
/// nitrogen above its critical temperature with a 1e-9 trace of helium, its
/// steady mixture solve does not converge (residual 3.5 at 1 MPa, 1.9e-9
/// against the 1e-9 tolerance at 5 MPa) where the pure solve does.
fn supports_mixture(kind: ComponentKind) -> bool {
    match kind {
        ComponentKind::Pipe
        | ComponentKind::Orifice
        | ComponentKind::Resistance
        | ComponentKind::Valve
        | ComponentKind::CheckValve
        | ComponentKind::DynamicCheckValve
        | ComponentKind::ReliefValve
        | ComponentKind::Bend
        | ComponentKind::AreaChange
        | ComponentKind::FlowSource
        | ComponentKind::Regulator
        | ComponentKind::DpTable
        | ComponentKind::CustomResistance
        | ComponentKind::RectChannel
        | ComponentKind::UserComponent
        | ComponentKind::HeatedPipe
        | ComponentKind::HeatExchanger
        | ComponentKind::Nozzle
        | ComponentKind::CavitatingVenturi
        | ComponentKind::Injector
        | ComponentKind::Turbine
        | ComponentKind::Pump => true,
        ComponentKind::CapillaryChannel | ComponentKind::Compressor => false,
    }
}

/// The named mixture a node holds, if any.
fn node_mixture<'a>(config: &'a ResolvedNetworkConfig, node: &FluidNode) -> Option<&'a str> {
    let name = resolved_fluid_name(node)?;
    let (key, _) = config.fluids.as_ref()?.get_key_value(name)?;
    mixture_components(config, key).map(|_| key.as_str())
}

/// Validate every `realMixture` spec and the nodes, branches, conductors and
/// settings that touch one.
pub fn validate_mixtures(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    if config.fluid.model == FluidModelKind::RealMixture {
        errors.push(ValidationIssue::MixtureAsDefaultFluid);
    }
    for node in &config.nodes {
        if node.partial_pressures.is_some() && node_mixture(config, node).is_none() {
            errors.push(ValidationIssue::PartialPressuresWithoutMixture {
                node: node.id.clone(),
            });
        }
    }
    let mut any_mixture = false;
    for (name, spec) in config.fluids.iter().flatten() {
        if spec.model != FluidModelKind::RealMixture {
            continue;
        }
        any_mixture = true;
        let mut problem = |problem| {
            errors.push(ValidationIssue::MixtureSpec {
                fluid: name.clone(),
                problem,
            });
        };
        for key in spec.params.iter().flat_map(|p| p.keys()) {
            if !RealMixtureParams::KEYS.contains(&key.as_str()) {
                problem(MixtureSpecProblem::UnknownParam { key: key.clone() });
            }
        }
        let read = RealMixtureParams::read(spec.params.as_ref());
        if read.mixing_rule().is_err() {
            let got = read.mixing_rule.map(|v| v.label()).unwrap_or_default();
            problem(MixtureSpecProblem::MixingRule {
                got: serde_json::to_string(&got).unwrap_or(got),
            });
        }
        let components = read.components().unwrap_or(&[]);
        if components.is_empty() {
            problem(MixtureSpecProblem::Components);
        }
        let mut seen: Vec<(&str, &str)> = Vec::new();
        for c in components {
            let Some(component) = config
                .fluids
                .as_ref()
                .and_then(|f| f.get(c))
                .filter(|s| s.model == FluidModelKind::RealFluid)
            else {
                problem(MixtureSpecProblem::UnknownComponent {
                    component: c.clone(),
                });
                continue;
            };
            if seen.iter().any(|(n, _)| *n == c.as_str()) {
                problem(MixtureSpecProblem::DuplicateComponent {
                    component: c.clone(),
                });
                continue;
            }
            // The catalogue check of the component itself is reported on its
            // own spec; an unknown name only drops out of the substance test.
            let real = RealFluidParams::read(component.params.as_ref());
            if let Some(canonical) = real.name_text().and_then(canonicalize_fluid_name) {
                if let Some((first, _)) = seen.iter().find(|(_, s)| *s == canonical) {
                    problem(MixtureSpecProblem::SameSubstance {
                        first: (*first).to_string(),
                        second: c.clone(),
                        substance: canonical.to_string(),
                    });
                }
                seen.push((c, canonical));
            } else {
                seen.push((c, ""));
            }
        }
    }
    if !any_mixture {
        return errors;
    }

    let mixture_nodes: HashSet<&str> = config
        .nodes
        .iter()
        .filter(|n| node_mixture(config, n).is_some())
        .map(|n| n.id.as_str())
        .collect();
    if mixture_nodes.is_empty() {
        return errors;
    }
    if config.species.as_ref().is_some_and(|s| !s.names.is_empty()) {
        errors.push(ValidationIssue::MixtureWithSpecies);
    }
    if config.settings.kinetic_energy == Some(true) {
        errors.push(ValidationIssue::MixtureSetting {
            setting: "kineticEnergy",
        });
    }
    if config.settings.momentum_flux == Some(true) {
        errors.push(ValidationIssue::MixtureSetting {
            setting: "momentumFlux",
        });
    }

    for node in &config.nodes {
        let Some(mixture) = node_mixture(config, node) else {
            continue;
        };
        errors.extend(composition_issues(config, node, mixture));
        if node.gas_cushion.is_some() {
            errors.push(ValidationIssue::MixtureNodeField {
                node: node.id.clone(),
                field: "gasCushion",
            });
        }
    }

    for branch in &config.branches {
        // A draw at a mixture node is refused by the draw check itself
        // (`DrawNeedsRealFluid`).
        let touches = [&branch.from, &branch.to]
            .iter()
            .any(|n| mixture_nodes.contains(n.as_str()));
        if !touches {
            continue;
        }
        let kind = branch.component.kind();
        if !supports_mixture(kind) {
            errors.push(ValidationIssue::MixtureComponentUnsupported {
                id: branch.id.clone(),
                kind,
            });
        }
        // The boiling closures of a heated pipe are correlations for one
        // boiling substance on its saturation curve; a mixture stream has
        // none of its own.
        if let BranchComponent::HeatedPipe {
            boiling_model: Some(_),
            ..
        } = &branch.component
        {
            errors.push(ValidationIssue::MixtureBoilingModel {
                id: branch.id.clone(),
            });
        }
    }

    for c in config.conductors.iter().flatten() {
        let ConductorType::Convection {
            correlation: Some(_),
            ..
        } = &c.spec
        else {
            continue;
        };
        for end in [&c.from, &c.to] {
            if mixture_nodes.contains(end.as_str()) {
                errors.push(ValidationIssue::MixtureConductor {
                    id: c.id.clone(),
                    node: end.clone(),
                    what: "a convection correlation",
                });
            }
        }
    }

    for jn in config.junctions.iter().flatten() {
        let inlet_nodes = jn.inlets.iter().filter_map(|i| {
            config
                .branches
                .iter()
                .find(|b| b.id == i.branch)
                .map(|b| &b.from)
        });
        for node in std::iter::once(&jn.node).chain(inlet_nodes) {
            if mixture_nodes.contains(node.as_str()) {
                errors.push(ValidationIssue::MixtureJunction {
                    junction: jn.id.clone(),
                    node: node.clone(),
                });
            }
        }
    }
    errors
}

/// The composition of one mixture node: `massFractions` or, on an internal
/// node, `partialPressures` with a temperature and no pressure.
fn composition_issues(
    config: &ResolvedNetworkConfig,
    node: &FluidNode,
    mixture: &str,
) -> Vec<ValidationIssue> {
    let components = mixture_components(config, mixture).unwrap_or(&[]);
    let mut out = Vec::new();
    let mut push = |problem| {
        out.push(ValidationIssue::MixtureComposition {
            node: node.id.clone(),
            fluid: mixture.to_string(),
            problem,
        });
    };
    let (field, map) = match (&node.mass_fractions, &node.partial_pressures) {
        (None, None) => {
            push(MixtureCompositionProblem::Missing);
            return out;
        }
        (Some(_), Some(_)) => {
            push(MixtureCompositionProblem::Both);
            return out;
        }
        (Some(m), None) => ("massFractions", m),
        (None, Some(m)) => ("partialPressures", m),
    };
    let mut any_positive = false;
    for (key, v) in map {
        if !components.iter().any(|c| c == key) {
            push(MixtureCompositionProblem::UnknownKey {
                field,
                key: key.clone(),
                components: components.join(", "),
            });
        }
        if !(v.is_finite() && *v >= 0.0) {
            push(MixtureCompositionProblem::Value {
                field,
                key: key.clone(),
            });
        } else if *v > 0.0 {
            any_positive = true;
        }
    }
    if !any_positive {
        push(MixtureCompositionProblem::AllZero { field });
    }
    if field == "partialPressures" {
        if node.node_type != NodeKind::Internal {
            push(MixtureCompositionProblem::PartialPressuresOnBoundary);
        }
        if node.temperature.is_none() {
            push(MixtureCompositionProblem::PartialPressuresNeedTemperature);
        }
        if node.pressure.is_some() {
            push(MixtureCompositionProblem::PartialPressuresWithPressure);
        }
    }
    out
}
