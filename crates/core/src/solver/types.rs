//! Shared solver data structures.
//!
//! - [`SolverContext`] — everything immutable-per-solve (fluid models, network
//!   topology/indexing, conductors, resolved property curves) plus the few
//!   step-level shared states (correlation latches, controller overrides)
//!   whose lifecycle is documented on each field.  Built once by
//!   [`build_solver_context`](super::context::build_solver_context) and
//!   threaded through every solver function.
//! - [`StepState`] — the complete mutable solution state at one point in time
//!   (node P/T/ρ/μ[/h/quality/phase/Y], branch mass flows, solid
//!   temperatures).  Steady solves converge one `StepState` in place;
//!   transient solves evolve it step by step.
//!
//! # Indices instead of id-keyed maps
//!
//! Every per-node quantity is a `Vec` indexed by the node's position in
//! `config.nodes` ([`SolverContext::node_index`]), every solid quantity by its
//! position in `config.solidNodes`, so the hot residual loops do no string
//! hashing.  Ids stay available for messages and results.  A per-node quantity
//! is populated for every node or absent as a whole, which is what an optional
//! `Vec` represents.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

use indexmap::IndexMap;

use crate::capillary::CapillaryNetwork;
use crate::closure_params::ResolvedClosureParams;
use crate::combustion::combustion_gas::CombustionError;
use crate::combustion::model::CombustionModel;
use crate::components::factory::FactoryError;
use crate::components::{
    BranchComponent, CavitatingVenturi, ComponentError, Compressor, FlowSource, Injector, Nozzle,
    Orifice, Regulator, SharedFluid, Turbine, Valve,
};
use crate::controller_runtime::ControllerError;
use crate::correlations::horizontal_surface::ZoneSide;
use crate::correlations::{CorrelationConductor, CorrelationCtx};
use crate::fluid_assignment::{FluidAssignment, FluidAssignmentError};
use crate::fluids::{
    DaltonMixture, FluidError, FluidPhase, IdealGasMixture, MassFractions, ThermallyPerfectGas,
};
use crate::heat_pipe::{HeatPipeError, HeatPipeModel};
use crate::js_compat::js_number_to_string;
use crate::param_bindings::ParameterBindingsError;
use crate::phase_change::PhaseChangeModel;
use crate::schema::{
    ArrheniusReaction, BranchDraw, BranchId, ConductorId, FluidNode, MomentumFluxScheme, NodeId,
    NodeKind, SolidNode, TankId,
};
use crate::solid_properties::{PiecewiseLinearProperty, SolidPropertyError};
use crate::thermoelectric::ThermoelectricModel;
use crate::usercode::expression::ExpressionError;
use crate::validate::ValidationIssue;

