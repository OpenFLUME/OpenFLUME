//! Thermal-conductor validation: id uniqueness, endpoint reference/type
//! checks (via `topology`), and per-kind checks — conduction (k),
//! convection (h or a correlation, including the darrHartwig/ttWf/custom
//! model-specific requirements), and radiation.

use std::collections::{HashMap, HashSet};

use super::expressions::check_expression;
use super::issue::{EntityKind, ParamRule, ValidationIssue};
use crate::fluid_assignment::resolve_fluid_spec;
use crate::heat_pipe::WickModel;
use crate::js_compat::js_number_to_string;
use crate::schema::ConductorId;
use crate::schema::{
    ConductionK, ConductorKind, ConductorType, CorrelationModel, FluidModelKind, FluidNode,
    HeatPipeSpec, HeatPipeWick, Param, ResolvedNetworkConfig, SolidKind, SolidPropertySpec,
    SolveMode, ThermoelectricSpec,
};
use crate::solid_properties::{SolidProperty, is_time_table_spec, validate_solid_property_spec};
use crate::topology::{EndpointClass, TopologyModel, classify_endpoint};

fn pos(p: &Param) -> f64 {
    p.resolved()
}

pub fn validate_conductors(
    config: &ResolvedNetworkConfig,
    topology: &TopologyModel,
) -> Vec<ValidationIssue> {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    let mut conductor_ids: HashSet<&ConductorId> = HashSet::new();
    let transient = config.settings.mode == SolveMode::Transient;

    let mut first_node: HashMap<&str, &FluidNode> = HashMap::new();
    for n in &config.nodes {
        first_node.entry(n.id.as_str()).or_insert(n);
    }

    for cond in config.conductors.iter().flatten() {
        let id = &cond.id;
        if !conductor_ids.insert(id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Conductor,
                id: id.to_string(),
            });
        }

        let from_class = classify_endpoint(topology, &cond.from);
        let to_class = classify_endpoint(topology, &cond.to);
        if from_class == EndpointClass::Missing {
            errors.push(ValidationIssue::ConductorMissingNode {
                conductor: id.clone(),
                node: cond.from.clone(),
            });
        }
        if to_class == EndpointClass::Missing {
            errors.push(ValidationIssue::ConductorMissingNode {
                conductor: id.clone(),
                node: cond.to.clone(),
            });
        }
        if cond.from == cond.to {
            errors.push(ValidationIssue::ConductorSelfLoop { id: id.clone() });
        }

        let from_fluid = from_class == EndpointClass::Fluid;
        let to_fluid = to_class == EndpointClass::Fluid;

        match &cond.spec {
            ConductorType::Conduction { k, area, length } => {
                match k {
                    ConductionK::Property(SolidPropertySpec::Constant(k)) => {
                        if *k <= 0.0 {
                            errors.push(ValidationIssue::ConductorParam {
                                id: id.clone(),
                                field: "k",
                                rule: ParamRule::Positive,
                            });
                        }
                    }
                    ConductionK::Property(spec) => {
                        errors.extend(ValidationIssue::others(validate_solid_property_spec(
                            Some(spec),
                            SolidProperty::K,
                            &format!("Conductor {id}"),
                        )));
                        // Time-varying k has no steady meaning — reject it
                        // explicitly (never silently evaluate at t = 0).
                        if !transient && is_time_table_spec(Some(spec)) {
                            errors.push(ValidationIssue::ConductorKTimeTableSteady {
                                id: id.clone(),
                            });
                        }
                    }
                    ConductionK::Formula { .. } => {
                        unreachable!("formula bindings are resolved before validation")
                    }
                }
                if pos(area) <= 0.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "area",
                        rule: ParamRule::Positive,
                    });
                }
                if pos(length) <= 0.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "length",
                        rule: ParamRule::Positive,
                    });
                }
                if from_fluid || to_fluid {
                    errors.push(ValidationIssue::ConductorEndpointsNotSolid {
                        id: id.clone(),
                        kind: ConductorKind::Conduction,
                    });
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
                            errors.push(ValidationIssue::Other(e));
                        }
                        // diameter/flowArea are OPTIONAL for custom but
                        // positive when set.
                        if corr.diameter.as_ref().is_some_and(|d| !(pos(d) > 0.0)) {
                            errors.push(ValidationIssue::ConductorParam {
                                id: id.clone(),
                                field: "correlation diameter",
                                rule: ParamRule::Positive,
                            });
                        }
                        if corr.flow_area.as_ref().is_some_and(|a| !(pos(a) > 0.0)) {
                            errors.push(ValidationIssue::ConductorParam {
                                id: id.clone(),
                                field: "correlation flowArea",
                                rule: ParamRule::Positive,
                            });
                        }
                        for (key, value) in corr.params.iter().flatten() {
                            if !value.is_finite() {
                                errors.push(ValidationIssue::CorrelationNonFiniteParam {
                                    id: id.clone(),
                                    key: key.clone(),
                                });
                            }
                        }
                    } else {
                        if conv_fluid_model == FluidModelKind::IncompCoolant {
                            // Dittus–Boelter needs only the single-phase
                            // μ, cp, k the INCOMP fits carry; the boiling
                            // and chilldown models need a saturation curve.
                            if corr.model != CorrelationModel::DittusBoelter {
                                errors.push(ValidationIssue::CorrelationNeedsSaturationCurve {
                                    id: id.clone(),
                                    model:
                                        crate::validate::external_transport::correlation_model_name(
                                            corr.model,
                                        ),
                                });
                            }
                        } else if conv_fluid_model != FluidModelKind::RealFluid {
                            errors.push(ValidationIssue::CorrelationNeedsRealFluid {
                                id: id.clone(),
                            });
                        }
                        if corr.diameter.as_ref().is_none_or(|d| pos(d) <= 0.0) {
                            errors.push(ValidationIssue::ConductorParam {
                                id: id.clone(),
                                field: "correlation diameter",
                                rule: ParamRule::Positive,
                            });
                        }
                        if corr.flow_area.as_ref().is_some_and(|a| pos(a) <= 0.0) {
                            errors.push(ValidationIssue::ConductorParam {
                                id: id.clone(),
                                field: "correlation flowArea",
                                rule: ParamRule::Positive,
                            });
                        }
                        if corr.expression.is_some() {
                            errors.push(ValidationIssue::CorrelationExpressionNotCustom {
                                id: id.clone(),
                            });
                        }
                        if corr.params.is_some() {
                            errors.push(ValidationIssue::CorrelationParamsNotCustom {
                                id: id.clone(),
                            });
                        }
                    }
                    let axial = corr.axial_position.as_ref().map(pos);
                    let inlet_re = corr.inlet_liquid_reynolds.as_ref().map(pos);
                    if corr.model == CorrelationModel::DarrHartwig {
                        // The quench-front distance L = z − z_qf (SPEC §3.4)
                        // needs the conductor's axial coordinate — no
                        // defensible default exists.
                        if !axial.is_some_and(|z| z >= 0.0) {
                            errors
                                .push(ValidationIssue::DarrHartwigAxialPosition { id: id.clone() });
                        }
                        if inlet_re.is_some_and(|re| !(re > 0.0)) {
                            errors
                                .push(ValidationIssue::DarrHartwigInletReynolds { id: id.clone() });
                        }
                    }
                    if corr.model == CorrelationModel::TtWf {
                        // TT-WF: a 1-D network segment with an identifiable
                        // axial direction, a wall thermal mass, and a local
                        // P,h,G,Tw.  The wetted-fraction state advances once
                        // per ACCEPTED transient step, so the model is only
                        // defined in transient mode.
                        if !transient {
                            errors.push(ValidationIssue::TtWfNeedsTransient { id: id.clone() });
                        }
                        if !axial.is_some_and(|z| z >= 0.0) {
                            errors.push(ValidationIssue::TtWfAxialPosition { id: id.clone() });
                        }
                        if !corr.segment_length.as_ref().is_some_and(|l| pos(l) > 0.0) {
                            errors.push(ValidationIssue::TtWfSegmentLength { id: id.clone() });
                        }
                        if inlet_re.is_some_and(|re| !(re > 0.0)) {
                            errors.push(ValidationIssue::TtWfInletReynolds { id: id.clone() });
                        }
                        // Globally-fixed PHYSICAL parameters with
                        // pre-registered hard bounds (design §"Candidate
                        // Parameters").  Solver numerics (blend widths,
                        // smooth-min eps, quality floor) are NOT exposed.
                        if let Some(v) = corr.front_energy_factor.as_ref().map(pos)
                            && !(v.is_finite() && v >= 0.25 && v <= 4.0)
                        {
                            errors.push(ValidationIssue::TtWfFrontEnergyFactor {
                                id: id.clone(),
                                got: js_number_to_string(v),
                            });
                        }
                        if let Some(v) = corr.rewet_hysteresis_offset_k.as_ref().map(pos)
                            && !(v.is_finite() && v >= 0.0 && v <= 5.0)
                        {
                            errors.push(ValidationIssue::TtWfRewetHysteresisOffset {
                                id: id.clone(),
                                got: js_number_to_string(v),
                            });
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
                            errors.push(ValidationIssue::TtWfWallEndpoint { id: id.clone() });
                        }
                    }
                    // Fluid-front transport gate (docs/fluid-front-transport.md):
                    // the transported front fraction is a TT-WF-model state —
                    // the flag is meaningless on any other correlation model.
                    if corr.fluid_front.is_some() && corr.model != CorrelationModel::TtWf {
                        errors.push(ValidationIssue::FluidFrontNotTtWf { id: id.clone() });
                    }
                    if h.is_some_and(|h| h <= 0.0) {
                        errors.push(ValidationIssue::ConductorParam {
                            id: id.clone(),
                            field: "h (fallback floor)",
                            rule: ParamRule::PositiveIfProvided,
                        });
                    }
                } else if !h.is_some_and(|h| h > 0.0) {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "h",
                        rule: ParamRule::Positive,
                    });
                }
                if pos(area) <= 0.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "area",
                        rule: ParamRule::Positive,
                    });
                }
                let fluid_count = usize::from(from_fluid) + usize::from(to_fluid);
                if fluid_count != 1 {
                    errors.push(ValidationIssue::ConvectionFluidEndpoints { id: id.clone() });
                }
            }
            ConductorType::Radiation {
                emissivity,
                area,
                view_factor,
            } => {
                let e = pos(emissivity);
                if e <= 0.0 || e > 1.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "emissivity",
                        rule: ParamRule::UnitHalfOpen,
                    });
                }
                if pos(area) <= 0.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "area",
                        rule: ParamRule::Positive,
                    });
                }
                let vf = pos(view_factor);
                if vf <= 0.0 || vf > 1.0 {
                    errors.push(ValidationIssue::ConductorParam {
                        id: id.clone(),
                        field: "viewFactor",
                        rule: ParamRule::UnitHalfOpen,
                    });
                }
                if from_fluid || to_fluid {
                    errors.push(ValidationIssue::ConductorEndpointsNotSolid {
                        id: id.clone(),
                        kind: ConductorKind::Radiation,
                    });
                }
            }
            ConductorType::HeatPipe(hp) => {
                errors.extend(validate_heat_pipe(id, hp));
                if from_fluid || to_fluid {
                    errors.push(ValidationIssue::ConductorEndpointsNotSolid {
                        id: id.clone(),
                        kind: ConductorKind::HeatPipe,
                    });
                }
            }
            ConductorType::Thermoelectric(te) => {
                errors.extend(validate_thermoelectric(id, te, transient));
                if from_fluid || to_fluid {
                    errors.push(ValidationIssue::ConductorEndpointsNotSolid {
                        id: id.clone(),
                        kind: ConductorKind::Thermoelectric,
                    });
                }
            }
        }
    }

    errors
}

