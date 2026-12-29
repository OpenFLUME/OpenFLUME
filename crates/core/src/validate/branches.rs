//! Branch (fluid-network edge) validation: id uniqueness, endpoint
//! reference/type checks (via `topology`), same-fluid coupling, and
//! per-component-type parameter ranges (one match arm per component type).

use std::collections::{HashMap, HashSet};

use super::capillary::capillary_channel_param_errors;
use super::issue::{ComponentProblem, EntityKind, ParamRule, ValidationIssue};
use super::junctions::junction_inlet_branch_nodes;
use super::times_non_decreasing;
use crate::components::heat_exchanger::MAX_SEGMENTS;
use crate::fluid_assignment::{
    fluids_may_join, mixture_components, resolve_fluid_spec, resolved_fluid_name,
};
use crate::schema::BranchId;
use crate::schema::{
    BranchComponent, ComponentKind, DrawEnd, FluidModelKind, FluidNode, NodeKind, Param,
    ResistanceK, ResolvedNetworkConfig, TurbineFlowModel,
};
use crate::topology::{TopologyModel, is_fluid_node};

pub struct BranchValidation {
    pub errors: Vec<ValidationIssue>,
    pub branch_ids: HashSet<BranchId>,
}

/// `key || "default"` of the same-fluid message.
fn shown(key: &str) -> &str {
    if key.is_empty() { "default" } else { key }
}

/// Collects the issues of one branch's component, stamping each with its
/// component kind and branch id.
struct ComponentSink<'a> {
    errors: &'a mut Vec<ValidationIssue>,
    kind: ComponentKind,
    id: &'a BranchId,
}

impl ComponentSink<'_> {
    fn problem(&mut self, problem: ComponentProblem) {
        self.errors.push(ValidationIssue::Component {
            kind: self.kind,
            id: self.id.clone(),
            problem,
        });
    }

    fn issue(&mut self, issue: ValidationIssue) {
        self.errors.push(issue);
    }
}

fn pos(p: &Param) -> f64 {
    p.resolved()
}

fn strictly_increasing(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite()) && v.windows(2).all(|w| w[1] > w[0])
}

/// Shape and value checks shared by both map kinds.
fn map_table_errors(
    out: &mut Vec<String>,
    speeds: &[f64],
    cols: &[f64],
    cols_name: &str,
    tables: &[(&str, &[Vec<f64>])],
    scales: &[(&str, Option<f64>)],
) {
    if speeds.is_empty() || !strictly_increasing(speeds) || !speeds.iter().all(|s| *s > 0.0) {
        out.push("speeds must be positive and strictly increasing".into());
    }
    if cols.len() < 2 || !strictly_increasing(cols) {
        out.push(format!(
            "{cols_name} must have at least 2 strictly increasing values"
        ));
    }
    for (name, table) in tables {
        if table.len() != speeds.len() || table.iter().any(|row| row.len() != cols.len()) {
            out.push(format!(
                "{name} must have one row per speed and one value per {cols_name} entry"
            ));
        } else if table.iter().flatten().any(|v| !v.is_finite()) {
            out.push(format!("{name} values must be finite"));
        }
    }
    for (name, v) in scales {
        if v.is_some_and(|v| !(v.is_finite() && v > 0.0)) {
            out.push(format!("{name} must be a positive finite number"));
        }
    }
}

fn efficiency_ok(table: &[Vec<f64>]) -> bool {
    table.iter().flatten().all(|e| *e > 0.0 && *e <= 1.0)
}