/// A solver failure.
///
/// The `Display` text of every variant is the user-facing message (the CLI, the
/// Python exceptions and the editor print it, and the TypeScript goldens pin
/// it).  Where the cause is another typed error it is kept as that error
/// (`#[from]` / `#[source]`), so a caller can match on it instead of parsing
/// the sentence.  Python maps [`Fluid`](SolverError::Fluid) and
/// [`Component`](SolverError::Component) to their own exception classes and
/// every other variant to `SolverError`.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum SolverError {
    #[error(transparent)]
    Fluid(#[from] FluidError),
    #[error(transparent)]
    Component(#[from] ComponentError),
    #[error(transparent)]
    TransientSteps(#[from] crate::transient::TransientStepCountError),

    /// A user logic rule or register expression failed to compile or run.
    #[error(transparent)]
    Logic(#[from] ExpressionError),
    /// A reacting junction's thermochemistry model rejected its inputs.
    #[error(transparent)]
    Combustion(#[from] CombustionError),
    #[error(transparent)]
    Controller(#[from] ControllerError),
    /// Formula bindings did not resolve (defense in depth: validation
    /// already rejects them, the solver entry points check again).
    #[error(transparent)]
    ParameterBindings(#[from] ParameterBindingsError),
    /// A branch component could not be built (unknown library entry, user
    /// code that does not compile).
    #[error(transparent)]
    Factory(#[from] FactoryError),
    #[error(transparent)]
    FluidAssignment(#[from] FluidAssignmentError),
    /// A solid-property specification is malformed or cannot be sampled.
    #[error(transparent)]
    SolidProperty(#[from] SolidPropertyError),

    /// A branch component's pressure drop failed; names the branch.
    #[error("branch {branch}: {source}")]
    BranchPressureDrop {
        branch: BranchId,
        #[source]
        source: ComponentError,
    },
    /// The performance of a nozzle could not be evaluated at a solved
    /// state; names the branch.
    #[error("nozzle {branch}: no performance at the solved state: {source}")]
    NozzlePerformance {
        branch: BranchId,
        #[source]
        source: Box<SolverError>,
    },
    /// The real-fluid state of a boundary node could not be evaluated at the
    /// boundary's (P, T) or (P, quality).
    #[error(
        "applyBoundaryConditions: real-fluid update failed for boundary node \"{node}\" at t={} (P={}, T={}): {source}",
        js_number_to_string(*.t),
        js_number_to_string(*.p),
        js_number_to_string(*.temperature)
    )]
    BoundaryFluidUpdate {
        node: NodeId,
        t: f64,
        p: f64,
        temperature: f64,
        #[source]
        source: FluidError,
    },

    #[error("branch {branch}: unknown node {node}")]
    UnknownBranchNode { branch: BranchId, node: NodeId },
    #[error("junction {junction}: unknown node {node}")]
    UnknownJunctionNode { junction: String, node: NodeId },
    #[error("buildSolverContext: junction {junction} inlet references missing branch \"{branch}\"")]
    JunctionMissingBranch { junction: String, branch: BranchId },
    /// The model fails semantic validation (`validate::validate_network`).
    /// The solve entry points refuse it: several invalid models converge to
    /// a non-physical state instead of failing, e.g. a reacting junction
    /// without `settings.kineticEnergy` has no energy row for its CEA closure
    /// to replace and settles at the mixing temperature of its inlets.
    #[error("the model failed validation: {}", issue_list(.issues))]
    InvalidModel { issues: Vec<ValidationIssue> },
    /// A formula-bound conductor `k` reached the solver unresolved.
    #[error("unresolved formula parameter {{ expr: {expr:?} }} reached the solver")]
    UnresolvedFormula { expr: String },
    /// A branch's component is not the type its [`MomentumClosure`] says: the
    /// branch was built by hand with an inconsistent `closure`.
    #[error("branch {branch}: classified as {closure:?} but its component is a different type")]
    ClosureComponentMismatch {
        branch: BranchId,
        closure: MomentumClosure,
    },

    /// A heat-exchanger stream runs into a boundary node: its duty has no
    /// energy row to enter.  Validation rejects a drawn outlet at a boundary;
    /// this is the flow-reversed case it cannot see.
    #[error(
        "heat exchanger {exchanger}: stream {stream} flows into boundary node {node} (its flow is reversed), so its duty of {} W has no internal node to enter; give the stream an internal node on that end or fix its flow direction",
        js_number_to_string(*.duty)
    )]
    HxDutyIntoBoundary {
        exchanger: BranchId,
        stream: BranchId,
        node: NodeId,
        duty: f64,
    },

    /// A realMixture node discharges into an internal node of a pure
    /// component fluid, which has no composition to receive it.  Validation
    /// allows the branch (flow from the component into the mixture is the
    /// pressurization case); this is the reversed flow it cannot see.
    #[error(
        "branch {branch}: the realMixture of node {from} flows into node {node} of pure fluid \"{fluid}\" ({} kg/s), which cannot hold a mixture; make {node} a boundary (a sink) or a node of the mixture, or fix the flow direction",
        js_number_to_string(*.mdot)
    )]
    MixtureIntoPureNode {
        branch: BranchId,
        from: NodeId,
        node: NodeId,
        fluid: String,
        mdot: f64,
    },

    /// A tank's pressure reached the critical pressure of its fluid, where
    /// liquid and vapor are no longer distinct and the tank has no liquid
    /// surface.
    #[error(
        "tank {tank}: pressure {} Pa is at or above the critical pressure of its fluid; a two-zone tank needs a liquid surface",
        js_number_to_string(*.p)
    )]
    TankSupercritical { tank: TankId, p: f64 },
    /// The natural-convection law at an unstable side of a tank's surface
    /// met a Prandtl number outside the range of its turbulent form.
    #[error(
        "tank {tank}: the zone {} its liquid surface is unstable at a Prandtl number of {}, outside 0.024–2000, the range of the naturalConvection law (Lienhard eq. 8.35); give that side a constant coefficient",
        side.as_str(),
        js_number_to_string(*pr)
    )]
    TankSurfacePrandtl {
        tank: TankId,
        side: ZoneSide,
        pr: f64,
    },
    /// The liquid of a tank with a non-condensable gas reached its lower
    /// fill limit: its outlets would take ullage gas into a zone and a line
    /// of one fluid, which cannot hold the gas.
    #[error(
        "tank {tank}: the liquid reached its lower fill limit and the outlets would ingest {} kg/s of ullage gas with \"{gas}\" in it; a zone of one fluid cannot hold it (lower the fill limit or end the run before)",
        js_number_to_string(*.mdot)
    )]
    TankIngestsMixture {
        tank: TankId,
        gas: String,
        mdot: f64,
    },

    #[error("Transient simulation requires settings.dt > 0")]
    NonPositiveDt,
    #[error("Transient simulation requires settings.endTime > 0")]
    NonPositiveEndTime,
    #[error("adaptive time stepping requires settings.adaptive")]
    MissingAdaptiveSettings,

    /// `k: { timeTable }` has no steady-state meaning.
    #[error(
        "conductor {conductor}: k timeTable requires a transient solve time (no steady-state meaning)"
    )]
    ConductorTimeTableWithoutTime { conductor: ConductorId },
    /// `cp: { timeTable }` has no steady-state meaning.
    #[error(
        "solid node {node}: cp timeTable requires a transient solve time (no steady-state meaning)"
    )]
    SolidTimeTableWithoutTime { node: NodeId },
    /// Radiation is the T⁴ law, handled explicitly by both callers of
    /// `conductance`, never as a linear conductance.
    #[error("conductor {conductor}: getConductance is undefined for kind \"radiation\"")]
    RadiationConductance { conductor: ConductorId },
    /// A heat-pipe conductor cannot be resolved.
    #[error("conductor {conductor}: {source}")]
    HeatPipe {
        conductor: ConductorId,
        source: HeatPipeError,
    },
    /// A heat-pipe or thermoelectric conductor reached the linear-conductance
    /// path, which only conduction and convection take.
    #[error("conductor {conductor}: no linear conductance for this conductor kind")]
    NoLinearConductance { conductor: ConductorId },

    /// Transient energy storage was evaluated without the previous step's
    /// state.
    #[error("transient storage without prevState")]
    MissingPrevState,
    /// The previous step's state has no node enthalpies (a real-fluid
    /// transient needs them).
    #[error("prevState carries no enthalpy")]
    PrevStateWithoutEnthalpy,

    /// A solver-internal consistency check failed: a precondition the
    /// caller guarantees (a cached property that must exist, a capability
    /// the fluid model must report).  A bug, not a user error.
    #[error("{0}")]
    Invariant(&'static str),
}

