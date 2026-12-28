//! Per-solve setup: build the immutable [`SolverContext`] from a network
//! config, create the initial [`StepState`], and expose the state to the
//! user-logic runtime.  Everything downstream of this module works with plain
//! numbers and pre-resolved models — no config parsing or parameter-binding
//! resolution happens on the solver hot path.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;

use super::types::{
    ConductorEntry, ConductorKind, FuelAirSource, JunctionClosure, MomentumClosure, SolverBranch,
    SolverContext, SolverError, SolverHeatExchanger, SolverJunctionEntry, SolverMixture,
    SolverNode, SolverResult, SolverSolidNode, StepState, TempRef,
};
use crate::capillary::CapillaryNetwork;
use crate::closure_params::{ResolvedClosureParams, resolve_closure_params};
use crate::combustion::model::create_combustion_model;
use crate::components::factory::build_branch_components;
use crate::components::{HeatExchanger, Pump, SharedFluid};
use crate::correlations::{
    CorrelationBranch, CorrelationConductor, CorrelationCtx, CorrelationNodeKind,
    CustomExpressionCache, DarrHartwigSharedState, TtWfSharedState, TtWfWall,
};
use crate::fluid_assignment::{
    FluidAssignment, FluidAssignmentMaps, create_fluid_assignment, resolved_fluid_name,
};
use crate::fluid_front::FluidFrontSharedState;
use crate::fluids::{
    FluidModelExt, IdealGasMixture, MassFractions, RealMixtureParams, build_real_mixture,
    create_fluid_model,
};
use crate::heat_pipe::HeatPipeModel;
use crate::logic_runtime::{LogicStateScope, StateRecord};
use crate::param_bindings::resolve_network_parameters_or_err;
use crate::phase_change::PhaseChangeModel;
use crate::schema::{
    BranchComponent as BranchSpec, BranchId, ConductionK, ConductorType, CorrelationModel,
    FluidModelKind, JunctionModelConfig, MomentumFluxScheme, NetworkConfig, NodeId, NodeKind,
    OptParamExt, ResolvedNetworkConfig, SolidKind, SolidPropertySpec,
};
use crate::solid_properties::{
    PiecewiseLinearProperty, ResolvedSolidProperty, SolidProperty, resolve_solid_property,
    resolve_solid_time_property,
};
use crate::thermoelectric::{ModuleProperties, ThermoelectricModel};
use crate::usercode::expression::{CompiledExpression, ExpressionError, compile_expression};
use crate::validate::validate_resolved_network_issues;

/// Resolve static parameter bindings (`resolveNetworkParametersOrThrow`).
pub fn resolve_config(config: &NetworkConfig, caller: &str) -> SolverResult<ResolvedNetworkConfig> {
    Ok(resolve_network_parameters_or_err(config, caller)?)
}

/// [`resolve_config`], then refuse a model that fails semantic validation,
/// for the public solve entry points.
///
/// The front ends validate before they solve; a library caller may not.  The
/// solver cannot detect every invalid model itself: some converge to a
/// non-physical state (issue #85: a `ceaTable` junction without
/// `settings.kineticEnergy` settles at 80.7 K).  The model is validated as
/// given, in its own `settings.mode`, which is what
/// [`validate_network`](crate::validate::validate_network) checks, so the
/// verdict is the same as the front ends'.  Validation is pure, so a valid
/// model solves bit-identically.
pub fn resolve_valid_config(
    config: &NetworkConfig,
    caller: &str,
) -> SolverResult<ResolvedNetworkConfig> {
    let resolved = resolve_config(config, caller)?;
    let issues = validate_resolved_network_issues(&resolved);
    if issues.is_empty() {
        Ok(resolved)
    } else {
        Err(SolverError::InvalidModel { issues })
    }
}

/// Build the immutable per-solve context.  Static parameter bindings are
/// resolved here as defense in depth — the context is built from the
/// resolved clone, so node volumes and component/conductor geometry are
/// plain numbers throughout the solver.
pub fn build_solver_context(input: &NetworkConfig) -> SolverResult<SolverContext> {
    let resolved = resolve_config(input, "buildSolverContext")?;
    build_solver_context_resolved(&resolved)
}

