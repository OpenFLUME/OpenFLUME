//! Deterministic, explainable model assistance.
//!
//! Two pure functions over a [`NetworkConfig`], with NO solver involvement:
//!
//! * [`suggest_solver_settings`] inspects the model (fluids, components,
//!   schedules, chemistry) and proposes solver settings with a human-readable
//!   rationale per suggestion. Never silently applied — the UI shows the
//!   rationale and the user applies with one click.
//! * [`assess_model_readiness`] is an advisory pre-run checklist (boundary
//!   conditions, connectivity, solve settings) that complements
//!   `validate_network`: validation says "this is illegal", readiness says "you
//!   probably have not finished setting this up yet".
//!
//! * [`transport_model_warnings`] flags real fluids that the solver will run
//!   with a zero transport fallback; it feeds a readiness check and the CLI's
//!   `warning:` lines.  `validate::incomp::incomp_coolant_warnings` does the
//!   same for `incompCoolant` fit limits.
//!
//! Both are heuristics: they must never claim physics the solver does not have
//! (no shock capture, no acoustics) and must stay cheap enough to run on every
//! config edit.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::fluid_assignment::{each_fluid_spec, resolve_fluid_spec};
use crate::fluids::{
    RealFluidParams, canonicalize_fluid_name, fluid_has_conductivity_model,
    fluid_has_viscosity_model, is_curated_real_fluid,
};
use crate::js_compat::{js_max, js_number_to_string};
use crate::schema::NodeId;
use crate::schema::{
    AdaptiveSettings, BranchComponent, ConductorType, CorrelationModel, FluidModelKind,
    FluidPreset, FluidSpec, NetworkConfig, NodeKind, Pair, ResistanceK, Settings, SolveMode,
    TimeStepping,
};

/// `Partial<Settings>`: the fields a suggestion can change. `None` = leave
/// unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<SolveMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dt: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relaxation: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_iterations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub momentum_flux: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinetic_energy: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_stepping: Option<TimeStepping>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<AdaptiveSettings>,
}

impl SettingsPatch {
    /// True when no field is set.
    pub fn is_empty(&self) -> bool {
        *self == SettingsPatch::default()
    }

    /// Merge the patch over `settings` (`{ ...settings, ...patch }`).
    pub fn apply_to(&self, settings: &mut Settings) {
        if let Some(v) = self.mode {
            settings.mode = v;
        }
        if let Some(v) = self.dt {
            settings.dt = Some(v);
        }
        if let Some(v) = self.end_time {
            settings.end_time = Some(v);
        }
        if let Some(v) = self.relaxation {
            settings.relaxation = Some(v);
        }
        if let Some(v) = self.max_iterations {
            settings.max_iterations = v;
        }
        if let Some(v) = self.momentum_flux {
            settings.momentum_flux = Some(v);
        }
        if let Some(v) = self.kinetic_energy {
            settings.kinetic_energy = Some(v);
        }
        if let Some(v) = self.time_stepping {
            settings.time_stepping = Some(v);
        }
        if let Some(v) = &self.adaptive {
            settings.adaptive = Some(v.clone());
        }
    }
}

/// One suggested field group: what and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestionRationale {
    pub field: String,
    pub suggestion: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsSuggestion {
    /// Patch to merge over `config.settings` (only the fields worth changing).
    pub patch: SettingsPatch,
    /// One entry per suggested field group.
    pub rationale: Vec<SuggestionRationale>,
}

fn has_rows(rows: &Option<Vec<Pair>>) -> bool {
    rows.as_ref().is_some_and(|r| !r.is_empty())
}

/// The `positionSchedule` / `massFlowSchedule` of a component, when present (an
/// empty array counts).
fn component_schedule(c: &BranchComponent) -> Option<&Vec<Pair>> {
    match c {
        BranchComponent::Valve {
            position_schedule, ..
        } => position_schedule.as_ref(),
        BranchComponent::FlowSource {
            mass_flow_schedule, ..
        } => mass_flow_schedule.as_ref(),
        _ => None,
    }
}