fn conductor_param(id: &ConductorId, field: &'static str, rule: ParamRule) -> ValidationIssue {
    ValidationIssue::ConductorParam {
        id: id.clone(),
        field,
        rule,
    }
}

fn validate_heat_pipe(id: &ConductorId, hp: &HeatPipeSpec) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    let required = hp.wick_type.required_fields();
    for (field, p) in hp.params() {
        let Some(p) = p else {
            if required.contains(&field) {
                errors.push(ValidationIssue::HeatPipeWickField {
                    id: id.clone(),
                    field,
                    wick: hp.wick_type.as_str(),
                });
            }
            continue;
        };
        let v = pos(p);
        let rule = match field {
            "adiabaticLength" => {
                (!(v.is_finite() && v >= 0.0)).then_some(ParamRule::NonNegativeFinite)
            }
            "tiltAngle" => (!(v >= -90.0 && v <= 90.0)).then_some(ParamRule::ElevationDegrees),
            "porosity" => (!(v > 0.0 && v < 1.0)).then_some(ParamRule::UnitOpen),
            _ => (!(v.is_finite() && v > 0.0)).then_some(ParamRule::PositiveFinite),
        };
        if let Some(rule) = rule {
            errors.push(conductor_param(id, field, rule));
        }
    }
    let r_vapor = 0.5 * pos(&hp.outer_diameter) - pos(&hp.wall_thickness) - pos(&hp.wick_thickness);
    if !(r_vapor > 0.0) {
        errors.push(ValidationIssue::HeatPipeNoVaporCore { id: id.clone() });
    }
    if hp.wick_type == HeatPipeWick::Screen
        && let (Some(n), Some(d)) = (&hp.mesh_number, &hp.wire_diameter)
        && !(WickModel::screen_porosity(pos(n), pos(d)) > 0.0 && pos(d) < 1.0 / pos(n))
    {
        errors.push(ValidationIssue::HeatPipeScreenGeometry { id: id.clone() });
    }
    errors
}