/// Problems of a compressor map, as `map …` detail texts.
pub fn compressor_map_errors(m: &crate::schema::CompressorMap) -> Vec<String> {
    let mut out = Vec::new();
    map_table_errors(
        &mut out,
        &m.speeds,
        &m.betas,
        "betas",
        &[
            ("flow", &m.flow),
            ("pressureRatio", &m.pressure_ratio),
            ("efficiency", &m.efficiency),
        ],
        &[
            ("speedScale", m.speed_scale),
            ("flowScale", m.flow_scale),
            ("pressureRatioScale", m.pressure_ratio_scale),
            ("efficiencyScale", m.efficiency_scale),
            ("referenceTemperature", m.reference_temperature),
            ("referencePressure", m.reference_pressure),
        ],
    );
    if out.is_empty() {
        if m.pressure_ratio
            .iter()
            .any(|row| row.windows(2).any(|w| w[1] >= w[0]))
        {
            out.push(
                "pressureRatio must fall strictly along each speed line (increasing beta)".into(),
            );
        }
        if m.flow.iter().flatten().any(|w| *w < 0.0) {
            out.push("flow values must be non-negative".into());
        }
        if !efficiency_ok(&m.efficiency) {
            out.push("efficiency values must be in (0,1]".into());
        }
    }
    out
}

/// Problems of a turbine map, as `map …` detail texts.
pub fn turbine_map_errors(m: &crate::schema::TurbineMap) -> Vec<String> {
    let mut out = Vec::new();
    map_table_errors(
        &mut out,
        &m.speeds,
        &m.pressure_ratios,
        "pressureRatios",
        &[("flow", &m.flow), ("efficiency", &m.efficiency)],
        &[
            ("speedScale", m.speed_scale),
            ("flowScale", m.flow_scale),
            ("pressureRatioScale", m.pressure_ratio_scale),
            ("efficiencyScale", m.efficiency_scale),
            ("referenceTemperature", m.reference_temperature),
            ("referencePressure", m.reference_pressure),
        ],
    );
    if out.is_empty() {
        if m.pressure_ratios[0] <= 1.0 {
            out.push("pressureRatios must exceed 1".into());
        }
        if m.flow.iter().flatten().any(|w| *w <= 0.0) {
            out.push("flow values must be positive".into());
        }
        if !efficiency_ok(&m.efficiency) {
            out.push("efficiency values must be in (0,1]".into());
        }
    }
    out
}