/// [`build_solver_context`] for an already-resolved config.
pub fn build_solver_context_resolved(
    resolved: &ResolvedNetworkConfig,
) -> SolverResult<SolverContext> {
    let config: &NetworkConfig = resolved;
    let fluid = create_fluid_model(
        config.fluid.model,
        config.fluid.preset,
        config.fluid.params.as_ref(),
    )?;
    let closure_params = resolve_closure_params(config.closure_params.as_ref());
    let is_real_fluid = any_real_fluid(config);
    let SpeciesSetup {
        has_species,
        species_names,
        mixture_fluid,
    } = build_species(config)?;

    let NodeTables {
        nodes,
        node_index,
        internal_nodes,
        boundary_nodes,
        internal_ids,
        boundary_ids,
    } = build_fluid_nodes(config);
    let n_int = internal_nodes.len();

    let (branches, branch_index) = build_branches(resolved, &closure_params, &node_index)?;
    let n_branch = branches.len();

    let AssignedFluids {
        has_named_fluids,
        fluid_assignment,
        node_fluid,
        branch_fluid,
        mixtures,
        node_mixture,
        node_fluid_key,
        mixture_y0,
    } = build_fluid_assignment(config, &fluid, &nodes, &branches)?;

    let junctions = build_junctions(config, &branch_index, &node_index)?;
    let heat_exchangers = build_heat_exchangers(&branches, &branch_index)?;
    let turbomachines: Vec<usize> = branches
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            matches!(
                b.closure,
                MomentumClosure::Turbine | MomentumClosure::Compressor
            )
        })
        .map(|(j, _)| j)
        .collect();
    let pumps: Vec<usize> = branches
        .iter()
        .enumerate()
        .filter(|(_, b)| b.component.as_any().is::<Pump>())
        .map(|(j, _)| j)
        .collect();
    let shafts =
        super::turbomachinery::build_shafts(config.shafts.as_ref(), &branch_index, &branches)?;

    let SolidTables {
        solid_nodes,
        solid_node_index,
        solid_ids,
        solid_unknowns,
        solid_index,
    } = build_solid_nodes(config);
    let n_solid = solid_ids.len();

    let conductors = build_conductors(config, &node_index, &solid_node_index)?;
    let corr_conductors: Vec<CorrelationConductor> = conductors
        .iter()
        .filter_map(|c| c.correlation_conductor.clone())
        .collect();
    let any_correlation = conductors.iter().any(|c| {
        matches!(
            c.kind,
            ConductorKind::Convection {
                has_correlation: true,
                ..
            }
        )
    });

    let dar_hartwig = build_dar_hartwig_state(config);
    let custom_expressions = compile_custom_expressions(config);
    let cp_scale = closure_params.solid_cp_scale;
    let (solid_cp_curves, solid_cp_time_curves) =
        build_solid_cp_curves(config, &solid_nodes, cp_scale)?;
    let tt_wf = build_tt_wf_state(
        config,
        &node_index,
        &solid_node_index,
        &solid_nodes,
        &solid_cp_curves,
        cp_scale,
    );
    let fluid_front = build_fluid_front(config, &internal_ids);

    let (incident_branches, convection_conductors) =
        build_incidence_tables(&node_index, &nodes, &branches, &conductors);

    let user_interfaces = config.interfaces.as_deref().unwrap_or(&[]);
    let (tanks, tank_interfaces) = super::tanks::build_tanks(
        config.tanks.as_deref().unwrap_or(&[]),
        &nodes,
        &node_index,
        &node_fluid,
        (&mixtures, &node_mixture, &node_fluid_key),
        &solid_node_index,
        &conductors,
        user_interfaces.len(),
    )?;
    let (interfaces, volume_laws) = super::interfaces::build_interfaces(
        user_interfaces,
        tank_interfaces,
        &nodes,
        &node_index,
        &node_fluid,
        &incident_branches,
    )?;

    let corr = build_correlation_ctx(
        &fluid,
        is_real_fluid,
        &nodes,
        &branches,
        &fluid_assignment,
        closure_params,
        CorrelationStepStates {
            dar_hartwig,
            tt_wf,
            fluid_front,
            custom_expressions,
        },
    );

    let mut ctx = SolverContext {
        fluid,
        fluid_assignment,
        node_fluid,
        branch_fluid,
        mixture_fluid,
        is_real_fluid,
        has_species,
        momentum_flux: config.settings.momentum_flux == Some(true),
        momentum_flux_scheme: config
            .settings
            .momentum_flux_scheme
            .unwrap_or(MomentumFluxScheme::Upwind),
        kinetic_energy: config.settings.kinetic_energy == Some(true),
        species_names,
        reactions: config.species.as_ref().and_then(|s| s.reactions.clone()),
        nodes,
        node_index,
        internal_nodes,
        boundary_nodes,
        internal_ids,
        boundary_ids,
        branches,
        branch_index,
        n_int,
        n_branch,
        incident_branches,
        convection_conductors,
        solid_nodes,
        solid_node_index,
        solid_ids,
        solid_unknowns,
        solid_index,
        conductors,
        n_solid,
        solid_cp_curves,
        solid_cp_time_curves,
        closure_params,
        last_good_cascade_tier: None,
        corr,
        any_correlation,
        corr_conductors,
        capillary: None,
        boundary_pressure_override: HashMap::new(),
        boundary_temperature_override: HashMap::new(),
        heat_input_override: HashMap::new(),
        junctions,
        heat_exchangers,
        turbomachines,
        pumps,
        shafts,
        has_named_fluids,
        interfaces,
        volume_laws,
        mixtures,
        node_mixture,
        node_fluid_key,
        mixture_y0,
        tanks,
    };
    for m in 0..ctx.mixtures.len() {
        ctx.mixtures[m].present = super::mixture::present_components(&ctx, m);
    }
    if !ctx.shafts.is_empty() {
        super::turbomachinery::apply_shaft_speeds(&mut ctx);
    }
    if config
        .branches
        .iter()
        .any(|b| matches!(b.component, BranchSpec::CapillaryChannel { .. }))
    {
        ctx.capillary = Some(CapillaryNetwork::new(config, &mut ctx.branches));
    }
    Ok(ctx)
}

/// "Any real fluid present": drives the GLOBAL numerics strategy (PTC,
/// trust region, retry cascade, convergence floors, the extended transient
/// system).  In a mixed-EOS network the conservative real-fluid strategy
/// wins, while property access and state publishing dispatch per node.
/// Keyed on the enthalpy-state capability of the spec kind, so an
/// `incompCoolant` (P–h unknowns, bounded fits, no dome) takes the same
/// P–h machinery as a HEOS fluid; for every other kind this is exactly
/// `model == realFluid`.
fn any_real_fluid(config: &NetworkConfig) -> bool {
    config.fluid.model.enthalpy_state()
        || config
            .fluids
            .iter()
            .flat_map(|f| f.values())
            .any(|s| s.model.enthalpy_state())
}

/// Species transport setup: the species names and, for an ideal-gas network
/// with species, the mixture model.
struct SpeciesSetup {
    has_species: bool,
    species_names: Vec<String>,
    mixture_fluid: Option<IdealGasMixture>,
}

/// Species names and, for an ideal-gas network, the mixture model.
fn build_species(config: &NetworkConfig) -> SolverResult<SpeciesSetup> {
    // A network "has species" only when the declaration lists at least one.
    let species = config.species.as_ref().filter(|s| !s.names.is_empty());
    let has_species = species.is_some();
    let species_names: Vec<String> = species.map(|s| s.names.clone()).unwrap_or_default();
    let mut mixture_fluid = None;
    if let Some(sp) = species
        && config.fluid.model == FluidModelKind::IdealGas
    {
        let names: Vec<&str> = sp.names.iter().map(String::as_str).collect();
        mixture_fluid = Some(IdealGasMixture::new(
            &names,
            &sp.molecular_weights,
            sp.cp.as_deref(),
            sp.formation_enthalpy.as_deref(),
            sp.viscosity.as_deref(),
        )?);
    }
    Ok(SpeciesSetup {
        has_species,
        species_names,
        mixture_fluid,
    })
}