pub type SolverResult<T> = Result<T, SolverError>;

/// The validation messages of [`SolverError::InvalidModel`], one sentence
/// list.
fn issue_list(issues: &[ValidationIssue]) -> String {
    issues
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// How the momentum row of a branch is closed.  The answer is a static property
/// of the component, so it is classified once at context build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MomentumClosure {
    /// `ṁ − ṁ_imposed(t)` (FlowSource).
    FlowSource,
    /// The homogeneous-equilibrium flow law in pressure units when the
    /// high-pressure node is two-phase, the Y-factor closure in pressure
    /// units when its fluid supplies κ; otherwise the Bernoulli ΔP row
    /// (Orifice).
    Orifice,
    /// The homogeneous-equilibrium flow law in pressure units when the
    /// high-pressure node is two-phase; otherwise the ΔP row of its
    /// Bernoulli drop (Valve).
    Valve,
    /// `ṁ − ṁ_venturi(P_up, P_down, T_up)` (CavitatingVenturi).
    CavitatingVenturi,
    /// `P_down − softmin(P_set, P_up − ΔP)` (Regulator).
    Regulator,
    /// `ṁ − sgn(ΔP)·ṁ_injector(P_hi, h_hi, P_lo)` (Injector).
    Injector,
    /// `ṁ − sgn(ΔP)·ṁ_nozzle(P_hi, T_hi or h_hi, P_lo)` (Nozzle).
    Nozzle,
    /// `ṁ − sgn(ΔP)·ṁ_turbine(P_hi, T_hi, P_lo, N)` (Turbine).
    Turbine,
    /// `ṁ − ṁ_map(P_from, T_from, P_to/P_from, N)` (Compressor).
    Compressor,
    /// `P_from − P_to − ΔP − accel − inertia`.
    PressureDrop,
}

impl MomentumClosure {
    /// The classification of a branch component, made once at context build
    /// (`SolverBranch::closure`).  This is the ONLY place that maps a concrete
    /// component type to its closure; the typed accessors on [`SolverBranch`]
    /// (`flow_source`, `orifice`, `cavitating_venturi`, `regulator`) are its
    /// inverse, so the kernel never repeats a downcast the classifier already
    /// made.
    pub fn classify(component: &dyn BranchComponent) -> Self {
        let any = component.as_any();
        if any.is::<FlowSource>() {
            MomentumClosure::FlowSource
        } else if any.is::<Orifice>() {
            MomentumClosure::Orifice
        } else if any.is::<Valve>() {
            MomentumClosure::Valve
        } else if any.is::<CavitatingVenturi>() {
            MomentumClosure::CavitatingVenturi
        } else if any.is::<Regulator>() {
            MomentumClosure::Regulator
        } else if any.is::<Injector>() {
            MomentumClosure::Injector
        } else if any.is::<Nozzle>() {
            MomentumClosure::Nozzle
        } else if any.is::<Turbine>() {
            MomentumClosure::Turbine
        } else if any.is::<Compressor>() {
            MomentumClosure::Compressor
        } else {
            MomentumClosure::PressureDrop
        }
    }
}

/// One branch resolved to solver indices.
#[derive(Debug)]
pub struct SolverBranch {
    pub id: BranchId,
    pub from: NodeId,
    pub to: NodeId,
    /// Node indices of the two endpoints.
    pub from_idx: usize,
    pub to_idx: usize,
    pub component: Box<dyn BranchComponent>,
    pub inertia: Option<bool>,
    pub closure: MomentumClosure,
    /// `(L, A)` of a `Pipe`/`HeatedPipe` with `inertia: true`.
    pub pipe_inertia: Option<(f64, f64)>,
    /// Phase-selective outflow per end (`Branch::draw`; see `solver::draw`).
    pub draw: BranchDraw,
}

/// Flow area \[m²\] of a component, or NaN when it has none — the same
/// deliberate NaN as [`StepState::h_or_nan`], so an areal formula applied to an
/// arealess component poisons the result rather than reading as zero area.
pub fn area_or_nan(component: &dyn BranchComponent) -> f64 {
    component.area().unwrap_or(f64::NAN)
}