/// True when any node/branch carries a time schedule.
fn has_schedules(config: &NetworkConfig) -> bool {
    config
        .nodes
        .iter()
        .any(|n| has_rows(&n.pressure_schedule) || has_rows(&n.temperature_schedule))
        || config
            .solid_nodes
            .iter()
            .flatten()
            .any(|n| has_rows(&n.temperature_schedule))
        || config
            .branches
            .iter()
            .any(|b| component_schedule(&b.component).is_some())
}

/// Last time point across all schedules, for an endTime suggestion. Schedules
/// are `[t, value]` tuples throughout the schema.
fn schedule_horizon(config: &NetworkConfig) -> Option<f64> {
    let mut max: Option<f64> = None;
    let mut scan = |rows: Option<&Vec<Pair>>| {
        for row in rows.into_iter().flatten() {
            let t = row[0];
            if t.is_finite() {
                max = Some(match max {
                    None => t,
                    Some(m) => js_max(m, t),
                });
            }
        }
    };
    for n in &config.nodes {
        scan(n.pressure_schedule.as_ref());
        scan(n.temperature_schedule.as_ref());
    }
    for n in config.solid_nodes.iter().flatten() {
        scan(n.temperature_schedule.as_ref());
    }
    for b in &config.branches {
        scan(component_schedule(&b.component));
    }
    max
}

/// Any node resolves to a gas-capable fluid model.
fn uses_gas(config: &NetworkConfig) -> bool {
    let gas = |model: FluidModelKind| model.is_compressible_gas();
    gas(config.fluid.model)
        || config
            .fluids
            .iter()
            .flat_map(|f| f.values())
            .any(|s| gas(s.model))
        || config
            .nodes
            .iter()
            .any(|n| gas(resolve_fluid_spec(config, n).model))
}

/// Two-phase-prone setup: real fluid plus quality-specified nodes or
/// boiling-capable components.
fn two_phase_prone(config: &NetworkConfig) -> bool {
    let real_fluid = config.fluid.model == FluidModelKind::RealFluid
        || config
            .fluids
            .iter()
            .flat_map(|f| f.values())
            .any(|f| f.model == FluidModelKind::RealFluid);
    if !real_fluid {
        return false;
    }
    config.nodes.iter().any(|n| n.quality.is_some())
        || config.branches.iter().any(|b| {
            matches!(
                b.component,
                BranchComponent::HeatedPipe { .. } | BranchComponent::CavitatingVenturi { .. }
            )
        })
}

/// Components that make transients numerically stiff.
fn stiff_transient(config: &NetworkConfig) -> bool {
    config.branches.iter().any(|b| {
        matches!(
            b.component,
            BranchComponent::DynamicCheckValve { .. } | BranchComponent::ReliefValve { .. }
        )
    }) || config
        .species
        .as_ref()
        .and_then(|s| s.reactions.as_ref())
        .is_some_and(|r| !r.is_empty())
        || config.controllers.as_ref().is_some_and(|c| !c.is_empty())
}

/// Compressible-duct physics is worth enabling: gas plus components whose
/// behavior depends on momentum flux / kinetic energy. A gas-fluid `orifice` is
/// not included: its mass-flow law already applies the expansibility factor
/// Y(r,κ) (choking included) from the branch EOS, and does not need
/// momentumFlux/kineticEnergy to be correct on its own. Those settings matter
/// for multi-station duct/nozzle chains, not a single restriction.
fn compressible_duct_relevant(config: &NetworkConfig) -> bool {
    if !uses_gas(config) {
        return false;
    }
    config.branches.iter().any(|b| match &b.component {
        BranchComponent::CavitatingVenturi { .. } | BranchComponent::AreaChange { .. } => true,
        BranchComponent::Pipe { diameter_out, .. } => diameter_out.is_some(),
        _ => false,
    })
}

fn rationale(
    field: &str,
    suggestion: impl Into<String>,
    reason: impl Into<String>,
) -> SuggestionRationale {
    SuggestionRationale {
        field: field.to_string(),
        suggestion: suggestion.into(),
        reason: reason.into(),
    }
}