/// The fluid nodes and their index tables.
struct NodeTables {
    nodes: Vec<SolverNode>,
    node_index: HashMap<NodeId, usize>,
    internal_nodes: Vec<usize>,
    boundary_nodes: Vec<usize>,
    internal_ids: Vec<NodeId>,
    boundary_ids: Vec<NodeId>,
}

/// Index the fluid nodes (internal nodes get consecutive pressure columns in
/// config order).
fn build_fluid_nodes(config: &NetworkConfig) -> NodeTables {
    let mut nodes = Vec::with_capacity(config.nodes.len());
    let mut node_index = HashMap::new();
    let mut internal_nodes = Vec::new();
    let mut boundary_nodes = Vec::new();
    let mut internal_ids = Vec::new();
    let mut boundary_ids = Vec::new();
    for (i, node) in config.nodes.iter().enumerate() {
        node_index.insert(node.id.clone(), i);
        let internal = if node.node_type == NodeKind::Internal {
            internal_nodes.push(i);
            internal_ids.push(node.id.clone());
            Some(internal_nodes.len() - 1)
        } else {
            boundary_nodes.push(i);
            boundary_ids.push(node.id.clone());
            None
        };
        nodes.push(SolverNode {
            id: node.id.clone(),
            kind: node.node_type,
            internal,
            volume: node.volume.resolved().unwrap_or(0.0),
            pressure: node.pressure.resolved(),
            temperature: node.temperature.resolved(),
            quality: node.quality,
            heat_input: node.heat_input.resolved(),
            gas_cushion: node.gas_cushion.as_ref().map(|gc| {
                (
                    gc.initial_gas_volume.resolved(),
                    gc.polytropic_index.resolved(),
                )
            }),
            config: node.clone(),
        });
    }
    NodeTables {
        nodes,
        node_index,
        internal_nodes,
        boundary_nodes,
        internal_ids,
        boundary_ids,
    }
}

/// Branch component instantiation (+ user-component library compilation,
/// which lives in components::factory) and the branch index.
fn build_branches(
    resolved: &ResolvedNetworkConfig,
    closure_params: &ResolvedClosureParams,
    node_index: &HashMap<NodeId, usize>,
) -> SolverResult<(Vec<SolverBranch>, HashMap<BranchId, usize>)> {
    let built = build_branch_components(resolved, closure_params)?;
    let mut branches = Vec::with_capacity(built.len());
    let mut branch_index = HashMap::new();
    for (j, b) in built.into_iter().enumerate() {
        let from_idx = *node_index
            .get(&b.from)
            .ok_or_else(|| SolverError::UnknownBranchNode {
                branch: b.id.clone(),
                node: b.from.clone(),
            })?;
        let to_idx = *node_index
            .get(&b.to)
            .ok_or_else(|| SolverError::UnknownBranchNode {
                branch: b.id.clone(),
                node: b.to.clone(),
            })?;
        branch_index.insert(b.id.clone(), j);
        let closure = MomentumClosure::classify(b.component.as_ref());
        let pipe_inertia = if b.inertia == Some(true) {
            b.component.as_pipe().map(|p| (p.length, p.area))
        } else {
            None
        };
        branches.push(SolverBranch {
            id: b.id,
            from: b.from,
            to: b.to,
            from_idx,
            to_idx,
            component: b.component,
            inertia: b.inertia,
            closure,
            pipe_inertia,
            draw: b.draw,
        });
    }
    Ok((branches, branch_index))
}

/// The fluid of every node and branch.
struct AssignedFluids {
    has_named_fluids: bool,
    fluid_assignment: FluidAssignment<SharedFluid>,
    node_fluid: Vec<SharedFluid>,
    branch_fluid: Vec<SharedFluid>,
    mixtures: Vec<SolverMixture>,
    node_mixture: Vec<Option<usize>>,
    node_fluid_key: Vec<String>,
    mixture_y0: Vec<Option<Vec<f64>>>,
}

/// The initial mass fractions of a mixture node, in component order, and
/// the pressure \[Pa\] its `partialPressures` set (their sum).
/// `massFractions` are normalized to sum to 1, as the `species` path does;
/// a component left out is absent.
pub(crate) fn initial_composition(
    mix: &SolverMixture,
    node: &crate::schema::FluidNode,
) -> SolverResult<(Vec<f64>, Option<f64>)> {
    if let Some(pk) = &node.partial_pressures {
        let pk: Vec<f64> = mix
            .components
            .iter()
            .map(|c| pk.get(c).copied().unwrap_or(0.0))
            .collect();
        let t = node.temperature.resolved().unwrap_or(f64::NAN);
        let (_, y) = mix.mixture.from_partial_pressures(&pk, t)?;
        return Ok((y, Some(pk.iter().sum())));
    }
    let given = node.mass_fractions.as_ref();
    let mut y: Vec<f64> = mix
        .components
        .iter()
        .map(|c| given.and_then(|m| m.get(c)).copied().unwrap_or(0.0))
        .collect();
    let sum: f64 = y.iter().sum();
    if sum > 0.0 {
        for v in &mut y {
            *v /= sum;
        }
    }
    Ok((y, None))
}