impl SolverBranch {
    /// The concrete component of a branch classified as `closure`.  The
    /// classification ([`MomentumClosure::classify`]) guarantees the downcast
    /// succeeds; a mismatch can only mean a branch was built by hand with an
    /// inconsistent `closure`, and is reported as an error rather than a panic.
    fn typed_component<T: 'static>(&self, closure: MomentumClosure) -> SolverResult<&T> {
        self.component.as_any().downcast_ref::<T>().ok_or_else(|| {
            SolverError::ClosureComponentMismatch {
                branch: self.id.clone(),
                closure,
            }
        })
    }

    /// The component of a [`MomentumClosure::FlowSource`] branch.
    pub fn flow_source(&self) -> SolverResult<&FlowSource> {
        self.typed_component(MomentumClosure::FlowSource)
    }

    /// The component of a [`MomentumClosure::Orifice`] branch.
    pub fn orifice(&self) -> SolverResult<&Orifice> {
        self.typed_component(MomentumClosure::Orifice)
    }

    /// The component of a [`MomentumClosure::Valve`] branch.
    pub fn valve(&self) -> SolverResult<&Valve> {
        self.typed_component(MomentumClosure::Valve)
    }

    /// The component of a [`MomentumClosure::CavitatingVenturi`] branch.
    pub fn cavitating_venturi(&self) -> SolverResult<&CavitatingVenturi> {
        self.typed_component(MomentumClosure::CavitatingVenturi)
    }

    /// The component of a [`MomentumClosure::Regulator`] branch.
    pub fn regulator(&self) -> SolverResult<&Regulator> {
        self.typed_component(MomentumClosure::Regulator)
    }

    /// The component of a [`MomentumClosure::Injector`] branch.
    pub fn injector(&self) -> SolverResult<&Injector> {
        self.typed_component(MomentumClosure::Injector)
    }

    /// The component of a [`MomentumClosure::Nozzle`] branch.
    pub fn nozzle(&self) -> SolverResult<&Nozzle> {
        self.typed_component(MomentumClosure::Nozzle)
    }

    /// The component of a [`MomentumClosure::Turbine`] branch.
    pub fn turbine(&self) -> SolverResult<&Turbine> {
        self.typed_component(MomentumClosure::Turbine)
    }

    /// The component of a [`MomentumClosure::Compressor`] branch.
    pub fn compressor(&self) -> SolverResult<&Compressor> {
        self.typed_component(MomentumClosure::Compressor)
    }
}

/// The closure a reacting junction installs at its node.
pub enum JunctionClosure {
    /// The node's energy row is replaced by `h = η·h(T0)` from the
    /// thermochemistry model; the step driver Picard-lags the product
    /// continuum's ideal-gas params from the model.
    Thermochemistry {
        model: Box<dyn CombustionModel>,
        /// Combustion efficiency applied to the model's adiabatic T0.
        efficiency: f64,
    },
    /// A burner: fuel enters the node as a source of mass and enthalpy; the
    /// node keeps its ordinary rows, and the step driver Picard-lags the
    /// product fluid's fuel–air ratio.
    FuelAir(FuelAirSource),
}

/// The fuel a `fuelAir` junction adds at its node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FuelAirSource {
    /// Fuel mass flow \[kg/s\].
    pub fuel_flow: f64,
    /// Lower heating value \[J/kg\].
    pub lower_heating_value: f64,
    /// Combustion efficiency η.
    pub efficiency: f64,
    /// Sensible enthalpy of the fuel relative to 298.15 K \[J/kg\].
    pub fuel_enthalpy: f64,
}

impl FuelAirSource {
    /// Enthalpy the fuel carries into the node on the sensible datum of the
    /// thermally perfect gas \[J/kg\]: `η·LHV + h_f`.
    pub fn enthalpy(&self) -> f64 {
        self.efficiency * self.lower_heating_value + self.fuel_enthalpy
    }

    /// Enthalpy flow into the node \[W\].
    pub fn enthalpy_rate(&self) -> f64 {
        self.fuel_flow * self.enthalpy()
    }
}

/// One reacting junction resolved to solver indices.
pub struct SolverJunctionEntry {
    pub id: String,
    /// Internal product node whose rows carry the closure.
    pub node_id: NodeId,
    pub node_idx: usize,
    /// Inlet branch indices per reactant role (per-role |ṁ| sums feed the
    /// model), in config order.
    pub role_branches: IndexMap<String, Vec<usize>>,
    /// All inlet branch indices — these branches join unlike fluids, so the
    /// kernel keeps their momentum closure on the UPSTREAM (reactant) density
    /// only.
    pub inlet_branch_idx: HashSet<usize>,
    pub closure: JunctionClosure,
    /// Named fluid (config.fluids key) of the product continuum, whose model
    /// instance is swapped in the fluid assignment between outer iterations.
    pub product_fluid_name: String,
}

impl SolverJunctionEntry {
    /// The thermochemistry model and efficiency of an energy-row closure.
    pub fn thermochemistry(&self) -> Option<(&dyn CombustionModel, f64)> {
        match &self.closure {
            JunctionClosure::Thermochemistry { model, efficiency } => {
                Some((model.as_ref(), *efficiency))
            }
            JunctionClosure::FuelAir(_) => None,
        }
    }

    /// The fuel source of a burner.
    pub fn fuel_source(&self) -> Option<&FuelAirSource> {
        match &self.closure {
            JunctionClosure::FuelAir(f) => Some(f),
            JunctionClosure::Thermochemistry { .. } => None,
        }
    }
}

impl std::fmt::Debug for SolverJunctionEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SolverJunctionEntry")
            .field("id", &self.id)
            .field("node_id", &self.node_id)
            .field("role_branches", &self.role_branches)
            .field("fuel_source", &self.fuel_source())
            .field("product_fluid_name", &self.product_fluid_name)
            .finish_non_exhaustive()
    }
}

/// A temperature endpoint of a conductor: `state.solidT.get(id) ??
/// state.nodeT.get(id) ?? 300`, resolved once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempRef {
    /// Index into `config.solidNodes` (solid or ambient).
    Solid(usize),
    /// Fluid node index.
    Fluid(usize),
    /// Neither (the 300 K fallback).
    Missing,
}

impl TempRef {
    pub fn temperature(self, state: &StepState) -> f64 {
        match self {
            TempRef::Solid(i) => state.solid_t[i],
            TempRef::Fluid(i) => state.node_t[i],
            TempRef::Missing => 300.0,
        }
    }
}