/// Propose solver settings for the model as authored. Deterministic and
/// explainable; returns an empty patch when the current settings already match
/// every suggestion.
pub fn suggest_solver_settings(config: &NetworkConfig) -> SettingsSuggestion {
    let s = &config.settings;
    let mut patch = SettingsPatch::default();
    let mut notes: Vec<SuggestionRationale> = Vec::new();

    // --- Mode ------------------------------------------------------------
    let scheduled = has_schedules(config);
    let controllers = config.controllers.as_ref().is_some_and(|c| !c.is_empty());
    let wants_transient = scheduled || controllers;
    if wants_transient && s.mode != SolveMode::Transient {
        patch.mode = Some(SolveMode::Transient);
        notes.push(rationale(
            "mode",
            "Transient",
            if scheduled {
                "The model contains time schedules, which only act in a transient solve."
            } else {
                "PID controllers only run in transient mode."
            },
        ));
    }
    let mode = patch.mode.unwrap_or(s.mode);

    // --- Transient time window -------------------------------------------
    if mode == SolveMode::Transient {
        let horizon = schedule_horizon(config);
        if s.end_time.is_none()
            && let Some(h) = horizon
            && h > 0.0
        {
            patch.end_time = Some(h);
            notes.push(rationale(
                "endTime",
                format!("{} s", js_number_to_string(h)),
                "Matches the last scheduled time point in the model.",
            ));
        }
        let end_time = patch.end_time.or(s.end_time);
        if s.dt.is_none()
            && s.time_stepping != Some(TimeStepping::Adaptive)
            && let Some(end) = end_time
            && end > 0.0
        {
            // ~200 saved steps over the window: fine enough to resolve schedule
            // ramps, coarse enough to stay fast in the browser.
            let dt = end / 200.0;
            patch.dt = Some(dt);
            notes.push(rationale(
                "dt",
                format!("{} s", js_number_to_string(dt)),
                "About 200 steps across the simulated window.",
            ));
        }
        if stiff_transient(config) && s.time_stepping != Some(TimeStepping::Adaptive) {
            patch.time_stepping = Some(TimeStepping::Adaptive);
            let dt_max = patch.end_time.or(s.end_time).unwrap_or(1.0) / 50.0;
            if s.adaptive.is_none() {
                patch.adaptive = Some(AdaptiveSettings {
                    dt_initial: None,
                    dt_min: dt_max / 1e6,
                    dt_max,
                    rel_tol: 1e-4,
                    abs_tol_p: None,
                    abs_tol_t: None,
                    abs_tol_mdot: None,
                    safety: None,
                });
            }
            notes.push(rationale(
                "timeStepping",
                "Adaptive",
                "Fast-acting components (valve dynamics, reactions, or controllers) need small steps only during events — adaptive stepping keeps the rest of the run fast.",
            ));
        }
    }

    // --- Compressible duct physics ----------------------------------------
    if compressible_duct_relevant(config) {
        if s.momentum_flux != Some(true) {
            patch.momentum_flux = Some(true);
            notes.push(rationale(
                "momentumFlux",
                "On",
                "Gas flow through area changes or compressible orifices: momentum-flux terms capture the acceleration pressure drop.",
            ));
        }
        if s.kinetic_energy != Some(true) {
            patch.kinetic_energy = Some(true);
            notes.push(rationale(
                "kineticEnergy",
                "On",
                "Pairs with momentum flux so stagnation-to-static conversion is consistent in the energy equation.",
            ));
        }
    }

    // --- Newton knobs -----------------------------------------------------
    let relaxed = two_phase_prone(config);
    if relaxed && s.relaxation.is_none_or(|r| r > 0.7) {
        patch.relaxation = Some(0.7);
        notes.push(rationale(
            "relaxation",
            "0.7",
            "Two-phase property slopes are steep; extra under-relaxation avoids overshooting the saturation dome.",
        ));
    }

    let element_count = config.nodes.len() + config.branches.len();
    if element_count > 60 && s.max_iterations < 400 {
        patch.max_iterations = Some(400);
        notes.push(rationale(
            "maxIterations",
            "400",
            format!(
                "Larger network ({element_count} elements) — allow more Newton iterations before declaring failure."
            ),
        ));
    }

    SettingsSuggestion {
        patch,
        rationale: notes,
    }
}