/// Fluid assignment: single-fluid-backed when no named fluids are declared.
fn build_fluid_assignment(
    config: &NetworkConfig,
    fluid: &SharedFluid,
    nodes: &[SolverNode],
    branches: &[SolverBranch],
) -> SolverResult<AssignedFluids> {
    let mut named_models: HashMap<String, SharedFluid> = HashMap::new();
    let mut mixture_specs: Vec<SolverMixture> = Vec::new();
    if let Some(fluids) = &config.fluids {
        for (name, spec) in fluids {
            if spec.model == FluidModelKind::RealMixture {
                let mixture = build_real_mixture(spec, fluids)?;
                let components = RealMixtureParams::read(spec.params.as_ref())
                    .components()?
                    .to_vec();
                // The named entry stands for the mixture in the lookup maps;
                // every node of it and every branch out of one gets the
                // adapter at the node's own composition below.
                let even = vec![1.0 / components.len() as f64; components.len()];
                named_models.insert(name.clone(), Arc::new(mixture.at_composition(&even)?));
                mixture_specs.push(SolverMixture {
                    name: name.clone(),
                    mixture,
                    present: (0..components.len()).collect(),
                    components,
                });
                continue;
            }
            named_models.insert(
                name.clone(),
                create_fluid_model(spec.model, spec.preset, spec.params.as_ref())?,
            );
        }
    }
    let mut node_fluid_names = HashMap::new();
    for node in &config.nodes {
        if let Some(f) = &node.fluid {
            node_fluid_names.insert(node.id.clone(), f.clone());
        }
    }
    let has_named_fluids = !named_models.is_empty() || !node_fluid_names.is_empty();
    let maps = if has_named_fluids {
        let mut branch_from = HashMap::new();
        for b in branches {
            branch_from.insert(b.id.clone(), b.from.clone());
        }
        Some(FluidAssignmentMaps {
            named: named_models,
            node_fluid: node_fluid_names,
            branch_from,
        })
    } else {
        None
    };
    let fluid_assignment = create_fluid_assignment(
        fluid.clone(),
        config.nodes.iter().map(|n| n.id.clone()),
        branches.iter().map(|b| b.id.clone()),
        maps,
    );
    let mut node_fluid: Vec<SharedFluid> = nodes
        .iter()
        .map(|n| {
            fluid_assignment
                .node(n.id.as_str())
                .cloned()
                .map_err(SolverError::from)
        })
        .collect::<SolverResult<_>>()?;
    let mut branch_fluid: Vec<SharedFluid> = branches
        .iter()
        .map(|b| {
            fluid_assignment
                .branch(b.id.as_str())
                .cloned()
                .map_err(SolverError::from)
        })
        .collect::<SolverResult<_>>()?;
    let node_fluid_key: Vec<String> = nodes
        .iter()
        .map(|n| resolved_fluid_name(&n.config).unwrap_or("").to_string())
        .collect();
    // Only the mixtures some node holds take part in the solve.
    let mut mixtures: Vec<SolverMixture> = Vec::new();
    let mut node_mixture = vec![None; nodes.len()];
    let mut mixture_y0 = vec![None; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        let Some(spec_idx) = mixture_specs
            .iter()
            .position(|m| m.name == node_fluid_key[i])
        else {
            continue;
        };
        let m = match mixtures.iter().position(|m| m.name == node_fluid_key[i]) {
            Some(m) => m,
            None => {
                mixtures.push(mixture_specs[spec_idx].clone());
                mixtures.len() - 1
            }
        };
        node_mixture[i] = Some(m);
        let (y, _) = initial_composition(&mixtures[m], &n.config)?;
        node_fluid[i] = Arc::new(mixtures[m].mixture.at_composition(&y)?);
        mixture_y0[i] = Some(y);
    }
    for (j, b) in branches.iter().enumerate() {
        if node_mixture[b.from_idx].is_some() {
            branch_fluid[j] = node_fluid[b.from_idx].clone();
        }
    }
    Ok(AssignedFluids {
        has_named_fluids,
        fluid_assignment,
        node_fluid,
        branch_fluid,
        mixtures,
        node_mixture,
        node_fluid_key,
        mixture_y0,
    })
}

/// Reacting junctions: inlet roles, model and product fluid.
fn build_junctions(
    config: &NetworkConfig,
    branch_index: &HashMap<BranchId, usize>,
    node_index: &HashMap<NodeId, usize>,
) -> SolverResult<Vec<SolverJunctionEntry>> {
    let mut junctions = Vec::new();
    for jn in config.junctions.iter().flatten() {
        let mut role_branches: IndexMap<String, Vec<usize>> = IndexMap::new();
        let mut inlet_branch_idx = HashSet::new();
        for inlet in &jn.inlets {
            let idx = *branch_index.get(&inlet.branch).ok_or_else(|| {
                SolverError::JunctionMissingBranch {
                    junction: jn.id.clone(),
                    branch: inlet.branch.clone(),
                }
            })?;
            inlet_branch_idx.insert(idx);
            role_branches
                .entry(inlet.role.clone())
                .or_default()
                .push(idx);
        }
        let closure = match &jn.model {
            JunctionModelConfig::CeaTable { efficiency, .. } => JunctionClosure::Thermochemistry {
                model: create_combustion_model(&jn.model)
                    .expect("ceaTable has a thermochemistry model"),
                efficiency: efficiency.unwrap_or(1.0),
            },
            JunctionModelConfig::FuelAir {
                fuel_flow,
                lower_heating_value,
                efficiency,
                fuel_enthalpy,
            } => JunctionClosure::FuelAir(FuelAirSource {
                fuel_flow: fuel_flow.resolved(),
                lower_heating_value: *lower_heating_value,
                efficiency: efficiency.unwrap_or(1.0),
                fuel_enthalpy: fuel_enthalpy.unwrap_or(0.0),
            }),
        };
        let node_idx =
            *node_index
                .get(&jn.node)
                .ok_or_else(|| SolverError::UnknownJunctionNode {
                    junction: jn.id.clone(),
                    node: jn.node.clone(),
                })?;
        junctions.push(SolverJunctionEntry {
            id: jn.id.clone(),
            node_id: jn.node.clone(),
            node_idx,
            role_branches,
            inlet_branch_idx,
            closure,
            product_fluid_name: jn.product_fluid.clone(),
        });
    }
    Ok(junctions)
}

/// The solid nodes and their index tables.
struct SolidTables {
    solid_nodes: Vec<SolverSolidNode>,
    solid_node_index: HashMap<NodeId, usize>,
    solid_ids: Vec<NodeId>,
    solid_unknowns: Vec<usize>,
    solid_index: Vec<Option<usize>>,
}