pub fn validate_branches(
    config: &ResolvedNetworkConfig,
    topology: &TopologyModel,
) -> BranchValidation {
    let mut errors: Vec<ValidationIssue> = Vec::new();
    if config.branches.is_empty() && config.interfaces.as_ref().is_none_or(Vec::is_empty) {
        errors.push(ValidationIssue::NoBranches);
    }

    // Reacting-junction inlet branches (branch id → junction node id) are the
    // ONE exception to the same-fluid rule below: a reactant stream may end at
    // an unlike-fluid junction node (`junctions` checks the rest).
    let junction_inlets = junction_inlet_branch_nodes(config);

    // `nodes.find(...)`: the FIRST node with the id.
    let mut first_node: HashMap<&str, &FluidNode> = HashMap::new();
    for n in &config.nodes {
        first_node.entry(n.id.as_str()).or_insert(n);
    }

    // Heat exchangers: the other-stream branch each one claims, and the first
    // claimant of every claimed branch.
    let branch_by_id: HashMap<&str, &crate::schema::Branch> = config
        .branches
        .iter()
        .rev()
        .map(|b| (b.id.as_str(), b))
        .collect();
    let mut hx_claims: HashMap<&str, &BranchId> = HashMap::new();
    let has_species = config.species.as_ref().is_some_and(|s| !s.names.is_empty());

    let mut branch_ids: HashSet<BranchId> = HashSet::new();
    for branch in &config.branches {
        let id = &branch.id;
        if branch_ids.contains(id) {
            errors.push(ValidationIssue::DuplicateId {
                entity: EntityKind::Branch,
                id: id.to_string(),
            });
        }
        branch_ids.insert(id.clone());

        if !is_fluid_node(topology, &branch.from) {
            errors.push(ValidationIssue::BranchMissingNode {
                branch: id.clone(),
                node: branch.from.clone(),
            });
        }
        if !is_fluid_node(topology, &branch.to) {
            errors.push(ValidationIssue::BranchMissingNode {
                branch: id.clone(),
                node: branch.to.clone(),
            });
        }
        if branch.from == branch.to {
            errors.push(ValidationIssue::BranchSelfLoop { id: id.clone() });
        }

        let from_node = first_node.get(branch.from.as_str()).copied();
        let to_node = first_node.get(branch.to.as_str()).copied();
        if let (Some(from_node), Some(to_node)) = (from_node, to_node) {
            let from_key = resolved_fluid_name(from_node).unwrap_or("");
            let to_key = resolved_fluid_name(to_node).unwrap_or("");
            let is_junction_inlet = junction_inlets.get(id.as_str()) == Some(&branch.to.as_str());
            let mixture_end = mixture_components(config, from_key).is_some()
                || mixture_components(config, to_key).is_some();
            if !fluids_may_join(config, from_key, to_key) && !is_junction_inlet {
                if mixture_end {
                    errors.push(ValidationIssue::MixtureBranchFluids {
                        id: id.clone(),
                        from: shown(from_key).to_string(),
                        to: shown(to_key).to_string(),
                    });
                } else {
                    errors.push(ValidationIssue::BranchFluidMismatch {
                        id: id.clone(),
                        from: shown(from_key).to_string(),
                        to: shown(to_key).to_string(),
                    });
                }
            }
        }
        let branch_fluid_model = match from_node {
            Some(n) => resolve_fluid_spec(config, n).model,
            None => config.fluid.model,
        };

        if let Some(m) = branch.initial_mdot
            && !m.is_finite()
        {
            errors.push(ValidationIssue::BranchInitialMdot { id: id.clone() });
        }

        let kind = branch.component.kind();
        let mut sink = ComponentSink {
            errors: &mut errors,
            kind,
            id,
        };
        let param = |field: &'static str, rule: ParamRule| ComponentProblem::Param { field, rule };
        match &branch.component {
            BranchComponent::Pipe {
                length,
                diameter,
                roughness,
                friction_factor,
                diameter_out,
                ..
            } => {
                if pos(length) <= 0.0 {
                    sink.problem(param("length", ParamRule::Positive));
                }
                if pos(diameter) <= 0.0 {
                    sink.problem(param("diameter", ParamRule::Positive));
                }
                if pos(roughness) < 0.0 {
                    sink.problem(param("roughness", ParamRule::NonNegative));
                }
                if let Some(f) = friction_factor
                    && (!f.is_finite() || *f < 0.0)
                {
                    sink.problem(param("frictionFactor", ParamRule::NonNegativeFinite));
                }
                if let Some(d) = diameter_out
                    && (!d.is_finite() || *d <= 0.0)
                {
                    sink.problem(param("diameterOut", ParamRule::PositiveFinite));
                }
            }
            BranchComponent::Orifice { area, cd } => {
                // The compressible/incompressible closure is picked
                // automatically from the branch's fluid model at solve time
                // (components::orifice, solver::kernel) — there is no
                // separate declared type to validate against a required
                // fluid model.
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
            }
            BranchComponent::CavitatingVenturi {
                throat_area, cd, ..
            } => {
                if pos(throat_area) <= 0.0 {
                    sink.problem(param("throatArea", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
                if !matches!(
                    branch_fluid_model,
                    FluidModelKind::RealFluid | FluidModelKind::RealMixture
                ) {
                    sink.problem(ComponentProblem::NeedsRealFluid);
                }
            }
            BranchComponent::Resistance { k, area } => {
                if pos(k) < 0.0 {
                    sink.problem(param("k", ParamRule::NonNegative));
                }
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
            }
            BranchComponent::Valve {
                area,
                cd,
                position,
                position_schedule,
                leakage,
            } => {
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
                let position = pos(position);
                if position < 0.0 || position > 1.0 {
                    sink.problem(param("position", ParamRule::UnitClosed));
                }
                if let Some(schedule) = position_schedule
                    && schedule.len() > 1
                {
                    if !times_non_decreasing(schedule) {
                        sink.problem(ComponentProblem::ScheduleTimes {
                            field: "positionSchedule",
                        });
                    }
                    if schedule.iter().any(|[_, p]| *p < 0.0 || *p > 1.0) {
                        sink.problem(ComponentProblem::ValvePositionScheduleValues);
                    }
                }
                if leakage
                    .as_ref()
                    .is_some_and(|l| !(pos(l) > 0.0 && pos(l) < 1.0))
                {
                    sink.problem(param("leakage", ParamRule::UnitOpen));
                }
            }
            BranchComponent::CheckValve { area, cd } => {
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
            }
            BranchComponent::DynamicCheckValve {
                area,
                cd,
                mass,
                spring_rate,
                preload,
                damping,
                stroke,
                disc_area,
                initial_position,
                leakage,
            } => {
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
                if disc_area.as_ref().is_some_and(|d| pos(d) <= 0.0) {
                    sink.problem(param("discArea", ParamRule::Positive));
                }
                if leakage
                    .as_ref()
                    .is_some_and(|l| !(pos(l) > 0.0 && pos(l) < 1.0))
                {
                    sink.problem(param("leakage", ParamRule::UnitOpen));
                }
                if !(pos(mass) > 0.0) {
                    sink.problem(param("mass", ParamRule::Positive));
                }
                if !(pos(spring_rate) > 0.0) {
                    sink.problem(param("springRate", ParamRule::Positive));
                }
                if pos(preload) < 0.0 {
                    sink.problem(param("preload", ParamRule::NonNegative));
                }
                if pos(damping) < 0.0 {
                    sink.problem(param("damping", ParamRule::NonNegative));
                }
                if !(pos(stroke) > 0.0) {
                    sink.problem(param("stroke", ParamRule::Positive));
                }
                if initial_position
                    .as_ref()
                    .is_some_and(|p| pos(p) < 0.0 || pos(p) > 1.0)
                {
                    sink.problem(param("initialPosition", ParamRule::UnitClosed));
                }
            }
            BranchComponent::ReliefValve {
                crack_pressure,
                full_open_pressure,
                area,
                cd,
            } => {
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if pos(cd) <= 0.0 {
                    sink.problem(param("cd", ParamRule::Positive));
                }
                if pos(crack_pressure) < 0.0 {
                    sink.problem(param("crackPressure", ParamRule::NonNegative));
                }
                if pos(full_open_pressure) <= pos(crack_pressure) {
                    sink.problem(ComponentProblem::FullOpenNotAboveCrack);
                }
            }
            BranchComponent::Pump {
                curve,
                rated_speed,
                speed,
                efficiency,
                locked_rotor_k,
                locked_rotor_area,
            } => {
                if let Some(k) = locked_rotor_k
                    && !(pos(k).is_finite() && pos(k) > 0.0)
                {
                    sink.problem(param("lockedRotorK", ParamRule::PositiveFinite));
                }
                if let Some(a) = locked_rotor_area
                    && !(pos(a).is_finite() && pos(a) > 0.0)
                {
                    sink.problem(param("lockedRotorArea", ParamRule::PositiveFinite));
                }
                let locked = locked_rotor_k.is_some() && locked_rotor_area.is_some();
                if (locked_rotor_k.is_some() || locked_rotor_area.is_some())
                    && !(locked && rated_speed.is_some())
                {
                    sink.problem(ComponentProblem::PumpLockedRotorIncomplete);
                }
                if speed.as_ref().is_some_and(|n| pos(n) == 0.0) && !locked {
                    sink.problem(ComponentProblem::PumpStoppedNeedsLockedRotor);
                }
                if efficiency
                    .as_ref()
                    .is_some_and(|e| !(pos(e) > 0.0 && pos(e) <= 1.0))
                {
                    sink.problem(param("efficiency", ParamRule::UnitHalfOpen));
                }
                if rated_speed
                    .as_ref()
                    .is_some_and(|n| !(pos(n).is_finite() && pos(n) > 0.0))
                {
                    sink.problem(param("ratedSpeed", ParamRule::PositiveFinite));
                }
                if let Some(n) = speed {
                    if !(pos(n).is_finite() && pos(n) >= 0.0) {
                        sink.problem(param("speed", ParamRule::NonNegativeFinite));
                    }
                    if rated_speed.is_none() {
                        sink.problem(ComponentProblem::PumpSpeedNeedsRatedSpeed);
                    }
                }
                if curve.is_empty() {
                    sink.problem(ComponentProblem::PumpCurveEmpty);
                } else {
                    if curve.windows(2).any(|w| w[1][1] > w[0][1]) {
                        sink.problem(ComponentProblem::PumpCurveRiseIncreases);
                    }
                    // Pump.interpolate assumes flow points sorted ascending
                    // (segment scan + end-slope extrapolation are both wrong
                    // on unsorted input).
                    if curve.windows(2).any(|w| w[1][0] <= w[0][0]) {
                        sink.problem(ComponentProblem::PumpCurveFlowNotIncreasing);
                    }
                }
            }
            BranchComponent::Bend {
                diameter,
                angle,
                r_over_d,
                roughness,
            } => {
                if pos(diameter) <= 0.0 {
                    sink.problem(param("diameter", ParamRule::Positive));
                }
                if *angle <= 0.0 || *angle > 180.0 {
                    sink.problem(param("angle", ParamRule::AngleDegrees));
                }
                if pos(r_over_d) < 0.0 {
                    sink.problem(param("rOverD", ParamRule::NonNegative));
                }
                if roughness.as_ref().is_some_and(|r| pos(r) < 0.0) {
                    sink.problem(param("roughness", ParamRule::NonNegative));
                }
            }
            BranchComponent::AreaChange { area_in, area_out } => {
                if pos(area_in) <= 0.0 {
                    sink.problem(param("areaIn", ParamRule::Positive));
                }
                if pos(area_out) <= 0.0 {
                    sink.problem(param("areaOut", ParamRule::Positive));
                }
            }
            BranchComponent::FlowSource {
                mass_flow_schedule, ..
            } => {
                if let Some(schedule) = mass_flow_schedule
                    && schedule.len() > 1
                    && !times_non_decreasing(schedule)
                {
                    sink.problem(ComponentProblem::ScheduleTimes {
                        field: "massFlowSchedule",
                    });
                }
            }
            BranchComponent::Regulator {
                set_pressure,
                max_cd_a,
            } => {
                if pos(max_cd_a) <= 0.0 {
                    sink.problem(param("maxCdA", ParamRule::Positive));
                }
                if pos(set_pressure) <= 0.0 {
                    sink.problem(param("setPressure", ParamRule::Positive));
                }
            }
            BranchComponent::HeatedPipe {
                length,
                diameter,
                roughness,
                ua,
                ..
            } => {
                if pos(length) <= 0.0 {
                    sink.problem(param("length", ParamRule::Positive));
                }
                if pos(diameter) <= 0.0 {
                    sink.problem(param("diameter", ParamRule::Positive));
                }
                if pos(roughness) < 0.0 {
                    sink.problem(param("roughness", ParamRule::NonNegative));
                }
                if pos(ua) < 0.0 {
                    sink.problem(param("ua", ParamRule::NonNegative));
                }
            }
            BranchComponent::DpTable { points, .. } => {
                if points.len() < 2 {
                    sink.problem(ComponentProblem::DpTableTooShort);
                } else if points.iter().any(|[m, d]| !m.is_finite() || !d.is_finite()) {
                    sink.problem(ComponentProblem::DpTableNotFinite);
                } else if points.windows(2).any(|w| w[1][0] <= w[0][0]) {
                    sink.problem(ComponentProblem::DpTableMdotNotIncreasing);
                }
            }
            BranchComponent::CustomResistance { k, area, diameter } => {
                if pos(area) <= 0.0 {
                    sink.problem(param("area", ParamRule::Positive));
                }
                match k {
                    ResistanceK::Constant(k) => {
                        if !k.is_finite() || *k < 0.0 {
                            sink.problem(param("k", ParamRule::FiniteNonNegative));
                        }
                    }
                    ResistanceK::Table { k_table } => {
                        if k_table.len() < 2 {
                            sink.problem(ComponentProblem::KTableTooShort);
                        } else {
                            if k_table.iter().any(|[re, kv]| {
                                !re.is_finite() || *re < 0.0 || !kv.is_finite() || *kv < 0.0
                            }) {
                                sink.problem(ComponentProblem::KTableValuesInvalid);
                            }
                            if k_table.windows(2).any(|w| w[1][0] <= w[0][0]) {
                                sink.problem(ComponentProblem::KTableReNotIncreasing);
                            }
                        }
                        if !diameter.as_ref().is_some_and(|d| pos(d) > 0.0) {
                            sink.problem(ComponentProblem::KTableNeedsDiameter);
                        }
                    }
                }
                if diameter.as_ref().is_some_and(|d| !(pos(d) > 0.0)) {
                    sink.problem(param("diameter", ParamRule::PositiveIfProvided));
                }
            }
            BranchComponent::RectChannel {
                width,
                height,
                length,
                roughness,
                elevation_change,
            } => {
                for (name, v) in [("width", width), ("height", height), ("length", length)] {
                    let v = pos(v);
                    if !(v.is_finite() && v > 0.0) {
                        sink.problem(param(name, ParamRule::Positive));
                    }
                }
                if roughness
                    .as_ref()
                    .is_some_and(|r| !(pos(r).is_finite() && pos(r) >= 0.0))
                {
                    sink.problem(param("roughness", ParamRule::NonNegativeFinite));
                }
                if elevation_change
                    .as_ref()
                    .is_some_and(|e| !pos(e).is_finite())
                {
                    sink.problem(param("elevationChange", ParamRule::Finite));
                }
            }
            BranchComponent::CapillaryChannel { .. } => {
                sink.errors
                    .extend(ValidationIssue::others(capillary_channel_param_errors(
                        id.as_str(),
                        &branch.component,
                    )));
                if branch_fluid_model != FluidModelKind::Incompressible {
                    sink.issue(ValidationIssue::CapillaryFluidModel {
                        id: id.clone(),
                        model: branch_fluid_model,
                    });
                }
            }
            BranchComponent::Injector { area, cd, .. } => {
                if !(pos(area).is_finite() && pos(area) > 0.0) {
                    sink.problem(param("area", ParamRule::PositiveFinite));
                }
                if !(pos(cd).is_finite() && pos(cd) > 0.0) {
                    sink.problem(param("cd", ParamRule::PositiveFinite));
                }
                if !matches!(
                    branch_fluid_model,
                    FluidModelKind::RealFluid | FluidModelKind::RealMixture
                ) {
                    sink.problem(ComponentProblem::NeedsRealFluid);
                }
            }
            BranchComponent::Nozzle {
                throat_area,
                area_ratio,
                discharge_coefficient,
                thrust_efficiency,
            } => {
                if !(pos(throat_area).is_finite() && pos(throat_area) > 0.0) {
                    sink.problem(param("throatArea", ParamRule::PositiveFinite));
                }
                if !(pos(area_ratio).is_finite() && pos(area_ratio) >= 1.0) {
                    sink.problem(param("areaRatio", ParamRule::AtLeastOne));
                }
                for (field, v) in [
                    ("dischargeCoefficient", discharge_coefficient),
                    ("thrustEfficiency", thrust_efficiency),
                ] {
                    if v.as_ref().is_some_and(|v| !(pos(v) > 0.0 && pos(v) <= 1.0)) {
                        sink.problem(param(field, ParamRule::UnitHalfOpen));
                    }
                }
                if !branch_fluid_model.is_compressible_gas() {
                    sink.problem(ComponentProblem::NeedsCompressibleFluid);
                }
            }
            BranchComponent::HeatExchanger {
                other_branch,
                arrangement,
                ua,
                k,
                area,
                segments,
            } => {
                let ua = pos(ua);
                if !(ua.is_finite() && ua >= 0.0) {
                    sink.problem(param("ua", ParamRule::NonNegativeFinite));
                }
                let k = pos(k);
                if !(k.is_finite() && k >= 0.0) {
                    sink.problem(param("k", ParamRule::NonNegativeFinite));
                }
                if !(pos(area) > 0.0) {
                    sink.problem(param("area", ParamRule::Positive));
                }
                if let Some(n) = segments {
                    if *n < 1 || *n > MAX_SEGMENTS {
                        sink.problem(ComponentProblem::HxSegmentsRange { max: MAX_SEGMENTS });
                    }
                    if !arrangement.supports_segments() {
                        sink.problem(ComponentProblem::HxSegmentsArrangement);
                    }
                }
                if has_species {
                    sink.problem(ComponentProblem::HxSpecies);
                }
                let mut outlets = vec![(id.clone(), branch.to.clone())];
                if other_branch.as_str().is_empty() {
                    sink.problem(ComponentProblem::HxOtherBranchUnset);
                } else if other_branch == id {
                    sink.problem(ComponentProblem::HxOtherBranchSelf);
                } else if let Some(other) = branch_by_id.get(other_branch.as_str()) {
                    if other.component.kind() == ComponentKind::HeatExchanger {
                        sink.problem(ComponentProblem::HxOtherBranchIsExchanger {
                            other: other_branch.clone(),
                        });
                    }
                    if let Some(by) = hx_claims.get(other_branch.as_str()) {
                        sink.problem(ComponentProblem::HxOtherBranchShared {
                            other: other_branch.clone(),
                            by: (*by).clone(),
                        });
                    } else {
                        hx_claims.insert(other_branch.as_str(), id);
                    }
                    outlets.push((other.id.clone(), other.to.clone()));
                } else {
                    sink.problem(ComponentProblem::HxOtherBranchMissing {
                        other: other_branch.clone(),
                    });
                }
                for (stream, node) in outlets {
                    if first_node
                        .get(node.as_str())
                        .is_some_and(|n| n.node_type == NodeKind::Boundary)
                    {
                        sink.problem(ComponentProblem::HxOutletBoundary { stream, node });
                    }
                }
            }
            BranchComponent::Turbine {
                speed,
                map,
                flow_model,
                design_mass_flow,
                design_inlet_pressure,
                design_inlet_temperature,
                design_pressure_ratio,
                nozzle_area,
                discharge_coefficient,
                efficiency,
                mean_diameter,
                design_velocity_ratio,
            } => {
                if !(pos(speed).is_finite() && pos(speed) >= 0.0) {
                    sink.problem(param("speed", ParamRule::NonNegativeFinite));
                }
                let positive = |p: &Option<Param>| {
                    p.as_ref()
                        .is_some_and(|v| pos(v).is_finite() && pos(v) > 0.0)
                };
                match (map, flow_model) {
                    (Some(m), _) => {
                        for detail in turbine_map_errors(m) {
                            sink.problem(ComponentProblem::MapInvalid { detail });
                        }
                    }
                    (None, None) => sink.problem(ComponentProblem::TurbineNeedsFlowModel),
                    (None, Some(TurbineFlowModel::Ellipse)) => {
                        let pr_ok = design_pressure_ratio
                            .as_ref()
                            .is_some_and(|v| pos(v).is_finite() && pos(v) > 1.0);
                        if !(positive(design_mass_flow)
                            && positive(design_inlet_pressure)
                            && positive(design_inlet_temperature)
                            && pr_ok)
                        {
                            sink.problem(ComponentProblem::TurbineEllipseDesign);
                        }
                    }
                    (None, Some(TurbineFlowModel::Nozzle)) => {
                        if !positive(nozzle_area) {
                            sink.problem(ComponentProblem::TurbineNozzleArea);
                        }
                    }
                }
                if discharge_coefficient
                    .as_ref()
                    .is_some_and(|v| !(pos(v) > 0.0 && pos(v) <= 1.0))
                {
                    sink.problem(param("dischargeCoefficient", ParamRule::UnitHalfOpen));
                }
                if map.is_none()
                    && !efficiency
                        .as_ref()
                        .is_some_and(|e| pos(e) > 0.0 && pos(e) <= 1.0)
                {
                    sink.problem(ComponentProblem::TurbineEfficiency);
                }
                if mean_diameter.is_some() || design_velocity_ratio.is_some() {
                    let ok =
                        map.is_none() && positive(mean_diameter) && positive(design_velocity_ratio);
                    if !ok {
                        sink.problem(ComponentProblem::TurbineVelocityRatio);
                    }
                }
                if !branch_fluid_model.is_compressible_gas() {
                    sink.problem(ComponentProblem::NeedsCompressibleFluid);
                }
                if has_species {
                    sink.problem(ComponentProblem::HxSpecies);
                }
            }
            BranchComponent::Compressor { speed, map } => {
                if !(pos(speed).is_finite() && pos(speed) >= 0.0) {
                    sink.problem(param("speed", ParamRule::NonNegativeFinite));
                }
                for detail in compressor_map_errors(map) {
                    sink.problem(ComponentProblem::MapInvalid { detail });
                }
                if !branch_fluid_model.is_compressible_gas() {
                    sink.problem(ComponentProblem::NeedsCompressibleFluid);
                }
                if has_species {
                    sink.problem(ComponentProblem::HxSpecies);
                }
            }
            BranchComponent::UserComponent {
                component,
                params,
                area,
            } => {
                if component.is_empty() {
                    sink.problem(ComponentProblem::LibraryNameEmpty);
                } else if !config
                    .component_library
                    .as_ref()
                    .is_some_and(|lib| lib.contains_key(component))
                {
                    // Own keys only: prototype members such as "toString" or
                    // "constructor" must not resolve as library entries.
                    sink.issue(ValidationIssue::UnknownLibraryEntry {
                        branch: id.clone(),
                        entry: component.clone(),
                    });
                }
                if area.as_ref().is_some_and(|a| !(pos(a) > 0.0)) {
                    sink.problem(param("area", ParamRule::PositiveIfProvided));
                }
                for (key, value) in params.iter().flatten() {
                    if !value.is_finite() {
                        sink.problem(ComponentProblem::NonFiniteParam { key: key.clone() });
                    }
                }
            }
        }
    }

    for branch in &config.branches {
        draw_issues(config, branch, &first_node, &hx_claims, &mut errors);
    }

    BranchValidation { errors, branch_ids }
}

/// Whether a component's flow law reads the drawn state of its upstream end.
/// The others take the node state through their own closures (pump and
/// machine work, branch heat, the venturi's cavitation pressure, the
/// regulator, user code, capillary fill).
pub fn draw_supported(kind: ComponentKind) -> bool {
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
        | ComponentKind::DpTable
        | ComponentKind::CustomResistance
        | ComponentKind::RectChannel
        | ComponentKind::Injector
        | ComponentKind::Nozzle => true,
        ComponentKind::CavitatingVenturi
        | ComponentKind::Pump
        | ComponentKind::Regulator
        | ComponentKind::HeatedPipe
        | ComponentKind::CapillaryChannel
        | ComponentKind::HeatExchanger
        | ComponentKind::Turbine
        | ComponentKind::Compressor
        | ComponentKind::UserComponent => false,
    }
}

/// Problems of a branch's `draw`: each drawing end must sit at an internal
/// real-fluid node, and the branch must be one whose flow law reads the drawn
/// state.
fn draw_issues(
    config: &ResolvedNetworkConfig,
    branch: &crate::schema::Branch,
    first_node: &HashMap<&str, &FluidNode>,
    hx_claims: &HashMap<&str, &BranchId>,
    errors: &mut Vec<ValidationIssue>,
) {
    let Some(draw) = branch.draw else {
        return;
    };
    let mut any = false;
    for end in DrawEnd::ALL {
        if draw.at(end).is_none() {
            continue;
        }
        any = true;
        let node_id = match end {
            DrawEnd::From => &branch.from,
            DrawEnd::To => &branch.to,
        };
        let Some(node) = first_node.get(node_id.as_str()) else {
            continue;
        };
        if node.node_type == NodeKind::Boundary {
            errors.push(ValidationIssue::DrawFromBoundary {
                id: branch.id.clone(),
                end,
                node: node_id.clone(),
            });
            continue;
        }
        let model = resolve_fluid_spec(config, node).model;
        if model != FluidModelKind::RealFluid {
            errors.push(ValidationIssue::DrawNeedsRealFluid {
                id: branch.id.clone(),
                end,
                node: node_id.clone(),
                model,
            });
        }
    }
    if !any {
        return;
    }
    let kind = branch.component.kind();
    if !draw_supported(kind) {
        errors.push(ValidationIssue::DrawComponentUnsupported {
            id: branch.id.clone(),
            kind,
        });
    }
    if let Some(by) = hx_claims.get(branch.id.as_str()) {
        errors.push(ValidationIssue::DrawOnExchangerStream {
            id: branch.id.clone(),
            by: (*by).clone(),
        });
    }
}