/// Conductor kinds with their resolved numbers.
#[derive(Debug, Clone)]
pub enum ConductorKind {
    Conduction {
        /// Constant k (`typeof type.k === "number"`); `None` when the k is a
        /// curve (see `k_curve` / `k_time_curve`).
        k: Option<f64>,
        area: f64,
        length: f64,
    },
    Convection {
        h: Option<f64>,
        area: f64,
        has_correlation: bool,
    },
    Radiation {
        emissivity: f64,
        area: f64,
        view_factor: f64,
    },
    HeatPipe(Box<HeatPipeModel>),
    Thermoelectric(Box<ThermoelectricModel>),
}

#[derive(Debug, Clone)]
pub struct ConductorEntry {
    pub id: ConductorId,
    pub from: NodeId,
    pub to: NodeId,
    pub from_ref: TempRef,
    pub to_ref: TempRef,
    pub kind: ConductorKind,
    /// Resolved T-dependent k curve (conduction only).  `None` ⇔ constant k.
    pub k_curve: Option<PiecewiseLinearProperty>,
    /// Resolved TIME-dependent k curve (conduction only, `{ timeTable }`
    /// spec — transient mode).  The conductance for a candidate step uses the
    /// constant value k(t_end) (backward Euler).
    pub k_time_curve: Option<PiecewiseLinearProperty>,
    /// The convection conductor as the correlation layer sees it.
    pub correlation_conductor: Option<CorrelationConductor>,
}

impl ConductorEntry {
    /// Transfer area \[m²\] of any conductor kind: the evaporator outer
    /// surface of a heat pipe; NaN for a thermoelectric module, which
    /// reports no heat flux.
    pub fn area(&self) -> f64 {
        match &self.kind {
            ConductorKind::Conduction { area, .. }
            | ConductorKind::Convection { area, .. }
            | ConductorKind::Radiation { area, .. } => *area,
            ConductorKind::HeatPipe(hp) => hp.evaporator_area(),
            ConductorKind::Thermoelectric(_) => f64::NAN,
        }
    }

    pub fn is_convection(&self) -> bool {
        matches!(self.kind, ConductorKind::Convection { .. })
    }

    /// Literal `type.h` of a convection conductor.
    pub fn literal_h(&self) -> Option<f64> {
        match self.kind {
            ConductorKind::Convection { h, .. } => h,
            _ => None,
        }
    }
}

/// A fluid node with its resolved numbers.
#[derive(Debug, Clone)]
pub struct SolverNode {
    pub id: NodeId,
    pub kind: NodeKind,
    /// Column of the node's pressure (= index among internal nodes).
    pub internal: Option<usize>,
    /// `node.volume ?? 0`.
    pub volume: f64,
    /// `node.pressure` (resolved).
    pub pressure: Option<f64>,
    pub temperature: Option<f64>,
    pub quality: Option<f64>,
    pub heat_input: Option<f64>,
    /// `(initialGasVolume, polytropicIndex)`.
    pub gas_cushion: Option<(f64, f64)>,
    /// The resolved persisted node.
    pub config: FluidNode,
}

/// A solid or ambient node with its resolved numbers.
#[derive(Debug, Clone)]
pub struct SolverSolidNode {
    pub id: NodeId,
    pub ambient: bool,
    pub mass: Option<f64>,
    /// Constant cp (`typeof node.cp === "number"`).
    pub cp_const: Option<f64>,
    pub heat_input: Option<f64>,
    /// Resolved solid-liquid phase change.
    pub phase_change: Option<PhaseChangeModel>,
    pub config: SolidNode,
}

/// Per-node fluid lookup in the shape the correlation layer expects.
impl crate::correlations::NodeFluidLookup for FluidAssignment<SharedFluid> {
    fn node_fluid(&self, node_id: &str) -> Option<&SharedFluid> {
        self.node(node_id).ok()
    }
}

/// A `realMixture` named fluid of the network.
#[derive(Debug, Clone)]
pub struct SolverMixture {
    /// Its key in `fluids`.
    pub name: String,
    pub mixture: Arc<DaltonMixture>,
    /// The `fluids` keys of its components, in component order: the keys of
    /// every composition record of its nodes.
    pub components: Vec<String>,
    /// The components the network can hold, in component order
    /// ([`super::mixture::present_components`]).  Every other component
    /// is identically zero for the whole run: it has no mass-fraction
    /// column, and its Y is 0.0 exactly.  The first `len − 1` are the
    /// free fractions of a node's columns, the last is implied.
    pub present: Vec<usize>,
}

impl SolverMixture {
    /// The full composition Y_1 … Y_N from the free fractions of a node's
    /// mass-fraction columns: the free fractions at their components, the
    /// implied last present component 1 − Σ free (subtracted in column
    /// order, as [`super::mixture::implied_last`]), and 0 for every absent
    /// component.
    pub fn compose<S: crate::scalar::Scalar>(&self, free: &[S]) -> Vec<S> {
        let mut y = vec![S::constant(0.0); self.components.len()];
        let mut last = S::constant(1.0);
        for (&c, &v) in self.present.iter().zip(free) {
            y[c] = v;
            last -= v;
        }
        if let Some(&c) = self.present.get(free.len()) {
            y[c] = last;
        }
        y
    }
}