/// Thermal context: the solid nodes (ambient ones carry no unknown).
fn build_solid_nodes(config: &NetworkConfig) -> SolidTables {
    let mut solid_nodes = Vec::new();
    let mut solid_node_index = HashMap::new();
    let mut solid_ids = Vec::new();
    let mut solid_unknowns = Vec::new();
    let mut solid_index = Vec::new();
    for (k, s) in config.solid_nodes.iter().flatten().enumerate() {
        solid_node_index.insert(s.id.clone(), k);
        let ambient = s.solid_type == SolidKind::Ambient;
        if ambient {
            solid_index.push(None);
        } else {
            solid_index.push(Some(solid_ids.len()));
            solid_ids.push(s.id.clone());
            solid_unknowns.push(k);
        }
        solid_nodes.push(SolverSolidNode {
            id: s.id.clone(),
            ambient,
            mass: s.mass.resolved(),
            cp_const: match &s.cp {
                Some(SolidPropertySpec::Constant(v)) => Some(*v),
                _ => None,
            },
            heat_input: s.heat_input.resolved(),
            phase_change: s.phase_change.as_ref().map(|pc| PhaseChangeModel {
                melting_temperature: pc.melting_temperature.resolved(),
                latent_heat: pc.latent_heat.resolved(),
                melting_range: pc.melting_range.resolved(),
            }),
            config: s.clone(),
        });
    }
    SolidTables {
        solid_nodes,
        solid_node_index,
        solid_ids,
        solid_unknowns,
        solid_index,
    }
}

/// Conductors with their resolved geometry, T-dependent / time-dependent k
/// curves and correlation records.
fn build_conductors(
    config: &NetworkConfig,
    node_index: &HashMap<NodeId, usize>,
    solid_node_index: &HashMap<NodeId, usize>,
) -> SolverResult<Vec<ConductorEntry>> {
    let temp_ref = |id: &NodeId| -> TempRef {
        if let Some(&k) = solid_node_index.get(id) {
            TempRef::Solid(k)
        } else if let Some(&i) = node_index.get(id) {
            TempRef::Fluid(i)
        } else {
            TempRef::Missing
        }
    };

    let mut conductors = Vec::new();
    for c in config.conductors.iter().flatten() {
        let mut k_curve = None;
        let mut k_time_curve = None;
        let kind = match &c.spec {
            ConductorType::Conduction { k, area, length } => {
                let kc = match k {
                    ConductionK::Property(SolidPropertySpec::Constant(v)) => Some(*v),
                    ConductionK::Formula { expr } => {
                        return Err(SolverError::UnresolvedFormula { expr: expr.clone() });
                    }
                    ConductionK::Property(spec) => {
                        // `{ timeTable }` resolves to a TIME-domain curve
                        // (transient only — validation rejects it for
                        // steady); the other shapes resolve to T-domain
                        // curves via the shared resolver.
                        let owner = format!("conductor {}", c.id);
                        if let Some(kt) =
                            resolve_solid_time_property(spec, SolidProperty::K, &owner)?
                        {
                            k_time_curve = Some(kt);
                        } else if let ResolvedSolidProperty::Curve(r) =
                            resolve_solid_property(spec, SolidProperty::K, &owner)?
                        {
                            k_curve = Some(r);
                        }
                        None
                    }
                };
                ConductorKind::Conduction {
                    k: kc,
                    area: area.resolved(),
                    length: length.resolved(),
                }
            }
            ConductorType::Convection {
                h,
                area,
                correlation,
            } => ConductorKind::Convection {
                h: h.resolved(),
                area: area.resolved(),
                has_correlation: correlation.is_some(),
            },
            ConductorType::Radiation {
                emissivity,
                area,
                view_factor,
            } => ConductorKind::Radiation {
                emissivity: emissivity.resolved(),
                area: area.resolved(),
                view_factor: view_factor.resolved(),
            },
            ConductorType::HeatPipe(spec) => ConductorKind::HeatPipe(Box::new(
                HeatPipeModel::from_spec(spec).map_err(|source| SolverError::HeatPipe {
                    conductor: c.id.clone(),
                    source,
                })?,
            )),
            ConductorType::Thermoelectric(spec) => {
                let props = match (
                    spec.seebeck.resolved(),
                    spec.resistance.resolved(),
                    spec.conductance.resolved(),
                ) {
                    (Some(seebeck), Some(resistance), Some(conductance)) => ModuleProperties {
                        seebeck,
                        resistance,
                        conductance,
                    },
                    // Validation requires one complete set.
                    _ => ModuleProperties::from_ratings(
                        spec.imax.resolved().unwrap_or(f64::NAN),
                        spec.vmax.resolved().unwrap_or(f64::NAN),
                        spec.delta_tmax.resolved().unwrap_or(f64::NAN),
                        spec.rated_hot_temperature.resolved().unwrap_or(f64::NAN),
                    ),
                };
                let current_schedule = match &spec.current_schedule {
                    Some(knots) => Some(PiecewiseLinearProperty::new(knots)?),
                    None => None,
                };
                ConductorKind::Thermoelectric(Box::new(ThermoelectricModel {
                    props,
                    current: spec.current.resolved(),
                    current_schedule,
                    count: spec.count.resolved().unwrap_or(1.0),
                }))
            }
        };
        conductors.push(ConductorEntry {
            id: c.id.clone(),
            from: c.from.clone(),
            to: c.to.clone(),
            from_ref: temp_ref(&c.from),
            to_ref: temp_ref(&c.to),
            kind,
            k_curve,
            k_time_curve,
            correlation_conductor: CorrelationConductor::from_resolved(c),
        });
    }
    Ok(conductors)
}

/// darrHartwig step-level state: immutable axial positions; the latch map
/// starts EMPTY and is updated only at step boundaries.
fn build_dar_hartwig_state(config: &NetworkConfig) -> DarrHartwigSharedState {
    let mut dar_hartwig = DarrHartwigSharedState::default();
    for c in config.conductors.iter().flatten() {
        if let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &c.spec
            && corr.model == CorrelationModel::DarrHartwig
        {
            dar_hartwig.axial_position.insert(
                c.id.to_string(),
                corr.axial_position.resolved().unwrap_or(0.0),
            );
        }
    }
    dar_hartwig
}