fn validate_thermoelectric(
    id: &ConductorId,
    te: &ThermoelectricSpec,
    transient: bool,
) -> Vec<ValidationIssue> {
    let mut errors = Vec::new();
    let lumped = [&te.seebeck, &te.resistance, &te.conductance];
    let ratings = [
        &te.imax,
        &te.vmax,
        &te.delta_tmax,
        &te.rated_hot_temperature,
    ];
    let lumped_complete = lumped.iter().all(|p| p.is_some());
    let ratings_complete = ratings.iter().all(|p| p.is_some());
    let any_lumped = lumped.iter().any(|p| p.is_some());
    let any_ratings = ratings.iter().any(|p| p.is_some());
    if !((lumped_complete && !any_ratings) || (ratings_complete && !any_lumped)) {
        errors.push(ValidationIssue::ThermoelectricParameterSet { id: id.clone() });
    }
    for (field, p) in te.params() {
        let Some(p) = p else { continue };
        let v = pos(p);
        let ok = if field == "current" {
            v.is_finite()
        } else {
            v.is_finite() && v > 0.0
        };
        if !ok {
            let rule = if field == "current" {
                ParamRule::Finite
            } else {
                ParamRule::PositiveFinite
            };
            errors.push(conductor_param(id, field, rule));
        }
    }
    if let (Some(dt), Some(th)) = (&te.delta_tmax, &te.rated_hot_temperature)
        && !(pos(dt) < pos(th))
    {
        errors.push(ValidationIssue::ThermoelectricRatings { id: id.clone() });
    }
    if let Some(schedule) = &te.current_schedule {
        if !transient {
            errors.push(ValidationIssue::ThermoelectricScheduleSteady { id: id.clone() });
        }
        let increasing = schedule.windows(2).all(|w| w[1][0] > w[0][0]);
        let finite = schedule
            .iter()
            .all(|p| p[0].is_finite() && p[1].is_finite());
        if schedule.len() < 2 || !increasing || !finite {
            errors.push(ValidationIssue::ThermoelectricScheduleOrder { id: id.clone() });
        }
    }
    errors
}