pub struct SolverContext {
    /// The network default fluid.
    pub fluid: SharedFluid,
    /// Per-node/per-branch fluid lookup (`fluidAssignment`).
    pub fluid_assignment: FluidAssignment<SharedFluid>,
    /// `fluid_assignment.node(id)` tabulated by node index (refreshed when a
    /// junction swaps its product gas).
    pub node_fluid: Vec<SharedFluid>,
    /// `fluid_assignment.branch(id)` tabulated by branch index.
    pub branch_fluid: Vec<SharedFluid>,
    pub mixture_fluid: Option<IdealGasMixture>,
    /// True when ANY fluid in the network (default or a named extra) is
    /// realFluid.  Gates the global numerics strategy — extended transient
    /// [P, ṁ, h] system, PTC, trust region — conservatively for the whole
    /// network; per-node property access and state publishing dispatch on
    /// the node fluid's `capabilities()` instead.
    pub is_real_fluid: bool,
    pub has_species: bool,
    /// settings.momentumFlux.
    pub momentum_flux: bool,
    /// settings.momentumFluxScheme (default "upwind").
    pub momentum_flux_scheme: MomentumFluxScheme,
    /// settings.kineticEnergy.
    pub kinetic_energy: bool,
    pub species_names: Vec<String>,
    pub reactions: Option<Vec<ArrheniusReaction>>,
    /// Fluid nodes in config order.
    pub nodes: Vec<SolverNode>,
    pub node_index: HashMap<NodeId, usize>,
    /// Node indices of the internal nodes, in config order (pressure column
    /// order).
    pub internal_nodes: Vec<usize>,
    pub boundary_nodes: Vec<usize>,
    pub internal_ids: Vec<NodeId>,
    pub boundary_ids: Vec<NodeId>,
    pub branches: Vec<SolverBranch>,
    pub branch_index: HashMap<BranchId, usize>,
    pub n_int: usize,
    pub n_branch: usize,
    /// Static branch incidence: per node index, the indices of the branches
    /// that touch it, ascending.  A branch whose two endpoints are the same
    /// node appears ONCE.  Ascending branch order is part of the contract: it
    /// preserves the accumulation order of the full-branch scans it replaces,
    /// so the sums are unchanged bit-for-bit.
    pub incident_branches: Vec<Vec<usize>>,
    /// Static convection incidence: per FLUID node index, the convection
    /// conductors (indices into `conductors`) that touch it, in `conductors`
    /// order.
    pub convection_conductors: Vec<Vec<usize>>,
    // Thermal subsystem
    /// Every solid node (solid and ambient) in config order.
    pub solid_nodes: Vec<SolverSolidNode>,
    pub solid_node_index: HashMap<NodeId, usize>,
    /// Non-ambient solid nodes: their index into `solid_nodes`, in config
    /// order (the thermal Newton's unknown order).
    pub solid_ids: Vec<NodeId>,
    pub solid_unknowns: Vec<usize>,
    /// `solid_nodes` index → thermal unknown index (non-ambient only).
    pub solid_index: Vec<Option<usize>>,
    pub conductors: Vec<ConductorEntry>,
    pub n_solid: usize,
    /// Resolved T-dependent cp curves per solid node (by `solid_nodes` index).
    pub solid_cp_curves: Vec<Option<PiecewiseLinearProperty>>,
    /// Resolved TIME-dependent cp curves per solid node.
    pub solid_cp_time_curves: Vec<Option<PiecewiseLinearProperty>>,
    /// Resolved closure-correlation constants.
    pub closure_params: ResolvedClosureParams,
    /// Retry-cascade tier that converged the most recent hard step.
    pub last_good_cascade_tier: Option<usize>,
    /// The correlation layer's context, OWNED here: it carries the darrHartwig
    /// latch, the ttWf accepted-step state and the fluid-front state, all
    /// FROZEN within a time step and advanced only at step acceptance
    /// (`update_conductor_latches` / `update_fluid_front_states`).
    pub corr: CorrelationCtx,
    /// True when any convection conductor carries a correlation (the h map
    /// then needs the full correlation state).
    pub any_correlation: bool,
    /// The convection conductors as the correlation layer sees them, in
    /// `conductors` order.
    pub corr_conductors: Vec<CorrelationConductor>,
    /// Capillary-network state.  Present ONLY when the network has
    /// capillaryChannel branches.
    pub capillary: Option<CapillaryNetwork>,
    /// Controller actuation overrides keyed by node id (applied by
    /// `apply_boundary_conditions` after the base schedules; `heat_input_of`
    /// reads the heat-input overrides).
    pub boundary_pressure_override: HashMap<NodeId, f64>,
    pub boundary_temperature_override: HashMap<NodeId, f64>,
    pub heat_input_override: HashMap<NodeId, f64>,
    /// Reacting junctions resolved to solver indices.
    pub junctions: Vec<SolverJunctionEntry>,
    /// Heat exchangers resolved to branch indices, in branch order.
    pub heat_exchangers: Vec<SolverHeatExchanger>,
    /// Turbine and compressor branch indices, in branch order.
    pub turbomachines: Vec<usize>,
    /// Pump branch indices, in branch order.  Their work enters the energy
    /// row of the node each discharges into
    /// ([`Pump::power_into_fluid`](crate::components::Pump::power_into_fluid)).
    pub pumps: Vec<usize>,
    /// Shafts resolved to branch indices, in config order.
    pub shafts: Vec<super::turbomachinery::SolverShaft>,
    /// True when the network declares named fluids (the live named-model map
    /// backing `fluid_assignment`).
    pub has_named_fluids: bool,
    /// Moving-boundary interfaces, in config order (their displacements are
    /// the last unknowns of the Newton vector).
    pub interfaces: Vec<super::interfaces::SolverInterface>,
    /// Per node index: the volume law of a variable-volume node (wall
    /// compliance or an interface); `None` keeps the constant `volume`.
    pub volume_laws: Vec<Option<super::interfaces::VolumeLaw>>,
    /// The `realMixture` named fluids that some node holds.
    pub mixtures: Vec<SolverMixture>,
    /// Per node index: its entry of `mixtures`, for a node of a mixture.
    pub node_mixture: Vec<Option<usize>>,
    /// Per node index: the `fluids` key of the node's fluid (`""` for the
    /// default fluid).
    pub node_fluid_key: Vec<String>,
    /// Per node index: the initial composition of a mixture node, in
    /// component order.
    pub mixture_y0: Vec<Option<Vec<f64>>>,
    /// Two-zone tanks, in config order.  Their internal interfaces follow
    /// the user interfaces in `interfaces`.
    pub tanks: Vec<super::tanks::SolverTank>,
}