/// 'custom' convection correlations: compile the h expression ONCE per
/// context; conductors generated from one template share the same source,
/// so each distinct source is parsed once and the compiled form shared.
fn compile_custom_expressions(config: &NetworkConfig) -> Arc<CustomExpressionCache> {
    let custom_expressions = Arc::new(CustomExpressionCache::new());
    let mut compiled_by_source: HashMap<String, Arc<CompiledExpression>> = HashMap::new();
    for c in config.conductors.iter().flatten() {
        if let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &c.spec
            && corr.model == CorrelationModel::Custom
            && let Some(source) = &corr.expression
            && !source.trim().is_empty()
        {
            let compiled = match compiled_by_source.get(source) {
                Some(c) => Some(c.clone()),
                None => match compile_expression(source) {
                    Ok(c) => {
                        let c = Arc::new(c);
                        compiled_by_source.insert(source.clone(), c.clone());
                        Some(c)
                    }
                    // validated upstream; runtime falls back to the h floor
                    Err(_) => None,
                },
            };
            if let Some(compiled) = compiled {
                custom_expressions.insert(c.id.as_str(), compiled);
            }
        }
    }
    custom_expressions
}

/// Per solid node: its cp(T) curve, if any.
type SolidCpCurves = Vec<Option<PiecewiseLinearProperty>>;

/// The T-dependent and time-dependent cp curves of the solid nodes.
fn build_solid_cp_curves(
    config: &NetworkConfig,
    solid_nodes: &[SolverSolidNode],
    cp_scale: f64,
) -> SolverResult<(SolidCpCurves, SolidCpCurves)> {
    let scale_curve = |c: PiecewiseLinearProperty| -> SolverResult<PiecewiseLinearProperty> {
        if cp_scale == 1.0 {
            return Ok(c);
        }
        let knots: Vec<[f64; 2]> = c.knots().iter().map(|k| [k[0], k[1] * cp_scale]).collect();
        Ok(PiecewiseLinearProperty::new(&knots)?)
    };
    let mut solid_cp_curves = vec![None; solid_nodes.len()];
    let mut solid_cp_time_curves = vec![None; solid_nodes.len()];
    for (k, s) in config.solid_nodes.iter().flatten().enumerate() {
        if let Some(spec) = &s.cp
            && !matches!(spec, SolidPropertySpec::Constant(_))
        {
            let owner = format!("solid node {}", s.id);
            if let Some(cp_time) = resolve_solid_time_property(spec, SolidProperty::Cp, &owner)? {
                solid_cp_time_curves[k] = Some(scale_curve(cp_time)?);
                continue;
            }
            if let ResolvedSolidProperty::Curve(r) =
                resolve_solid_property(spec, SolidProperty::Cp, &owner)?
            {
                solid_cp_curves[k] = Some(scale_curve(r)?);
            }
        }
    }
    Ok((solid_cp_curves, solid_cp_time_curves))
}

/// ttWf accepted-step state: immutable axial positions + wall energy
/// contexts (m′_wall = m_wall/Δz; H_s(T) the exact enthalpy integral of the
/// resolved — possibly cpScale-scaled — cp curve, or cp·T for constant cp).
fn build_tt_wf_state(
    config: &NetworkConfig,
    node_index: &HashMap<NodeId, usize>,
    solid_node_index: &HashMap<NodeId, usize>,
    solid_nodes: &[SolverSolidNode],
    solid_cp_curves: &[Option<PiecewiseLinearProperty>],
    cp_scale: f64,
) -> TtWfSharedState {
    let mut tt_wf = TtWfSharedState::default();
    for c in config.conductors.iter().flatten() {
        if let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &c.spec
            && corr.model == CorrelationModel::TtWf
        {
            tt_wf.axial_position.insert(
                c.id.to_string(),
                corr.axial_position.resolved().unwrap_or(0.0),
            );
            let fluid_node_id = if node_index.contains_key(&c.from) {
                &c.from
            } else {
                &c.to
            };
            let wall_node_id = if fluid_node_id == &c.from {
                &c.to
            } else {
                &c.from
            };
            let s_idx = solid_node_index.get(wall_node_id).copied();
            let dz = corr.segment_length.resolved();
            let m = s_idx.and_then(|k| solid_nodes[k].mass).unwrap_or(0.0);
            if let (Some(k), Some(dz)) = (s_idx, dz)
                && dz > 0.0
                && m > 0.0
            {
                if let Some(cp_curve) = solid_cp_curves[k].clone() {
                    tt_wf.wall.insert(
                        c.id.to_string(),
                        TtWfWall::new(m / dz, move |t| cp_curve.integral(t)),
                    );
                } else {
                    let cp_base = solid_nodes[k].cp_const.unwrap_or(0.0);
                    let cp = if cp_scale == 1.0 {
                        cp_base
                    } else {
                        cp_base * cp_scale
                    };
                    if cp > 0.0 {
                        tt_wf
                            .wall
                            .insert(c.id.to_string(), TtWfWall::new(m / dz, move |t| cp * t));
                    }
                }
            }
        }
    }
    tt_wf
}

/// Fluid-front transport state: allocated ONLY when at least one ttWf
/// conductor opts in via correlation.fluidFront.
fn build_fluid_front(
    config: &NetworkConfig,
    internal_ids: &[NodeId],
) -> Option<FluidFrontSharedState> {
    let front_enabled = config.conductors.iter().flatten().any(|c| {
        matches!(&c.spec, ConductorType::Convection { correlation: Some(corr), .. }
            if corr.model == CorrelationModel::TtWf && corr.fluid_front == Some(true))
    });
    if front_enabled {
        let mut boundary = IndexMap::new();
        for node in &config.nodes {
            if node.node_type == NodeKind::Boundary
                && let Some(v) = node.fluid_front_inlet
            {
                boundary.insert(node.id.to_string(), v);
            }
        }
        Some(FluidFrontSharedState {
            a: IndexMap::new(),
            boundary,
            node_ids: internal_ids.iter().map(NodeId::to_string).collect(),
            prev_mass: IndexMap::new(),
        })
    } else {
        None
    }
}

