//! Thermal-conductor validation: id uniqueness, endpoint reference/type
//! checks (via `topology`), and per-kind checks — conduction (k),
//! convection (h or a correlation, including the darrHartwig/ttWf/custom
//! model-specific requirements), and radiation.

use std::collections::{HashMap, HashSet};

use super::expressions::check_expression;
use crate::fluid_assignment::resolve_fluid_spec;
use crate::js_compat::js_number_to_string;
use crate::schema::{
    ConductionK, ConductorType, CorrelationModel, FluidModelKind, FluidNode, Param,
    ResolvedNetworkConfig, SolidKind, SolidPropertySpec, SolveMode,
};
use crate::solid_properties::{SolidProperty, is_time_table_spec, validate_solid_property_spec};
use crate::topology::{EndpointClass, TopologyModel, classify_endpoint};

fn pos(p: &Param) -> f64 {
    p.resolved()
}

pub fn validate_conductors(
    config: &ResolvedNetworkConfig,
    topology: &TopologyModel,
) -> Vec<String> {
    let mut errors: Vec<String> = Vec::new();
    let mut conductor_ids: HashSet<&str> = HashSet::new();
    let transient = config.settings.mode == SolveMode::Transient;

    let mut first_node: HashMap<&str, &FluidNode> = HashMap::new();
    for n in &config.nodes {
        first_node.entry(n.id.as_str()).or_insert(n);
    }

    for cond in config.conductors.iter().flatten() {
        let id = &cond.id;
        if !conductor_ids.insert(id) {
            errors.push(format!("Duplicate conductor id: {id}"));
        }

        let from_class = classify_endpoint(topology, &cond.from);
        let to_class = classify_endpoint(topology, &cond.to);
        if from_class == EndpointClass::Missing {
            errors.push(format!(
                "Conductor {id} references missing node: {}",
                cond.from
            ));
        }
        if to_class == EndpointClass::Missing {
            errors.push(format!(
                "Conductor {id} references missing node: {}",
                cond.to
            ));
        }
        if cond.from == cond.to {
            errors.push(format!("Conductor {id} must connect two different nodes"));
        }

        let from_fluid = from_class == EndpointClass::Fluid;
        let to_fluid = to_class == EndpointClass::Fluid;

        match &cond.spec {
            ConductorType::Conduction { k, area, length } => {
                match k {
                    ConductionK::Property(SolidPropertySpec::Constant(k)) => {
                        if *k <= 0.0 {
                            errors.push(format!("Conductor {id} k must be positive"));
                        }
                    }
                    ConductionK::Property(spec) => {
                        errors.extend(validate_solid_property_spec(
                            Some(spec),
                            SolidProperty::K,
                            &format!("Conductor {id}"),
                        ));
                        // Time-varying k has no steady meaning — reject it
                        // explicitly (never silently evaluate at t = 0).
                        if !transient && is_time_table_spec(Some(spec)) {
                            errors.push(format!(
                                "Conductor {id}: k timeTable is only supported in transient mode (a time-varying property has no steady-state meaning)"
                            ));
                        }
                    }
                    ConductionK::Formula { .. } => {
                        unreachable!("formula bindings are resolved before validation")
                    }
                }
                if pos(area) <= 0.0 {
                    errors.push(format!("Conductor {id} area must be positive"));
                }
                if pos(length) <= 0.0 {
                    errors.push(format!("Conductor {id} length must be positive"));
                }
                if from_fluid || to_fluid {
                    errors.push(format!(
                        "Conductor {id} conduction endpoints must be solid or ambient nodes"
                    ));
                }
            }
            ConductorType::Convection {
                h,
                area,
                correlation,
            } => {
                let fluid_node = if from_fluid {
                    first_node.get(cond.from.as_str()).copied()
                } else if to_fluid {
                    first_node.get(cond.to.as_str()).copied()
                } else {
                    None
                };
                let conv_fluid_model = match fluid_node {
                    Some(n) => resolve_fluid_spec(config, n).model,
                    None => config.fluid.model,
                };
                let h = h.as_ref().map(pos);
                if let Some(corr) = correlation {
                    if corr.model == CorrelationModel::Custom {
                        // Custom h expression (correlations): the safe
                        // expression language only — parseable here via the
                        // shared check_expression convention.  No realFluid
                        // requirement: generic expressions
                        // (G/D/area/Tf/Tw/P/t + params) work on any fluid
                        // model, and we deliberately do NO static identifier
                        // inference — an expression that needs a fluid
                        // property the model does not carry (e.g. k on
                        // incompressible) fails over to the fallback h at
                        // runtime.
                        if let Some(e) = check_expression(
                            corr.expression.as_deref(),
                            &format!("Conductor {id} custom correlation expression"),
                        ) {
                            errors.push(e);
                        }
                        // diameter/flowArea are OPTIONAL for custom but
                        // positive when set.
                        if corr.diameter.as_ref().is_some_and(|d| !(pos(d) > 0.0)) {
                            errors.push(format!(
                                "Conductor {id} correlation diameter must be positive"
                            ));
                        }
                        if corr.flow_area.as_ref().is_some_and(|a| !(pos(a) > 0.0)) {
                            errors.push(format!(
                                "Conductor {id} correlation flowArea must be positive"
                            ));
                        }
                        for (key, value) in corr.params.iter().flatten() {
                            if !value.is_finite() {
                                errors.push(format!(
                                    "Conductor {id} custom correlation param \"{key}\" must be a finite number"
                                ));
                            }
                        }
                    } else {
                        if conv_fluid_model == FluidModelKind::IncompCoolant {
                            // Dittus–Boelter needs only the single-phase
                            // μ, cp, k the INCOMP fits carry; the boiling
                            // and chilldown models need a saturation curve.
                            if corr.model != CorrelationModel::DittusBoelter {
                                errors.push(format!(
                                    "Conductor {id} correlation {} needs a saturation curve; \
                                     an incompCoolant fluid supports dittusBoelter or custom",
                                    crate::validate::external_transport::correlation_model_name(
                                        corr.model
                                    )
                                ));
                            }
                        } else if conv_fluid_model != FluidModelKind::RealFluid {
                            errors.push(format!(
                                "Conductor {id} correlation requires realFluid fluid model"
                            ));
                        }
                        if corr.diameter.as_ref().is_none_or(|d| pos(d) <= 0.0) {
                            errors.push(format!(
                                "Conductor {id} correlation diameter must be positive"
                            ));
                        }
                        if corr.flow_area.as_ref().is_some_and(|a| pos(a) <= 0.0) {
                            errors.push(format!(
                                "Conductor {id} correlation flowArea must be positive"
                            ));
                        }
                        if corr.expression.is_some() {
                            errors.push(format!(
                                "Conductor {id} correlation expression is only supported for the custom model"
                            ));
                        }
                        if corr.params.is_some() {
                            errors.push(format!(
                                "Conductor {id} correlation params are only supported for the custom model"
                            ));
                        }
                    }
                    let axial = corr.axial_position.as_ref().map(pos);
                    let inlet_re = corr.inlet_liquid_reynolds.as_ref().map(pos);
                    if corr.model == CorrelationModel::DarrHartwig {
                        // The quench-front distance L = z − z_qf (SPEC §3.4)
                        // needs the conductor's axial coordinate — no
                        // defensible default exists.
                        if !axial.is_some_and(|z| z >= 0.0) {
                            errors.push(format!(
                                "Conductor {id} darrHartwig correlation requires axialPosition >= 0 (m from pipe inlet)"
                            ));
                        }
                        if inlet_re.is_some_and(|re| !(re > 0.0)) {
                            errors.push(format!(
                                "Conductor {id} darrHartwig inletLiquidReynolds must be positive if provided"
                            ));
                        }
                    }
                    if corr.model == CorrelationModel::TtWf {
                        // TT-WF: a 1-D network segment with an identifiable
                        // axial direction, a wall thermal mass, and a local
                        // P,h,G,Tw.  The wetted-fraction state advances once
                        // per ACCEPTED transient step, so the model is only
                        // defined in transient mode.
                        if !transient {
                            errors.push(format!(
                                "Conductor {id} ttWf correlation requires transient mode (the wetted-fraction state advances per accepted step)"
                            ));
                        }
                        if !axial.is_some_and(|z| z >= 0.0) {
                            errors.push(format!(
                                "Conductor {id} ttWf correlation requires axialPosition >= 0 (m from pipe inlet)"
                            ));
                        }
                        if !corr.segment_length.as_ref().is_some_and(|l| pos(l) > 0.0) {
                            errors.push(format!(
                                "Conductor {id} ttWf correlation requires segmentLength > 0 (axial segment length Δz, m)"
                            ));
                        }
                        if inlet_re.is_some_and(|re| !(re > 0.0)) {
                            errors.push(format!(
                                "Conductor {id} ttWf inletLiquidReynolds must be positive if provided"
                            ));
                        }
                        // Globally-fixed PHYSICAL parameters with
                        // pre-registered hard bounds (design §"Candidate
                        // Parameters").  Solver numerics (blend widths,
                        // smooth-min eps, quality floor) are NOT exposed.
                        if let Some(v) = corr.front_energy_factor.as_ref().map(pos)
                            && !(v.is_finite() && v >= 0.25 && v <= 4.0)
                        {
                            errors.push(format!(
                                "Conductor {id} ttWf frontEnergyFactor (C_q) must be in [0.25, 4] (got {})",
                                js_number_to_string(v)
                            ));
                        }
                        if let Some(v) = corr.rewet_hysteresis_offset_k.as_ref().map(pos)
                            && !(v.is_finite() && v >= 0.0 && v <= 5.0)
                        {
                            errors.push(format!(
                                "Conductor {id} ttWf rewetHysteresisOffsetK (ΔT_h) must be in [0, 5] K (got {})",
                                js_number_to_string(v)
                            ));
                        }
                        // Wall thermal mass: the non-fluid endpoint must be a
                        // solid node (ambient nodes are infinite reservoirs —
                        // no wall energy E'_q to limit a front).  In
                        // transient mode solid nodes already require
                        // mass > 0 and cp (checked above).
                        let wall_id = if from_fluid { &cond.to } else { &cond.from };
                        let wall_is_solid = config
                            .solid_nodes
                            .iter()
                            .flatten()
                            .find(|s| s.id == *wall_id)
                            .is_some_and(|s| s.solid_type == SolidKind::Solid);
                        if !wall_is_solid {
                            errors.push(format!(
                                "Conductor {id} ttWf correlation requires a solid (non-ambient) wall endpoint with thermal mass"
                            ));
                        }
                    }
                    // Fluid-front transport gate (docs/fluid-front-transport.md):
                    // the transported front fraction is a TT-WF-model state —
                    // the flag is meaningless on any other correlation model.
                    if corr.fluid_front.is_some() && corr.model != CorrelationModel::TtWf {
                        errors.push(format!(
                            "Conductor {id}: fluidFront gate is only supported for the ttWf correlation model"
                        ));
                    }
                    if h.is_some_and(|h| h <= 0.0) {
                        errors.push(format!(
                            "Conductor {id} h (fallback floor) must be positive if provided"
                        ));
                    }
                } else if !h.is_some_and(|h| h > 0.0) {
                    errors.push(format!("Conductor {id} h must be positive"));
                }
                if pos(area) <= 0.0 {
                    errors.push(format!("Conductor {id} area must be positive"));
                }
                let fluid_count = usize::from(from_fluid) + usize::from(to_fluid);
                if fluid_count != 1 {
                    errors.push(format!(
                        "Conductor {id} convection must have exactly one fluid endpoint"
                    ));
                }
            }
            ConductorType::Radiation {
                emissivity,
                area,
                view_factor,
            } => {
                let e = pos(emissivity);
                if e <= 0.0 || e > 1.0 {
                    errors.push(format!("Conductor {id} emissivity must be in (0,1]"));
                }
                if pos(area) <= 0.0 {
                    errors.push(format!("Conductor {id} area must be positive"));
                }
                let vf = pos(view_factor);
                if vf <= 0.0 || vf > 1.0 {
                    errors.push(format!("Conductor {id} viewFactor must be in (0,1]"));
                }
                if from_fluid || to_fluid {
                    errors.push(format!(
                        "Conductor {id} radiation endpoints must be solid or ambient nodes"
                    ));
                }
            }
        }
    }

    errors
}