impl std::fmt::Debug for SolverContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SolverContext")
            .field("is_real_fluid", &self.is_real_fluid)
            .field("n_int", &self.n_int)
            .field("n_branch", &self.n_branch)
            .field("n_solid", &self.n_solid)
            .finish_non_exhaustive()
    }
}

/// A heat exchanger: its own branch and the branch of the other stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SolverHeatExchanger {
    /// The `heatExchanger` branch ("this" stream).
    pub branch: usize,
    /// The `otherBranch` ("other" stream).
    pub other: usize,
}

impl SolverContext {
    /// Whether node energies are unknowns of the Newton system in the modes
    /// that otherwise update them segregatedly: settings.kineticEnergy, or a
    /// heat exchanger, whose duty couples two streams' energy rows and
    /// converges only when both are solved together, or a turbine or
    /// compressor, whose shaft work sets its outlet enthalpy.
    pub fn coupled_energy(&self) -> bool {
        // A mixture node's energy row is coupled to its species rows through
        // ρ(P, h, Y) and u(P, h, Y), so the energy is solved with them.
        self.kinetic_energy
            || !self.mixtures.is_empty()
            || !self.heat_exchangers.is_empty()
            || !self.turbomachines.is_empty()
            || self.junctions.iter().any(|j| j.fuel_source().is_some())
    }

    /// Fuel–air ratio of a burner's products at branch flows `mdot(j)`
    /// \[kg/s\]: the inlet streams (air, or lean products at their own
    /// ratio f) carry ṁ/(1+f) of air and ṁ·f/(1+f) of burnt fuel, and the
    /// burner adds ṁ_f.  Not clamped to stoichiometric.  `None` while no
    /// air flows in.
    pub fn burner_fuel_air_ratio(
        &self,
        jn: &SolverJunctionEntry,
        fuel: &FuelAirSource,
        mdot: impl Fn(usize) -> f64,
    ) -> Option<f64> {
        let mut air = 0.0;
        let mut burnt = fuel.fuel_flow;
        for idxs in jn.role_branches.values() {
            for &j in idxs {
                let m = mdot(j).abs();
                let up = self.branches[j].from_idx;
                let f = self.node_fluid[up]
                    .as_any()
                    .downcast_ref::<ThermallyPerfectGas>()
                    .map_or(0.0, ThermallyPerfectGas::fuel_air_ratio);
                air += m / (1.0 + f);
                burnt += m * f / (1.0 + f);
            }
        }
        (air > 1e-12).then_some(burnt / air)
    }

    /// The fuel a burner junction adds at fluid node `node`.
    pub fn fuel_source_of_node(&self, node: usize) -> Option<&FuelAirSource> {
        self.junctions
            .iter()
            .find(|j| j.node_idx == node)
            .and_then(SolverJunctionEntry::fuel_source)
    }

    /// The component of heat exchanger `k`.
    pub fn heat_exchanger(&self, k: usize) -> &crate::components::HeatExchanger {
        self.branches[self.heat_exchangers[k].branch]
            .component
            .as_any()
            .downcast_ref()
            .expect("heat_exchangers lists heatExchanger branches only")
    }

    /// Node index of a fluid node id.  The lookups take a [`NodeId`] or its
    /// text; a [`BranchId`] or [`ConductorId`] does not compile.
    pub fn node_idx<Q>(&self, id: &Q) -> Option<usize>
    where
        NodeId: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.node_index.get(id).copied()
    }

    /// Pressure column of a node (internal nodes only).
    pub fn internal_index<Q>(&self, id: &Q) -> Option<usize>
    where
        NodeId: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.node_idx(id).and_then(|i| self.nodes[i].internal)
    }

    /// Index into `solid_nodes`.
    pub fn solid_idx<Q>(&self, id: &Q) -> Option<usize>
    where
        NodeId: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.solid_node_index.get(id).copied()
    }

    /// Effective heat input \[W\] of a fluid node: the controller override
    /// when one has been written, else the configured base value
    /// (`heatInputOf`).
    pub fn heat_input_of_node(&self, node: usize) -> f64 {
        let n = &self.nodes[node];
        if let Some(v) = self.heat_input_override.get(&n.id) {
            return *v;
        }
        n.heat_input.unwrap_or(0.0)
    }

    /// [`heat_input_of_node`](Self::heat_input_of_node) for a solid node.
    pub fn heat_input_of_solid(&self, solid: usize) -> f64 {
        let n = &self.solid_nodes[solid];
        if let Some(v) = self.heat_input_override.get(&n.id) {
            return *v;
        }
        n.heat_input.unwrap_or(0.0)
    }

    /// Re-tabulate `node_fluid` / `branch_fluid` (and the correlation
    /// layer's lookup) after a named fluid model was swapped.  A mixture
    /// node keeps its own composition adapter, and a branch out of one the
    /// adapter of its from node.
    pub fn refresh_fluid_tables(&mut self) {
        for (i, n) in self.nodes.iter().enumerate() {
            if self.node_mixture[i].is_some() {
                continue;
            }
            if let Ok(f) = self.fluid_assignment.node(n.id.as_str()) {
                self.node_fluid[i] = f.clone();
            }
        }
        for (j, b) in self.branches.iter().enumerate() {
            if self.node_mixture[b.from_idx].is_some() {
                continue;
            }
            if let Ok(f) = self.fluid_assignment.branch(b.id.as_str()) {
                self.branch_fluid[j] = f.clone();
            }
        }
        self.corr.fluid_assignment = Some(Arc::new(self.fluid_assignment.clone()));
    }
}