/// Static incidence tables.  Branch order within each list is the contract
/// that keeps the replaced scans' summation order intact.
fn build_incidence_tables(
    node_index: &HashMap<NodeId, usize>,
    nodes: &[SolverNode],
    branches: &[SolverBranch],
    conductors: &[ConductorEntry],
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let mut incident_branches = vec![Vec::new(); nodes.len()];
    for (j, b) in branches.iter().enumerate() {
        incident_branches[b.from_idx].push(j);
        if b.to_idx != b.from_idx {
            incident_branches[b.to_idx].push(j);
        }
    }
    let mut convection_conductors = vec![Vec::new(); nodes.len()];
    for (k, cond) in conductors.iter().enumerate() {
        if !cond.is_convection() {
            continue;
        }
        let mut ends = vec![&cond.from];
        if cond.to != cond.from {
            ends.push(&cond.to);
        }
        for id in ends {
            if let Some(&i) = node_index.get(id) {
                convection_conductors[i].push(k);
            }
        }
    }
    (incident_branches, convection_conductors)
}

/// The step-level states of the correlation layer.
struct CorrelationStepStates {
    dar_hartwig: DarrHartwigSharedState,
    tt_wf: TtWfSharedState,
    fluid_front: Option<FluidFrontSharedState>,
    custom_expressions: Arc<CustomExpressionCache>,
}

/// The correlation layer's context (owned; carries the step-level states).
fn build_correlation_ctx(
    fluid: &SharedFluid,
    is_real_fluid: bool,
    nodes: &[SolverNode],
    branches: &[SolverBranch],
    fluid_assignment: &FluidAssignment<SharedFluid>,
    closure_params: ResolvedClosureParams,
    states: CorrelationStepStates,
) -> CorrelationCtx {
    let CorrelationStepStates {
        dar_hartwig,
        tt_wf,
        fluid_front,
        custom_expressions,
    } = states;
    let mut corr = CorrelationCtx::new(
        fluid.clone(),
        is_real_fluid,
        branches
            .iter()
            .map(|b| CorrelationBranch::new(b.id.as_str(), b.from.as_str(), b.to.as_str()))
            .collect(),
        nodes.iter().map(|n| {
            (
                n.id.to_string(),
                if n.kind == NodeKind::Internal {
                    CorrelationNodeKind::Internal
                } else {
                    CorrelationNodeKind::Boundary
                },
            )
        }),
    );
    corr.fluid_assignment = Some(Arc::new(fluid_assignment.clone()));
    corr.closure_params = Some(closure_params);
    corr.dar_hartwig = if dar_hartwig.axial_position.is_empty() {
        None
    } else {
        Some(dar_hartwig)
    };
    corr.tt_wf = if tt_wf.axial_position.is_empty() {
        None
    } else {
        Some(tt_wf)
    };
    corr.fluid_front = fluid_front;
    corr.custom_expressions = if custom_expressions.is_empty() {
        None
    } else {
        Some(custom_expressions)
    };
    corr
}

/// Heat exchangers by branch index.  The validator guarantees that each
/// `otherBranch` exists; an unresolvable one here is an invariant violation
/// of an unvalidated config and is reported rather than ignored.
fn build_heat_exchangers(
    branches: &[SolverBranch],
    branch_index: &HashMap<BranchId, usize>,
) -> SolverResult<Vec<SolverHeatExchanger>> {
    let mut out = Vec::new();
    for (j, b) in branches.iter().enumerate() {
        let Some(hx) = b.component.as_any().downcast_ref::<HeatExchanger>() else {
            continue;
        };
        let other = *branch_index
            .get(&hx.spec.other_branch)
            .ok_or(SolverError::Invariant(
                "heat exchanger otherBranch does not resolve to a branch",
            ))?;
        out.push(SolverHeatExchanger { branch: j, other });
    }
    Ok(out)
}