// ---------------------------------------------------------------------------
// Readiness checklist
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReadinessStatus {
    Ok,
    Todo,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReadinessTargetKind {
    Node,
    Branch,
    SolidNode,
    Conductor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessTarget {
    pub kind: ReadinessTargetKind,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadinessCheck {
    pub id: String,
    pub label: String,
    pub status: ReadinessStatus,
    /// One-line explanation of what is missing / what was verified.
    pub detail: String,
    /// Elements to select when the user clicks the item (click-to-fix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targets: Option<Vec<ReadinessTarget>>,
}

fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

fn preset_name(p: FluidPreset) -> &'static str {
    match p {
        FluidPreset::Water => "water",
        FluidPreset::Air => "air",
        FluidPreset::WaterExpandable => "waterExpandable",
    }
}

/// Advisory pre-run checklist. Complements `validate_network`: these checks are
/// about setup completeness, not legality, and each maps to a concrete next
/// action. Order is the natural authoring order (topology → boundary
/// conditions → fluids → solve settings).
pub fn assess_model_readiness(config: &NetworkConfig) -> Vec<ReadinessCheck> {
    let mut checks: Vec<ReadinessCheck> = Vec::new();
    let nodes = &config.nodes;
    let solids = config.solid_nodes.as_deref().unwrap_or(&[]);
    let branches = &config.branches;
    let conductors = config.conductors.as_deref().unwrap_or(&[]);

    let check = |id: &str,
                 label: &str,
                 status: ReadinessStatus,
                 detail: String,
                 targets: Option<Vec<ReadinessTarget>>| ReadinessCheck {
        id: id.to_string(),
        label: label.to_string(),
        status,
        detail,
        targets,
    };

    // 1. Topology exists.
    let element_count = nodes.len() + solids.len() + branches.len() + conductors.len();
    let has_connections = branches.len() + conductors.len() > 0;
    checks.push(check(
        "topology",
        "Build the network",
        if element_count == 0 || !has_connections {
            ReadinessStatus::Todo
        } else {
            ReadinessStatus::Ok
        },
        if element_count == 0 {
            "Place nodes on the canvas and connect them with branches.".to_string()
        } else if has_connections {
            format!(
                "{} nodes, {} connections.",
                nodes.len() + solids.len(),
                branches.len() + conductors.len()
            )
        } else {
            "Nodes are placed but nothing is connected yet.".to_string()
        },
        None,
    ));

    // 2. Boundary conditions anchor the fluid network.
    if !nodes.is_empty() {
        let boundaries: Vec<_> = nodes
            .iter()
            .filter(|n| n.node_type == NodeKind::Boundary)
            .collect();
        let incomplete: Vec<_> = boundaries
            .iter()
            .filter(|n| n.pressure.is_none() || (n.temperature.is_none() && n.quality.is_none()))
            .collect();
        checks.push(check(
            "boundaries",
            "Anchor boundary conditions",
            if boundaries.is_empty() || !incomplete.is_empty() {
                ReadinessStatus::Todo
            } else {
                ReadinessStatus::Ok
            },
            if boundaries.is_empty() {
                "No boundary nodes: a steady network needs at least one node with known pressure."
                    .to_string()
            } else if !incomplete.is_empty() {
                format!(
                    "{} boundary node{} missing pressure or temperature.",
                    incomplete.len(),
                    plural(incomplete.len(), "", "s")
                )
            } else {
                format!(
                    "{} boundary node{} fully specified.",
                    boundaries.len(),
                    plural(boundaries.len(), "", "s")
                )
            },
            (!incomplete.is_empty()).then(|| {
                incomplete
                    .iter()
                    .map(|n| ReadinessTarget {
                        kind: ReadinessTargetKind::Node,
                        id: n.id.to_string(),
                    })
                    .collect()
            }),
        ));
    }

    // 3. Everything connected (no orphan elements).
    if element_count > 0 {
        let mut touched: HashSet<&NodeId> = HashSet::new();
        for b in branches {
            touched.insert(&b.from);
            touched.insert(&b.to);
        }
        for c in conductors {
            touched.insert(&c.from);
            touched.insert(&c.to);
        }
        // A piston, bellows or diaphragm couples its two chambers mechanically.
        for i in config.interfaces.iter().flatten() {
            touched.insert(&i.from);
            touched.insert(&i.to);
        }
        let orphan_nodes: Vec<_> = nodes.iter().filter(|n| !touched.contains(&n.id)).collect();
        let orphan_solids: Vec<_> = solids.iter().filter(|n| !touched.contains(&n.id)).collect();
        let orphans = orphan_nodes.len() + orphan_solids.len();
        checks.push(check(
            "connectivity",
            "Connect every node",
            if orphans > 0 {
                ReadinessStatus::Warning
            } else {
                ReadinessStatus::Ok
            },
            if orphans > 0 {
                format!(
                    "{orphans} node{} not attached to any branch, conductor or interface.",
                    plural(orphans, "", "s")
                )
            } else {
                "No orphan nodes.".to_string()
            },
            (orphans > 0).then(|| {
                orphan_nodes
                    .iter()
                    .map(|n| ReadinessTarget {
                        kind: ReadinessTargetKind::Node,
                        id: n.id.to_string(),
                    })
                    .chain(orphan_solids.iter().map(|n| ReadinessTarget {
                        kind: ReadinessTargetKind::SolidNode,
                        id: n.id.to_string(),
                    }))
                    .collect()
            }),
        ));
    }

    // 4. Fluid choice is explicit.
    {
        let named = config.fluids.as_ref().map_or(0, |f| f.len());
        let label: String = match config.fluid.preset {
            Some(p) => preset_name(p).to_string(),
            None if config.fluid.model == FluidModelKind::RealFluid => {
                RealFluidParams::read(config.fluid.params.as_ref())
                    .label()
                    .unwrap_or_else(|| "real fluid".to_string())
            }
            None => config.fluid.model.as_str().to_string(),
        };
        checks.push(check(
            "fluid",
            "Choose the working fluid",
            ReadinessStatus::Ok,
            if named > 0 {
                format!(
                    "Default {label}; {named} named fluid{}.",
                    plural(named, "", "s")
                )
            } else {
                format!("Default fluid: {label} ({}).", config.fluid.model.as_str())
            },
            None,
        ));
    }

    // 4b. Transport models.  Pushed ONLY when there is something to report, so
    // the checklist of every other model matches the TypeScript goldens.
    let transport = transport_model_warnings(config);
    if !transport.is_empty() {
        let mut targets: Vec<ReadinessTarget> = Vec::new();
        for w in &transport {
            for t in &w.targets {
                if !targets.contains(t) {
                    targets.push(t.clone());
                }
            }
        }
        checks.push(check(
            "transport",
            "Check fluid transport properties",
            ReadinessStatus::Warning,
            transport
                .iter()
                .map(|w| w.message.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            Some(targets),
        ));
    }

    // 4c. incompCoolant fit limits: states near the freezing point and library
    // fluids without a viscosity fit.  Pushed only when there is something to
    // report, like 4b.
    let coolant = crate::validate::incomp::incomp_coolant_warnings(config);
    if !coolant.is_empty() {
        let mut targets: Vec<ReadinessTarget> = Vec::new();
        for w in &coolant {
            for t in &w.targets {
                if !targets.contains(t) {
                    targets.push(t.clone());
                }
            }
        }
        checks.push(check(
            "coolant-limits",
            "Check coolant limits",
            ReadinessStatus::Warning,
            coolant
                .iter()
                .map(|w| w.message.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            Some(targets),
        ));
    }

    // 4d. Controllers that can stop a pump without a locked-rotor resistance.
    // Pushed only when there is something to report, like 4b.
    let pumps = crate::validate::controllers::controller_warnings(config);
    if !pumps.is_empty() {
        let mut targets: Vec<ReadinessTarget> = Vec::new();
        for w in &pumps {
            if let crate::validate::ValidationIssue::ControllerPumpCanStopWithoutLockedRotor {
                target,
                ..
            } = w
            {
                let t = ReadinessTarget {
                    kind: ReadinessTargetKind::Branch,
                    id: target.to_string(),
                };
                if !targets.contains(&t) {
                    targets.push(t);
                }
            }
        }
        checks.push(check(
            "pump-lock",
            "Check stopped pumps",
            ReadinessStatus::Warning,
            pumps
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            Some(targets),
        ));
    }

    // 4e. Closed valves whose absolute area floor leaks more than a
    // Class IV seat.  Pushed only when there is something to report, like 4b.
    let valves = crate::validate::valves::valve_leakage_warnings(config);
    if !valves.is_empty() {
        let targets: Vec<ReadinessTarget> = valves
            .iter()
            .filter_map(|w| w.subject())
            .map(|(_, id)| ReadinessTarget {
                kind: ReadinessTargetKind::Branch,
                id: id.to_string(),
            })
            .collect();
        checks.push(check(
            "valve-leakage",
            "Check closed-valve leakage",
            ReadinessStatus::Warning,
            valves
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            Some(targets),
        ));
    }

    // 4f. A steady tolerance the real-fluid solve path cannot meet.
    let tolerance = crate::validate::solver_settings::solver_settings_warnings(config);
    if !tolerance.is_empty() {
        checks.push(check(
            "tolerance",
            "Check solver tolerance",
            ReadinessStatus::Warning,
            tolerance
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            None,
        ));
    }

    // 5. Solve settings complete for the chosen mode.
    {
        let s = &config.settings;
        let mut missing: Vec<String> = Vec::new();
        if s.mode == SolveMode::Transient {
            if s.time_stepping == Some(TimeStepping::Adaptive) {
                if s.adaptive.is_none() {
                    missing.push("adaptive stepping parameters".to_string());
                }
            } else if s.dt.is_none() {
                missing.push("time step dt".to_string());
            }
            if s.end_time.is_none() {
                missing.push("end time".to_string());
            }
            let missing_volumes = nodes
                .iter()
                .filter(|n| n.node_type == NodeKind::Internal && n.volume.is_none())
                .count();
            if missing_volumes > 0 {
                missing.push(format!(
                    "volumes on {missing_volumes} internal node{}",
                    plural(missing_volumes, "", "s")
                ));
            }
        }
        checks.push(check(
            "solve-settings",
            if s.mode == SolveMode::Transient {
                "Set up the transient solve"
            } else {
                "Set up the steady solve"
            },
            if missing.is_empty() {
                ReadinessStatus::Ok
            } else {
                ReadinessStatus::Todo
            },
            if !missing.is_empty() {
                format!("Missing {}.", missing.join(", "))
            } else if s.mode == SolveMode::Transient {
                format!(
                    "Transient to {} s.",
                    s.end_time.map_or("?".to_string(), js_number_to_string)
                )
            } else {
                format!(
                    "Steady solve, tolerance {}.",
                    js_number_to_string(s.tolerance)
                )
            },
            None,
        ));
    }

    checks
}

// ---------------------------------------------------------------------------
// Transport-model warnings
// ---------------------------------------------------------------------------

/// One real fluid the solver will run with a zero transport fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransportWarning {
    pub message: String,
    /// The branches and conductors that are affected.
    pub targets: Vec<ReadinessTarget>,
}

/// Real fluids in use that lack a confirmed viscosity or thermal-conductivity
/// model in the shipped HEOS build.
///
/// The solver falls back for such fluids (`safeViscosity` returns μ = 0, the
/// inviscid limit; a missing k reads as 0 in the convection correlations), so
/// results match the TypeScript goldens, but the fallback is not physics and is
/// otherwise silent.  `validate_network` already REJECTS a fluid without
/// viscosity unless it is on the curated list or declares `params.transport =
/// "external"`; this reports the cases it lets through:
///
/// * a curated fluid without viscosity (NitrousOxide in the current build),
///   when a branch or conductor that reads μ ([`branch_reads_viscosity`],
///   [`conductor_reads_viscosity`]) touches one of its nodes;
/// * a fluid without thermal conductivity, when a convection conductor that
///   evaluates a correlation touches one of its nodes (fixed-`h` convection
///   and conduction/radiation never read k).
///
/// Fluids declaring `params.transport = "external"` are skipped: the user has
/// said the transport comes from their own expressions, and
/// `validate::external_transport` rejects the components that would need it.
/// Unused fluid specs produce nothing.
pub fn transport_model_warnings(config: &NetworkConfig) -> Vec<TransportWarning> {
    let mut out = Vec::new();
    let conductors = config.conductors.as_deref().unwrap_or(&[]);
    for (named, spec) in each_fluid_spec(config) {
        let Some(canonical) = transport_checked_fluid(spec) else {
            continue;
        };
        let has_mu = fluid_has_viscosity_model(canonical);
        if !has_mu && !is_curated_real_fluid(canonical) {
            // A validation error already names this fluid.
            continue;
        }
        let node_ids: Vec<&str> = config
            .nodes
            .iter()
            .filter(|n| std::ptr::eq(resolve_fluid_spec(config, n), spec))
            .map(|n| n.id.as_str())
            .collect();
        if node_ids.is_empty() {
            continue;
        }
        let used_by = match named {
            None => format!("Real fluid \"{canonical}\""),
            Some(n) => format!("Named fluid \"{n}\" (real fluid \"{canonical}\")"),
        };
        let touches = |from: &NodeId, to: &NodeId| {
            node_ids.contains(&from.as_str()) || node_ids.contains(&to.as_str())
        };
        if !has_mu {
            // Either end can be upstream, and the upstream state supplies μ.
            let mut targets: Vec<ReadinessTarget> = config
                .branches
                .iter()
                .filter(|b| touches(&b.from, &b.to) && branch_reads_viscosity(&b.component))
                .map(|b| ReadinessTarget {
                    kind: ReadinessTargetKind::Branch,
                    id: b.id.to_string(),
                })
                .collect();
            targets.extend(
                conductors
                    .iter()
                    .filter(|c| touches(&c.from, &c.to) && conductor_reads_viscosity(&c.spec))
                    .map(|c| ReadinessTarget {
                        kind: ReadinessTargetKind::Conductor,
                        id: c.id.to_string(),
                    }),
            );
            if !targets.is_empty() {
                let n = targets.len();
                let ids: Vec<&str> = targets.iter().map(|t| t.id.as_str()).collect();
                out.push(TransportWarning {
                    message: format!(
                        "{used_by} has no viscosity model in the shipped HEOS build, so {n} \
                         element{} that read{} viscosity ({}) run{} with μ = 0 (the inviscid \
                         limit): viscous friction and Reynolds-number correlations are not \
                         physical there.",
                        plural(n, "", "s"),
                        plural(n, "s", ""),
                        ids.join(", "),
                        plural(n, "s", ""),
                    ),
                    targets,
                });
            }
        }
        if !fluid_has_conductivity_model(canonical) {
            let convective: Vec<&str> = conductors
                .iter()
                .filter(|c| {
                    matches!(
                        c.spec,
                        ConductorType::Convection {
                            correlation: Some(_),
                            ..
                        }
                    ) && (node_ids.contains(&c.from.as_str()) || node_ids.contains(&c.to.as_str()))
                })
                .map(|c| c.id.as_str())
                .collect();
            if !convective.is_empty() {
                let n = convective.len();
                out.push(TransportWarning {
                    message: format!(
                        "{used_by} has no thermal-conductivity model in the shipped HEOS build, \
                         so {n} convection correlation{} on {} evaluate{} with k = 0 and the \
                         heat-transfer coefficient is not physical.",
                        plural(n, "", "s"),
                        convective.join(", "),
                        plural(n, "s", ""),
                    ),
                    targets: convective
                        .iter()
                        .map(|id| ReadinessTarget {
                            kind: ReadinessTargetKind::Conductor,
                            id: (*id).to_string(),
                        })
                        .collect(),
                });
            }
        }
    }
    out
}

/// True when the branch closure reads the fluid viscosity μ.
///
/// μ enters through Re in the Darcy friction factor (pipe without a fixed
/// `frictionFactor`, heated pipe, bend, rectangular and capillary channels),
/// through the laminar resistance 12μL/(a³bF) (channels), through K(Re) of a
/// tabulated custom resistance, and through the Miropolskii boiling
/// correlation of a heated pipe.  A user component receives μ in its
/// arguments.  The other components are functions of density, pressure and
/// flow only (orifice and valve laws, pump and turbomachinery maps, injector
/// and nozzle models, the fixed-UA heat exchanger).
pub fn branch_reads_viscosity(component: &BranchComponent) -> bool {
    match component {
        BranchComponent::Pipe {
            friction_factor, ..
        } => friction_factor.is_none(),
        BranchComponent::CustomResistance { k, .. } => matches!(k, ResistanceK::Table { .. }),
        BranchComponent::HeatedPipe { .. }
        | BranchComponent::Bend { .. }
        | BranchComponent::RectChannel { .. }
        | BranchComponent::CapillaryChannel { .. }
        | BranchComponent::UserComponent { .. } => true,
        BranchComponent::Orifice { .. }
        | BranchComponent::CavitatingVenturi { .. }
        | BranchComponent::Resistance { .. }
        | BranchComponent::Valve { .. }
        | BranchComponent::CheckValve { .. }
        | BranchComponent::DynamicCheckValve { .. }
        | BranchComponent::ReliefValve { .. }
        | BranchComponent::Pump { .. }
        | BranchComponent::AreaChange { .. }
        | BranchComponent::FlowSource { .. }
        | BranchComponent::Regulator { .. }
        | BranchComponent::DpTable { .. }
        | BranchComponent::Injector { .. }
        | BranchComponent::Nozzle { .. }
        | BranchComponent::HeatExchanger { .. }
        | BranchComponent::Turbine { .. }
        | BranchComponent::Compressor { .. } => false,
    }
}

/// True when the conductor reads the viscosity of its fluid node: a convection
/// correlation (Dittus–Boelter, Miropolskii, Darr–Hartwig and TT-WF all use
/// Re or Pr), or a `custom` expression that reads `mu`, `Pr` or `Re`.  Fixed-h
/// convection, conduction, radiation, heat pipes and thermoelectric modules
/// never read the node viscosity.
pub fn conductor_reads_viscosity(spec: &ConductorType) -> bool {
    let ConductorType::Convection {
        correlation: Some(corr),
        ..
    } = spec
    else {
        return false;
    };
    match corr.model {
        CorrelationModel::Custom => !crate::validate::external_transport::expression_reads(
            corr.expression.as_deref().unwrap_or(""),
            &["mu", "Pr", "Re"],
        )
        .is_empty(),
        CorrelationModel::DittusBoelter
        | CorrelationModel::Miropolskii
        | CorrelationModel::DarrHartwig
        | CorrelationModel::TtWf => true,
    }
}

/// The canonical HEOS name of a real-fluid spec whose transport the solver
/// takes from HEOS, or `None` (not a real fluid, a name validation rejects,
/// or `params.transport = "external"`).
fn transport_checked_fluid(spec: &FluidSpec) -> Option<&'static str> {
    if spec.model != FluidModelKind::RealFluid {
        return None;
    }
    let params = spec.params.as_ref()?;
    let real = RealFluidParams::read(Some(params));
    if real.declares_external_transport() {
        return None;
    }
    real.name_text().and_then(canonicalize_fluid_name)
}