impl SolverContext {
    /// The mixture of `node` and its entry, for a node of a mixture.
    #[inline]
    pub fn mixture_of(&self, node: usize) -> Option<&SolverMixture> {
        self.node_mixture[node].map(|m| &self.mixtures[m])
    }

    /// The mass fractions of mixture node `node` in `state`, in component
    /// order (`None` for a node of a pure fluid).
    pub fn mixture_y(&self, state: &StepState, node: usize) -> Option<Vec<f64>> {
        let mix = self.mixture_of(node)?;
        let rec = state.node_y[node].as_deref();
        Some(
            mix.components
                .iter()
                .map(|c| rec.and_then(|r| r.get(c)).copied().unwrap_or(0.0))
                .collect(),
        )
    }

    /// The component index of pure-fluid `node`'s fluid in mixture `m`.
    pub fn component_in(&self, m: usize, node: usize) -> Option<usize> {
        if self.node_mixture[node].is_some() {
            return None;
        }
        let key = &self.node_fluid_key[node];
        self.mixtures[m].components.iter().position(|c| c == key)
    }

    /// The composition record of a mixture `m` with mass fractions `y`.
    pub fn mixture_record(&self, m: usize, y: &[f64]) -> Arc<MassFractions> {
        Arc::new(
            self.mixtures[m]
                .components
                .iter()
                .cloned()
                .zip(y.iter().copied())
                .collect(),
        )
    }

    /// The fluid model of `node` at its composition in `state`: the
    /// [`MixtureAtComposition`](crate::fluids::MixtureAtComposition) adapter
    /// for a mixture node, else `node_fluid`.
    pub fn fluid_of(&self, state: &StepState, node: usize) -> SolverResult<SharedFluid> {
        let (Some(m), Some(y)) = (self.node_mixture[node], self.mixture_y(state, node)) else {
            return Ok(self.node_fluid[node].clone());
        };
        Ok(Arc::new(self.mixtures[m].mixture.at_composition(&y)?))
    }
}

/// The complete mutable solution state at one point in time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StepState {
    pub node_p: Vec<f64>,
    pub node_t: Vec<f64>,
    pub node_rho: Vec<f64>,
    pub node_mu: Vec<f64>,
    pub node_h: Option<Vec<f64>>,
    pub node_quality: Option<Vec<Option<f64>>>,
    pub node_phase: Option<Vec<Option<FluidPhase>>>,
    /// Composition records, shared by reference (the outer loop replaces a
    /// node's whole record instead of mutating it).
    pub node_y: Vec<Option<Arc<MassFractions>>>,
    pub mdots: Vec<f64>,
    /// Temperatures of every solid node (solid and ambient), `solid_nodes`
    /// order.
    pub solid_t: Vec<f64>,
    /// Interface displacements \[m\], `interfaces` order (empty without
    /// interfaces).
    pub iface_x: Vec<f64>,
    /// Interface velocities at the end of the step \[m/s\] (0 on a stop).
    pub iface_v: Vec<f64>,
    /// Separation, rain-out and gas-ingestion flow of every tank \[kg/s\],
    /// `tanks` order (empty without tanks).
    pub tank_flows: Vec<[f64; super::dof_map::TANK_FLOWS]>,
    /// Partial pressure of the gas at the liquid surface of every tank
    /// \[Pa\], `tanks` order: the Newton unknown of a tank with a gas in
    /// its ullage, NaN for a tank of one fluid.
    pub tank_surface_gas_p: Vec<f64>,
}

impl StepState {
    /// `nodeH.get(i)`.
    #[inline]
    pub fn h(&self, i: usize) -> Option<f64> {
        self.node_h.as_ref().map(|v| v[i])
    }

    /// Enthalpy of node `i`, or NaN when the state tracks none.  The NaN is
    /// deliberate and matches the TypeScript reference solver: every arithmetic
    /// expression built on it becomes NaN, so a missing enthalpy poisons the
    /// result (and is caught by the finite checks) instead of silently acting
    /// as 0 J/kg.
    #[inline]
    pub fn h_or_nan(&self, i: usize) -> f64 {
        self.h(i).unwrap_or(f64::NAN)
    }

    #[inline]
    pub fn quality(&self, i: usize) -> Option<f64> {
        self.node_quality.as_ref().and_then(|v| v[i])
    }

    #[inline]
    pub fn phase(&self, i: usize) -> Option<FluidPhase> {
        self.node_phase.as_ref().and_then(|v| v[i])
    }

    /// Overwrite `self` with `src`, reusing the allocations
    /// (`copyStepStateInto`).
    pub fn copy_from(&mut self, src: &StepState) {
        self.clone_from(src);
    }
}

/// `cloneStepState`.
pub fn clone_step_state(state: &StepState) -> StepState {
    state.clone()
}

/// `copyStepStateInto`.
pub fn copy_step_state_into(dst: &mut StepState, src: &StepState) {
    dst.copy_from(src);
}