/// Initial state from the config (`createInitialState`).
pub fn create_initial_state(
    ctx: &SolverContext,
    config: &NetworkConfig,
) -> SolverResult<StepState> {
    let n = config.nodes.len();
    let use_h = ctx.is_real_fluid || ctx.coupled_energy();
    let mut node_p = vec![0.0; n];
    let mut node_t = vec![0.0; n];
    let mut node_rho = vec![0.0; n];
    let mut node_mu = vec![0.0; n];
    let mut node_h = vec![0.0; n];
    let mut node_quality = vec![None; n];
    let mut node_phase = vec![None; n];
    let mut node_y: Vec<Option<Arc<MassFractions>>> = vec![None; n];
    for (i, node) in config.nodes.iter().enumerate() {
        let mut p = node.pressure.resolved().unwrap_or(1e5);
        if let Some(m) = ctx.node_mixture[i] {
            let (y, p_sum) = initial_composition(&ctx.mixtures[m], node)?;
            if let Some(p_sum) = p_sum {
                p = p_sum;
            }
            node_y[i] = Some(ctx.mixture_record(m, &y));
        }
        let fluid = &ctx.node_fluid[i];
        if fluid.capabilities().enthalpy_state {
            let (h, t, ph);
            if let Some(q) = node.quality {
                h = fluid.enthalpy_pq(p, q)?;
                ph = fluid.state_ph(p, h)?;
                t = ph.t;
            } else {
                t = node.temperature.resolved().unwrap_or(300.0);
                h = fluid.enthalpy_pt(p, t)?;
                ph = fluid.state_ph(p, h)?;
            }
            node_p[i] = p;
            node_t[i] = t;
            node_rho[i] = ph.rho;
            node_mu[i] = ph.mu;
            node_h[i] = h;
            node_quality[i] = ph.quality;
            node_phase[i] = Some(ph.phase);
        } else {
            let t = node.temperature.resolved().unwrap_or(300.0);
            node_p[i] = p;
            node_t[i] = t;
            if use_h {
                // Mixed-EOS network, OR any coupled-h system: that machinery
                // reads state.nodeH for EVERY node, so analytic nodes carry
                // h = h(P, T) too (exact — their enthalpy is a function of T
                // alone) with no quality/phase.  The FIRST transient step's
                // prevState is this very state, and the storage row reads
                // prevState.nodeH once the node has an energy column.
                node_h[i] = fluid.enthalpy_pt(p, t)?;
            }
            if ctx.has_species
                && let Some(mix) = &ctx.mixture_fluid
            {
                use crate::fluids::MixtureFluidModel;
                // A node without `massFractions` is the first species alone;
                // a map that leaves a species out gives it 0, the first
                // species included, so `{ "O2": 1 }` is pure O₂.
                let mut y = MassFractions::new();
                let mut sum = 0.0;
                for (k, sp) in ctx.species_names.iter().enumerate() {
                    let v = match &node.mass_fractions {
                        Some(m) => m.get(sp).copied().unwrap_or(0.0),
                        None if k == 0 => 1.0,
                        None => 0.0,
                    };
                    y.insert(sp.clone(), v);
                    sum += v;
                }
                if sum > 0.0 {
                    for v in y.values_mut() {
                        *v /= sum;
                    }
                } else if !ctx.species_names.is_empty() {
                    y.insert(ctx.species_names[0].clone(), 1.0);
                }
                node_rho[i] = mix.density_mix(p, t, &y);
                node_mu[i] = mix.viscosity_mix(p, t, &y);
                node_y[i] = Some(Arc::new(y));
            } else {
                let pt = fluid.state_pt(p, t)?;
                node_rho[i] = pt.rho;
                node_mu[i] = pt.mu;
            }
        }
    }
    let mdots = config
        .branches
        .iter()
        .enumerate()
        .map(|(j, b)| {
            b.initial_mdot
                .or_else(|| {
                    ctx.branches
                        .get(j)
                        .and_then(|sb| sb.component.default_initial_mdot())
                })
                .unwrap_or(0.1)
        })
        .collect();
    let solid_t = config
        .solid_nodes
        .iter()
        .flatten()
        .map(|s| s.temperature.resolved())
        .collect();
    let mut state = StepState {
        node_p,
        node_t,
        node_rho,
        node_mu,
        node_h: use_h.then_some(node_h),
        node_quality: use_h.then_some(node_quality),
        node_phase: use_h.then_some(node_phase),
        node_y,
        mdots,
        solid_t,
        iface_x: ctx.interfaces.iter().map(|k| k.x0).collect(),
        iface_v: ctx.interfaces.iter().map(|k| k.v0).collect(),
        tank_flows: vec![[0.0; super::dof_map::TANK_FLOWS]; ctx.tanks.len()],
        tank_surface_gas_p: Vec::new(),
    };
    state.tank_surface_gas_p = ctx
        .tanks
        .iter()
        .map(|tank| initial_surface_pressure(ctx, &state, tank))
        .collect::<SolverResult<_>>()?;
    for k in 0..ctx.tanks.len() {
        if ctx.tanks[k].gas.is_some() {
            let seed = state.tank_surface_gas_p[k];
            state.tank_surface_gas_p[k] =
                super::tanks::solve_surface_gas_pressure(ctx, &state, k, seed);
        }
    }
    Ok(state)
}

/// The seed of the initial partial pressure of the gas at the surface of a
/// tank with a gas \[Pa\] (`tanks::solve_surface_gas_pressure`): the rest
/// of the ullage pressure over the saturation pressure at the initial
/// liquid temperature, the surface the liquid alone would set, held at or
/// above zero.  NaN for a tank of one fluid.
fn initial_surface_pressure(
    ctx: &SolverContext,
    state: &StepState,
    tank: &super::tanks::SolverTank,
) -> SolverResult<f64> {
    if tank.gas.is_none() {
        return Ok(f64::NAN);
    }
    let (l, u) = (tank.liquid, tank.ullage);
    let p_sat = ctx.node_fluid[l].saturation_pressure(state.node_t[l])?;
    Ok(crate::js_compat::js_max(state.node_p[u] - p_sat, 0.0))
}

/// The node/branch/solid state accessors for the user-logic runtime over ONE
/// state (`buildLogicScope`).  The scope holds a snapshot of the state: the
/// runtime evaluates synchronously, so the snapshot equals the live state.
/// Unknown ids fail with an `evaluate` error.
pub fn build_logic_scope(ctx: &SolverContext, state: &StepState) -> Arc<dyn LogicStateScope> {
    Arc::new(LogicScope {
        node_index: ctx.node_index.clone(),
        branch_index: ctx.branch_index.clone(),
        solid_index: ctx.solid_node_index.clone(),
        state: state.clone(),
    })
}

struct LogicScope {
    node_index: HashMap<NodeId, usize>,
    branch_index: HashMap<BranchId, usize>,
    solid_index: HashMap<NodeId, usize>,
    state: StepState,
}

impl LogicStateScope for LogicScope {
    fn node(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        let Some(&i) = self.node_index.get(id) else {
            return Err(ExpressionError::evaluate(format!("Unknown node \"{id}\"")));
        };
        let mut rec = StateRecord::new();
        rec.insert("P".into(), self.state.node_p[i]);
        rec.insert("T".into(), self.state.node_t[i]);
        rec.insert("rho".into(), self.state.node_rho[i]);
        if let Some(h) = self.state.h(i) {
            rec.insert("h".into(), h);
        }
        if let Some(q) = self.state.quality(i) {
            rec.insert("quality".into(), q);
        }
        Ok(rec)
    }

    fn branch(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        let Some(&j) = self.branch_index.get(id) else {
            return Err(ExpressionError::evaluate(format!(
                "Unknown branch \"{id}\""
            )));
        };
        let mut rec = StateRecord::new();
        rec.insert("mdot".into(), self.state.mdots[j]);
        Ok(rec)
    }

    fn solid(&self, id: &str) -> Result<StateRecord, ExpressionError> {
        let Some(&k) = self.solid_index.get(id) else {
            return Err(ExpressionError::evaluate(format!(
                "Unknown solid node \"{id}\""
            )));
        };
        let mut rec = StateRecord::new();
        rec.insert("T".into(), self.state.solid_t[k]);
        Ok(rec)
    }
}
