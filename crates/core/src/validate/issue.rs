//! The typed form of a semantic validation problem.
//!
//! The validators build [`ValidationIssue`]s; `validate_network` and the other
//! string entry points render them with `Display`, so the user-facing wording
//! (pinned by the TypeScript goldens and the unit tests) lives in one
//! `#[error("...")]` per variant.  Front ends that need to know *what* a
//! message is about (the `.fn` text parser attributes a message to the line of
//! the entity or the singleton field it concerns) ask the issue
//! ([`ValidationIssue::subject`], [`ValidationIssue::field`]) instead of taking
//! the sentence apart again.
//!
//! Typed variants exist for the branch, conductor and controller checks and
//! for the reference and id checks.  The remaining modules (junctions,
//! species, capillary, incompCoolant, solid-property specs, ...) produce
//! [`ValidationIssue::Other`] (no attribution) or [`ValidationIssue::Field`]
//! (attributed to a singleton field line) around their message text.

use std::fmt;

use thiserror::Error;

use crate::schema::{
    BranchId, ComponentKind, ConductorId, ConductorKind, DrawEnd, FluidModelKind, InterfaceId,
    InterfaceKind, NodeId, TankId,
};

/// The kind of document entity an issue can be attributed to.  Each kind has
/// a record line in the `.fn` text (`LineMap` key `"<line_key>:<id>"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Node,
    SolidNode,
    Branch,
    Conductor,
    Group,
    Note,
    Interface,
    Tank,
}

impl EntityKind {
    /// The prefix of this kind's `LineMap` keys in the `.fn` text projection.
    pub fn line_key(self) -> &'static str {
        match self {
            EntityKind::Node => "node",
            EntityKind::SolidNode => "solid",
            EntityKind::Branch => "branch",
            EntityKind::Conductor => "conductor",
            EntityKind::Group => "group",
            EntityKind::Note => "note",
            EntityKind::Interface => "interface",
            EntityKind::Tank => "tank",
        }
    }

    /// The noun of the "Duplicate <noun> id" message.  Fluid and thermal
    /// nodes share one id namespace, hence one noun.
    fn id_noun(self) -> &'static str {
        match self {
            EntityKind::Node | EntityKind::SolidNode => "node",
            other => other.line_key(),
        }
    }
}

/// A singleton field of the document that issues are attributed to (the line
/// of `logic: [...]`, `controllers: [...]`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IssueField {
    Settings,
    Logic,
    Controllers,
    Junctions,
    ComponentLibrary,
    Registers,
    Species,
    Fluids,
    Shafts,
}

impl IssueField {
    /// The persisted field key (the `.fn` text writes `<key>: ...`).
    pub fn key(self) -> &'static str {
        match self {
            IssueField::Settings => "settings",
            IssueField::Logic => "logic",
            IssueField::Controllers => "controllers",
            IssueField::Junctions => "junctions",
            IssueField::ComponentLibrary => "componentLibrary",
            IssueField::Registers => "registers",
            IssueField::Species => "species",
            IssueField::Fluids => "fluids",
            IssueField::Shafts => "shafts",
        }
    }
}

/// What is wrong with a numeric field: the text that follows the field name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamRule {
    Positive,
    NonNegative,
    PositiveIfProvided,
    PositiveFinite,
    NonNegativeFinite,
    FiniteNonNegative,
    Finite,
    /// `[0,1]`
    UnitClosed,
    /// `(0,1]`
    UnitHalfOpen,
    /// `(0,180]`
    AngleDegrees,
    /// `[1,∞)`
    AtLeastOne,
    /// `(0,1)`
    UnitOpen,
    /// `[-90,90]`
    ElevationDegrees,
}

impl fmt::Display for ParamRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ParamRule::Positive => "must be positive",
            ParamRule::NonNegative => "must be non-negative",
            ParamRule::PositiveIfProvided => "must be positive if provided",
            ParamRule::PositiveFinite => "must be a positive finite number",
            ParamRule::NonNegativeFinite => "must be a non-negative finite number",
            ParamRule::FiniteNonNegative => "must be a finite non-negative number",
            ParamRule::Finite => "must be a finite number",
            ParamRule::UnitClosed => "must be in [0,1]",
            ParamRule::UnitHalfOpen => "must be in (0,1]",
            ParamRule::AngleDegrees => "must be in (0,180]",
            ParamRule::AtLeastOne => "must be a finite number of at least 1",
            ParamRule::UnitOpen => "must be in (0,1)",
            ParamRule::ElevationDegrees => "must be in [-90,90]",
        })
    }
}

/// What is wrong with one branch component: the text that follows
/// `"<component label> <branch id> "` in the message.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ComponentProblem {
    #[error("{field} {rule}")]
    Param {
        field: &'static str,
        rule: ParamRule,
    },
    #[error("{field} times must be non-decreasing")]
    ScheduleTimes { field: &'static str },
    #[error("positionSchedule values must be in [0,1]")]
    ValvePositionScheduleValues,
    #[error("fullOpenPressure must exceed crackPressure")]
    FullOpenNotAboveCrack,
    #[error("requires realFluid fluid model with saturation support")]
    NeedsRealFluid,
    #[error("curve must be a non-empty array of [flow, rise] points")]
    PumpCurveEmpty,
    #[error("curve must have monotonically decreasing rise")]
    PumpCurveRiseIncreases,
    #[error("curve flow points must be strictly increasing")]
    PumpCurveFlowNotIncreasing,
    #[error("speed requires ratedSpeed (the speed the curve was measured at)")]
    PumpSpeedNeedsRatedSpeed,
    #[error("lockedRotorK and lockedRotorArea must be given together, with ratedSpeed")]
    PumpLockedRotorIncomplete,
    #[error(
        "speed 0 requires lockedRotorK and lockedRotorArea (a stopped pump is a flow resistance, not an open pipe)"
    )]
    PumpStoppedNeedsLockedRotor,
    #[error(
        "requires an idealGas, thermallyPerfectGas or realFluid fluid model (a compressible expansion)"
    )]
    NeedsCompressibleFluid,
    #[error("points must be an array of at least 2 [mdot, dP] points")]
    DpTableTooShort,
    #[error("points must be finite numbers")]
    DpTableNotFinite,
    #[error("point mdot values must be strictly increasing")]
    DpTableMdotNotIncreasing,
    #[error("kTable must have at least 2 [Re, K] points")]
    KTableTooShort,
    #[error("kTable Re/K values must be finite and non-negative")]
    KTableValuesInvalid,
    #[error("kTable Re values must be strictly increasing")]
    KTableReNotIncreasing,
    #[error("requires positive diameter when kTable is used (Re length scale)")]
    KTableNeedsDiameter,
    #[error("component (library name) must be a non-empty string")]
    LibraryNameEmpty,
    #[error("param \"{key}\" must be a finite number")]
    NonFiniteParam { key: String },
    #[error("otherBranch {other} is not a branch of the network")]
    HxOtherBranchMissing { other: BranchId },
    #[error("otherBranch must name a different branch")]
    HxOtherBranchSelf,
    #[error("otherBranch is empty; name the branch that carries the other stream")]
    HxOtherBranchUnset,
    #[error("otherBranch {other} is itself a heat exchanger")]
    HxOtherBranchIsExchanger { other: BranchId },
    #[error("otherBranch {other} is already the other stream of heat exchanger {by}")]
    HxOtherBranchShared { other: BranchId, by: BranchId },
    #[error("segments must be an integer in [1, {max}]")]
    HxSegmentsRange { max: u32 },
    #[error("segments requires the counterflow or parallelFlow arrangement")]
    HxSegmentsArrangement,
    #[error(
        "outlet node {node} of branch {stream} is a boundary node; the duty needs an internal outlet node"
    )]
    HxOutletBoundary { stream: BranchId, node: NodeId },
    #[error("does not support networks with species transport")]
    HxSpecies,
    #[error("map {detail}")]
    MapInvalid { detail: String },
    #[error("requires a map or a flowModel (ellipse or nozzle)")]
    TurbineNeedsFlowModel,
    #[error(
        "flowModel ellipse requires positive designMassFlow, designInletPressure and designInletTemperature and a designPressureRatio above 1"
    )]
    TurbineEllipseDesign,
    #[error("flowModel nozzle requires a positive nozzleArea")]
    TurbineNozzleArea,
    #[error("requires an efficiency in (0,1] without a map")]
    TurbineEfficiency,
    #[error(
        "meanDiameter and designVelocityRatio must be given together, both positive, without a map"
    )]
    TurbineVelocityRatio,
}

/// What is wrong with a `realMixture` spec: the text after its label.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MixtureSpecProblem {
    #[error("params.{key} is not a realMixture parameter (expected components, mixingRule)")]
    UnknownParam { key: String },
    #[error("params.components must be a non-empty list of named realFluid fluids")]
    Components,
    #[error("component \"{component}\" is not a named realFluid fluid")]
    UnknownComponent { component: String },
    #[error("component \"{component}\" is listed twice")]
    DuplicateComponent { component: String },
    #[error("components \"{first}\" and \"{second}\" are the same substance ({substance})")]
    SameSubstance {
        first: String,
        second: String,
        substance: String,
    },
    #[error("params.mixingRule must be \"dalton\", got {got}")]
    MixingRule { got: String },
}

/// What is wrong with the composition of a `realMixture` node: the text
/// after the node.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MixtureCompositionProblem {
    #[error("needs massFractions or partialPressures (keyed by component name)")]
    Missing,
    #[error("takes massFractions or partialPressures, not both")]
    Both,
    #[error("{field} key \"{key}\" is not a component of the mixture (components: {components})")]
    UnknownKey {
        field: &'static str,
        key: String,
        components: String,
    },
    #[error("{field}.{key} must be a finite non-negative number")]
    Value { field: &'static str, key: String },
    #[error("{field} needs a positive entry")]
    AllZero { field: &'static str },
    #[error("partialPressures needs a temperature")]
    PartialPressuresNeedTemperature,
    #[error("partialPressures sets the pressure (their sum); remove pressure")]
    PartialPressuresWithPressure,
    #[error(
        "partialPressures applies to internal nodes; give a boundary its pressure and massFractions"
    )]
    PartialPressuresOnBoundary,
}

/// One semantic validation problem.  `Display` is the user-facing message.
///
/// New variants may be added as more validators are typed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ValidationIssue {
    // ---- whole document ----
    #[error("No nodes defined")]
    NoNodes,
    #[error("No boundary nodes defined")]
    NoBoundaryNodes,
    #[error("No branches defined")]
    NoBranches,

    // ---- ids and references ----
    #[error("Duplicate {} id: {id}", .entity.id_noun())]
    DuplicateId { entity: EntityKind, id: String },
    #[error("Branch {branch} references missing node: {node}")]
    BranchMissingNode { branch: BranchId, node: NodeId },
    #[error("Conductor {conductor} references missing node: {node}")]
    ConductorMissingNode {
        conductor: ConductorId,
        node: NodeId,
    },
    #[error("Node {node} references unknown group: {group}")]
    NodeUnknownGroup { node: NodeId, group: String },
    #[error("Solid node {node} references unknown group: {group}")]
    SolidNodeUnknownGroup { node: NodeId, group: String },
    #[error("Note {note} references unknown group: {group}")]
    NoteUnknownGroup { note: String, group: String },
    #[error("User component {branch} references unknown componentLibrary entry: {entry}")]
    UnknownLibraryEntry { branch: BranchId, entry: String },

    // ---- branches ----
    #[error("Branch {id} must connect two different fluid nodes")]
    BranchSelfLoop { id: BranchId },
    #[error(
        "Branch {id} connects different fluids (\"{from}\" and \"{to}\"); unlike fluids may only couple through a solid wall or a reacting-junction inlet"
    )]
    BranchFluidMismatch {
        id: BranchId,
        from: String,
        to: String,
    },
    #[error("Branch {id} initialMdot must be a finite number")]
    BranchInitialMdot { id: BranchId },
    #[error(
        "Branch {id} draw.{}: node {node} is a boundary. A boundary holds the state you give it; set its quality to 0 or 1 instead",
        .end.as_str()
    )]
    DrawFromBoundary {
        id: BranchId,
        end: DrawEnd,
        node: NodeId,
    },
    #[error(
        "Branch {id} draw.{}: node {node} holds a {} fluid. A phase can only be drawn from a realFluid node",
        .end.as_str(),
        .model.as_str()
    )]
    DrawNeedsRealFluid {
        id: BranchId,
        end: DrawEnd,
        node: NodeId,
        model: FluidModelKind,
    },
    #[error(
        "Branch {id}: a {} branch cannot draw a phase. Draw through a pipe, restriction, valve, flow source, injector or nozzle",
        .kind.as_str()
    )]
    DrawComponentUnsupported { id: BranchId, kind: ComponentKind },
    #[error("Branch {id} is the other stream of heat exchanger {by} and cannot draw a phase")]
    DrawOnExchangerStream { id: BranchId, by: BranchId },
    #[error("{} {id} {problem}", .kind.issue_label())]
    Component {
        kind: ComponentKind,
        id: BranchId,
        problem: ComponentProblem,
    },
    #[error(
        "Capillary channel {id} requires an incompressible network fluid (the liquid); got {}",
        .model.as_str()
    )]
    CapillaryFluidModel { id: BranchId, model: FluidModelKind },

    // ---- conductors ----
    #[error("Conductor {id} must connect two different nodes")]
    ConductorSelfLoop { id: ConductorId },
    #[error("Conductor {id} {field} {rule}")]
    ConductorParam {
        id: ConductorId,
        field: &'static str,
        rule: ParamRule,
    },
    #[error(
        "Conductor {id}: k timeTable is only supported in transient mode (a time-varying property has no steady-state meaning)"
    )]
    ConductorKTimeTableSteady { id: ConductorId },
    #[error("Conductor {id} {} endpoints must be solid or ambient nodes", .kind.as_str())]
    ConductorEndpointsNotSolid {
        id: ConductorId,
        kind: ConductorKind,
    },
    #[error("Conductor {id} convection must have exactly one fluid endpoint")]
    ConvectionFluidEndpoints { id: ConductorId },
    #[error("Conductor {id} custom correlation param \"{key}\" must be a finite number")]
    CorrelationNonFiniteParam { id: ConductorId, key: String },
    #[error(
        "Conductor {id} correlation {model} needs a saturation curve; an incompCoolant fluid supports dittusBoelter or custom"
    )]
    CorrelationNeedsSaturationCurve {
        id: ConductorId,
        model: &'static str,
    },
    #[error("Conductor {id} correlation requires realFluid fluid model")]
    CorrelationNeedsRealFluid { id: ConductorId },
    #[error("Conductor {id} correlation expression is only supported for the custom model")]
    CorrelationExpressionNotCustom { id: ConductorId },
    #[error("Conductor {id} correlation params are only supported for the custom model")]
    CorrelationParamsNotCustom { id: ConductorId },
    #[error(
        "Conductor {id} darrHartwig correlation requires axialPosition >= 0 (m from pipe inlet)"
    )]
    DarrHartwigAxialPosition { id: ConductorId },
    #[error("Conductor {id} darrHartwig inletLiquidReynolds must be positive if provided")]
    DarrHartwigInletReynolds { id: ConductorId },
    #[error(
        "Conductor {id} ttWf correlation requires transient mode (the wetted-fraction state advances per accepted step)"
    )]
    TtWfNeedsTransient { id: ConductorId },
    #[error("Conductor {id} ttWf correlation requires axialPosition >= 0 (m from pipe inlet)")]
    TtWfAxialPosition { id: ConductorId },
    #[error(
        "Conductor {id} ttWf correlation requires segmentLength > 0 (axial segment length Δz, m)"
    )]
    TtWfSegmentLength { id: ConductorId },
    #[error("Conductor {id} ttWf inletLiquidReynolds must be positive if provided")]
    TtWfInletReynolds { id: ConductorId },
    /// `got` is the value as JavaScript would print it.
    #[error("Conductor {id} ttWf frontEnergyFactor (C_q) must be in [0.25, 4] (got {got})")]
    TtWfFrontEnergyFactor { id: ConductorId, got: String },
    /// `got` is the value as JavaScript would print it.
    #[error("Conductor {id} ttWf rewetHysteresisOffsetK (ΔT_h) must be in [0, 5] K (got {got})")]
    TtWfRewetHysteresisOffset { id: ConductorId, got: String },
    #[error(
        "Conductor {id} ttWf correlation requires a solid (non-ambient) wall endpoint with thermal mass"
    )]
    TtWfWallEndpoint { id: ConductorId },
    #[error("Conductor {id}: fluidFront gate is only supported for the ttWf correlation model")]
    FluidFrontNotTtWf { id: ConductorId },
    #[error("Conductor {id} {field} is required for wick type {wick}")]
    HeatPipeWickField {
        id: ConductorId,
        field: &'static str,
        wick: &'static str,
    },
    #[error(
        "Conductor {id} wallThickness plus wickThickness must leave a vapor core inside outerDiameter"
    )]
    HeatPipeNoVaporCore { id: ConductorId },
    #[error("Conductor {id} wireDiameter must be smaller than the mesh spacing 1/meshNumber")]
    HeatPipeScreenGeometry { id: ConductorId },
    #[error(
        "Conductor {id} thermoelectric needs either seebeck, resistance and conductance, or imax, vmax, deltaTmax and ratedHotTemperature"
    )]
    ThermoelectricParameterSet { id: ConductorId },
    #[error("Conductor {id} deltaTmax must be below ratedHotTemperature")]
    ThermoelectricRatings { id: ConductorId },
    #[error(
        "Conductor {id}: currentSchedule is only supported in transient mode (a time-varying current has no steady-state meaning)"
    )]
    ThermoelectricScheduleSteady { id: ConductorId },
    #[error(
        "Conductor {id} currentSchedule needs at least 2 points with strictly increasing times"
    )]
    ThermoelectricScheduleOrder { id: ConductorId },
    #[error("Solid node {node} phaseChange {field} {rule}")]
    PhaseChangeParam {
        node: NodeId,
        field: &'static str,
        rule: ParamRule,
    },
    #[error("Ambient node {node} cannot have a phaseChange")]
    PhaseChangeOnAmbient { node: NodeId },

    // ---- interfaces and variable-volume nodes ----
    #[error("Interface {interface} references missing node: {node}")]
    InterfaceMissingNode {
        interface: InterfaceId,
        node: NodeId,
    },
    #[error("Interface {id} must connect two different fluid nodes")]
    InterfaceSelfLoop { id: InterfaceId },
    #[error("Interface {id} needs at least one internal node")]
    InterfaceBothBoundary { id: InterfaceId },
    #[error("Interface {id} {field} {rule}")]
    InterfaceParam {
        id: InterfaceId,
        field: &'static str,
        rule: ParamRule,
    },
    #[error("Interface {id}: {field} does not apply to a {} interface", .kind.as_str())]
    InterfaceFieldNotApplicable {
        id: InterfaceId,
        field: &'static str,
        kind: InterfaceKind,
    },
    #[error("Interface {id} needs minPosition < maxPosition with initialPosition between them")]
    InterfaceStroke { id: InterfaceId },
    /// `got` is the value as JavaScript would print it.
    #[error(
        "Interface {id}: node {node} volume must stay positive over the stroke (got {got} m³ at a stop)"
    )]
    InterfaceChamberVolume {
        id: InterfaceId,
        node: NodeId,
        got: String,
    },
    #[error("Interface {id}: internal node {node} must have a positive volume")]
    InterfaceNodeVolume { id: InterfaceId, node: NodeId },
    #[error("Interface {id}: node {node} has a gasCushion; model the gas as its own node instead")]
    InterfaceGasCushion { id: InterfaceId, node: NodeId },
    #[error(
        "Interface {id}: a steady solve needs a springRate or a sealed internal chamber (a node with no branch) to fix the position"
    )]
    InterfaceSteadyUndetermined { id: InterfaceId },
    #[error("Node {node} compliance must be a non-negative finite number")]
    NodeComplianceValue { node: NodeId },
    #[error("Node {node}: compliance is only supported on internal nodes")]
    NodeComplianceBoundary { node: NodeId },
    #[error("Node {node}: compliance and gasCushion cannot be combined")]
    NodeComplianceGasCushion { node: NodeId },
    #[error(
        "Interfaces, tanks and wall compliance do not support species transport or the ttWf fluidFront model"
    )]
    VariableVolumeUnsupported,

    // ---- two-zone tanks ----
    #[error("Tank {tank} references missing node: {node}")]
    TankMissingNode { tank: TankId, node: NodeId },
    #[error("Tank {id}: liquid and ullage must be two different nodes")]
    TankSameNode { id: TankId },
    #[error("Tank {id}: node {node} must be an internal node")]
    TankNodeNotInternal { id: TankId, node: NodeId },
    #[error("Tank {id}: node {node} already belongs to tank {other}")]
    TankNodeShared {
        id: TankId,
        node: NodeId,
        other: TankId,
    },
    #[error("Tank {id}: node {node} must hold a realFluid (it holds a {} fluid)", .model.as_str())]
    TankNeedsRealFluid {
        id: TankId,
        node: NodeId,
        model: FluidModelKind,
    },
    #[error("Tank {id}: liquid and ullage must hold the same fluid")]
    TankFluidMismatch { id: TankId },
    #[error("Tank {id} needs a transient solve (a steady tank has no storage to balance)")]
    TankNeedsTransient { id: TankId },
    #[error("Tank {id}: node {node} {what}; the tank sets its volume")]
    TankNodeVolumeLaw {
        id: TankId,
        node: NodeId,
        what: &'static str,
    },
    #[error("Tank {id} {field} {rule}")]
    TankParam {
        id: TankId,
        field: &'static str,
        rule: ParamRule,
    },
    #[error(
        "Tank {id} fillLimits must satisfy 0 < min < initial fill < max < 1 (initial fill {fill})"
    )]
    TankFillLimits { id: TankId, fill: String },
    #[error(
        "Tank {id} geometry points must be at least 2 finite [fill, interfaceArea, level] rows with fill strictly increasing from 0 to 1, area non-negative and level non-negative and not decreasing"
    )]
    TankTable { id: TankId },
    #[error(
        "Tank {id} geometry: ellipsoidal heads need a positive headHeight, and two heads must fit in the tank volume (straight length {length} m)"
    )]
    TankHeads { id: TankId, length: String },
    #[error("Tank {id} wall band {band}: {what}")]
    TankBand {
        id: TankId,
        band: usize,
        what: String,
    },
    #[error("Tank {id} geometry: headHeight applies to ellipsoidal heads only")]
    TankHeadHeightUnused { id: TankId },
    #[error(
        "Tank {id} interface.{side}: the naturalConvection law needs a sphere, spheroid or verticalCylinder geometry, whose circular surface gives its length scales; a table gives no perimeter"
    )]
    TankNaturalConvectionTable { id: TankId, side: &'static str },
    #[error(
        "Tank {id} accelerationSchedule must be [time, value] pairs with time strictly increasing and values finite and non-negative"
    )]
    TankSchedule { id: TankId },
    #[error("Tank {id}: liquid and ullage must start at the same pressure")]
    TankPressureMismatch { id: TankId },
    #[error(
        "Tank {id} needs an acceleration [m/s²] along its axis or an accelerationSchedule; it has no default (standard gravity is 9.80665)"
    )]
    TankAccelerationMissing { id: TankId },
    #[error("Tank {id}: the ullage's realMixture \"{mixture}\" {what}")]
    TankUllageMixture {
        id: TankId,
        mixture: String,
        what: String,
    },
    #[error(
        "Tank {id} has a realMixture ullage and needs interface.massTransfer: rhoD12 [kg/(m·s)], the density times the diffusion coefficient of the vapor in the gas, and the filmThickness [m]; they have no default"
    )]
    TankMassTransferMissing { id: TankId },
    #[error(
        "Tank {id} interface.massTransfer applies to a realMixture ullage only; this ullage holds one fluid"
    )]
    TankMassTransferUnused { id: TankId },
    #[error(
        "Tank {id}: wall-band condensation needs an ullage of one fluid; with a non-condensable gas the film is diffusion-limited, which the film law does not model"
    )]
    TankWallFilmWithGas { id: TankId },

    // ---- real-fluid mixtures ----
    #[error(
        "The default fluid cannot be a realMixture; declare the mixture under fluids and assign it to nodes"
    )]
    MixtureAsDefaultFluid,
    #[error("Named fluid \"{fluid}\": {problem}")]
    MixtureSpec {
        fluid: String,
        problem: MixtureSpecProblem,
    },
    #[error("Node {node} (realMixture \"{fluid}\") {problem}")]
    MixtureComposition {
        node: NodeId,
        fluid: String,
        problem: MixtureCompositionProblem,
    },
    #[error("Node {node}: {field} does not apply to a realMixture node")]
    MixtureNodeField { node: NodeId, field: &'static str },
    #[error("Node {node}: partialPressures applies only to a node of a realMixture fluid")]
    PartialPressuresWithoutMixture { node: NodeId },
    #[error(
        "Branch {id} connects \"{from}\" and \"{to}\"; a branch joins a realMixture node only to a node of the same mixture or of one of its components"
    )]
    MixtureBranchFluids {
        id: BranchId,
        from: String,
        to: String,
    },
    #[error(
        "{} {id} does not support a realMixture fluid: it needs single-substance saturation, liquid or isentrope physics",
        .kind.issue_label()
    )]
    MixtureComponentUnsupported { id: BranchId, kind: ComponentKind },
    #[error(
        "Heated pipe {id}: boilingModel does not apply at a realMixture node (a mixture has no single-substance boiling state)"
    )]
    MixtureBoilingModel { id: BranchId },
    #[error("Conductor {id}: {what} does not support a realMixture node ({node})")]
    MixtureConductor {
        id: ConductorId,
        node: NodeId,
        what: &'static str,
    },
    #[error(
        "Junction {junction}: a reacting junction does not support a realMixture node ({node})"
    )]
    MixtureJunction { junction: String, node: NodeId },
    #[error("settings.{setting} does not support realMixture fluids")]
    MixtureSetting { setting: &'static str },
    #[error("Species transport and realMixture fluids cannot be combined in one network")]
    MixtureWithSpecies,

    // ---- controllers ----
    #[error(
        "Controllers require settings.mode \"transient\" (steady solves do not support controllers)"
    )]
    ControllersNeedTransient,
    #[error("Duplicate controller id: {id}")]
    DuplicateControllerId { id: String },
    #[error("Controller {id} register must be a non-empty string")]
    ControllerRegisterEmpty { id: String },
    #[error("Controller {id} sense references missing node: {target}")]
    ControllerSenseMissingNode { id: String, target: NodeId },
    #[error("Controller {id} sense references missing branch: {target}")]
    ControllerSenseMissingBranch { id: String, target: BranchId },
    #[error("Controller {id} setpoint must be a finite number")]
    ControllerSetpointNotFinite { id: String },
    #[error("Controller {id} gains.{gain} must be a finite number")]
    ControllerGainNotFinite { id: String, gain: &'static str },
    #[error("Controller {id} output references missing branch: {target}")]
    ControllerOutputMissingBranch { id: String, target: BranchId },
    #[error("Controller {id} output references missing node: {target}")]
    ControllerOutputMissingNode { id: String, target: NodeId },
    /// `expected` is the component type the output needs, `got` the one found.
    #[error("Controller {id} output \"{target}\" must be a {} branch (got {})", .expected.as_str(), .got.as_str())]
    ControllerOutputWrongBranch {
        id: String,
        target: BranchId,
        expected: ComponentKind,
        got: ComponentKind,
    },
    #[error("Controller {id} output \"{target}\" must be a boundary node")]
    ControllerOutputNotBoundary { id: String, target: NodeId },
    #[error(
        "Controller {id} heatInput output \"{target}\" must be an internal fluid node or finite-capacity solid node"
    )]
    ControllerHeatInputTarget { id: String, target: NodeId },
    #[error("Controllers \"{first}\" and \"{second}\" both write output target \"{target}\"")]
    ControllerTargetCollision {
        first: String,
        second: String,
        target: String,
    },
    #[error("Controller {id} limits.min and limits.max must be finite numbers")]
    ControllerLimitsNotFinite { id: String },
    #[error("Controller {id} limits.min must be <= limits.max")]
    ControllerLimitsOrder { id: String },
    #[error("Controller {id} valvePosition limits must stay within [0,1]")]
    ControllerValveLimits { id: String },
    /// `kind` is the output kind (`boundaryPressure` or `boundaryTemperature`).
    #[error("Controller {id} {kind} limits must remain positive")]
    ControllerBoundaryLimits { id: String, kind: &'static str },
    #[error("Controller {id} initialOutput must be a finite number")]
    ControllerInitialOutputNotFinite { id: String },
    #[error("Controller {id} output pump \"{target}\" needs a ratedSpeed to take a speed")]
    ControllerPumpWithoutRatedSpeed { id: String, target: BranchId },
    /// A warning, not an error: see [`super::controllers::controller_warnings`].
    #[error(
        "Controller {id} can drive pump \"{target}\" to zero speed, and the pump has no lockedRotorK and lockedRotorArea: stopped, it will pass flow freely like an open pipe. Set lockedRotorK and lockedRotorArea, or a limits.min above 0"
    )]
    ControllerPumpCanStopWithoutLockedRotor { id: String, target: BranchId },

    // ---- valves ----
    /// See [`super::valves::validate_steady_isolation`].
    #[error("{}", isolation_message(.nodes, .valves))]
    NodesIsolatedByClosedValves {
        nodes: Vec<NodeId>,
        valves: Vec<BranchId>,
    },

    // ---- settings ----
    /// A warning, not an error: see
    /// [`super::solver_settings::solver_settings_warnings`].
    #[error(
        "settings.tolerance {tolerance} is below rounding on the real-fluid solve path this model takes (realFluid, incompCoolant or thermallyPerfectGas): its steady residuals are in Pa, where 1e-9 is the smallest tolerance that can be met. Use 1e-9 or larger"
    )]
    ToleranceBelowRealFluidRounding {
        /// As written, e.g. `1e-10`.
        tolerance: String,
    },

    // ---- everything else ----
    /// A message attributed to the singleton field `field` rather than to an
    /// entity (the text parser shows it on that field's line).
    #[error("{message}")]
    Field { field: IssueField, message: String },
    /// A message with no attribution (whole-document or not yet typed).
    #[error("{0}")]
    Other(String),
}

impl ValidationIssue {
    /// An unattributed message.
    pub fn other(message: impl Into<String>) -> Self {
        ValidationIssue::Other(message.into())
    }

    /// Unattributed messages, in order.
    pub fn others(messages: Vec<String>) -> Vec<ValidationIssue> {
        messages.into_iter().map(ValidationIssue::Other).collect()
    }

    /// A message attributed to a singleton field.
    pub fn in_field(field: IssueField, message: impl Into<String>) -> Self {
        ValidationIssue::Field {
            field,
            message: message.into(),
        }
    }

    /// The document entity this issue is attributed to, with its id.
    ///
    /// Dangling references and the interface and compliance checks name
    /// their entity here; every other message is attributed to a field
    /// ([`field`](Self::field)) or to no line at all.
    pub fn subject(&self) -> Option<(EntityKind, &str)> {
        match self {
            ValidationIssue::BranchMissingNode { branch, .. } => {
                Some((EntityKind::Branch, branch.as_str()))
            }
            ValidationIssue::ConductorMissingNode { conductor, .. } => {
                Some((EntityKind::Conductor, conductor.as_str()))
            }
            ValidationIssue::NodeUnknownGroup { node, .. } => {
                Some((EntityKind::Node, node.as_str()))
            }
            ValidationIssue::SolidNodeUnknownGroup { node, .. } => {
                Some((EntityKind::SolidNode, node.as_str()))
            }
            ValidationIssue::UnknownLibraryEntry { branch, .. } => {
                Some((EntityKind::Branch, branch.as_str()))
            }
            ValidationIssue::DrawFromBoundary { id, .. }
            | ValidationIssue::DrawNeedsRealFluid { id, .. }
            | ValidationIssue::DrawComponentUnsupported { id, .. }
            | ValidationIssue::DrawOnExchangerStream { id, .. } => {
                Some((EntityKind::Branch, id.as_str()))
            }
            ValidationIssue::InterfaceMissingNode { interface, .. } => {
                Some((EntityKind::Interface, interface.as_str()))
            }
            ValidationIssue::InterfaceSelfLoop { id }
            | ValidationIssue::InterfaceBothBoundary { id }
            | ValidationIssue::InterfaceParam { id, .. }
            | ValidationIssue::InterfaceFieldNotApplicable { id, .. }
            | ValidationIssue::InterfaceStroke { id }
            | ValidationIssue::InterfaceChamberVolume { id, .. }
            | ValidationIssue::InterfaceNodeVolume { id, .. }
            | ValidationIssue::InterfaceGasCushion { id, .. }
            | ValidationIssue::InterfaceSteadyUndetermined { id } => {
                Some((EntityKind::Interface, id.as_str()))
            }
            ValidationIssue::TankMissingNode { tank, .. } => {
                Some((EntityKind::Tank, tank.as_str()))
            }
            ValidationIssue::TankSameNode { id }
            | ValidationIssue::TankNodeNotInternal { id, .. }
            | ValidationIssue::TankNodeShared { id, .. }
            | ValidationIssue::TankNeedsRealFluid { id, .. }
            | ValidationIssue::TankFluidMismatch { id }
            | ValidationIssue::TankNeedsTransient { id }
            | ValidationIssue::TankNodeVolumeLaw { id, .. }
            | ValidationIssue::TankParam { id, .. }
            | ValidationIssue::TankFillLimits { id, .. }
            | ValidationIssue::TankTable { id }
            | ValidationIssue::TankHeads { id, .. }
            | ValidationIssue::TankHeadHeightUnused { id }
            | ValidationIssue::TankNaturalConvectionTable { id, .. }
            | ValidationIssue::TankBand { id, .. }
            | ValidationIssue::TankSchedule { id }
            | ValidationIssue::TankPressureMismatch { id }
            | ValidationIssue::TankAccelerationMissing { id }
            | ValidationIssue::TankUllageMixture { id, .. }
            | ValidationIssue::TankMassTransferMissing { id }
            | ValidationIssue::TankMassTransferUnused { id }
            | ValidationIssue::TankWallFilmWithGas { id } => Some((EntityKind::Tank, id.as_str())),
            ValidationIssue::NodesIsolatedByClosedValves { nodes, .. } => {
                nodes.first().map(|n| (EntityKind::Node, n.as_str()))
            }
            ValidationIssue::NodeComplianceValue { node }
            | ValidationIssue::NodeComplianceBoundary { node }
            | ValidationIssue::NodeComplianceGasCushion { node }
            | ValidationIssue::MixtureComposition { node, .. }
            | ValidationIssue::MixtureNodeField { node, .. }
            | ValidationIssue::PartialPressuresWithoutMixture { node } => {
                Some((EntityKind::Node, node.as_str()))
            }
            ValidationIssue::MixtureBranchFluids { id, .. }
            | ValidationIssue::MixtureComponentUnsupported { id, .. }
            | ValidationIssue::MixtureBoilingModel { id } => {
                Some((EntityKind::Branch, id.as_str()))
            }
            ValidationIssue::MixtureConductor { id, .. } => {
                Some((EntityKind::Conductor, id.as_str()))
            }
            _ => None,
        }
    }

    /// The singleton document field this issue is attributed to.
    pub fn field(&self) -> Option<IssueField> {
        match self {
            ValidationIssue::ControllersNeedTransient
            | ValidationIssue::ControllerRegisterEmpty { .. }
            | ValidationIssue::ControllerSenseMissingNode { .. }
            | ValidationIssue::ControllerSenseMissingBranch { .. }
            | ValidationIssue::ControllerSetpointNotFinite { .. }
            | ValidationIssue::ControllerGainNotFinite { .. }
            | ValidationIssue::ControllerOutputMissingBranch { .. }
            | ValidationIssue::ControllerOutputMissingNode { .. }
            | ValidationIssue::ControllerOutputWrongBranch { .. }
            | ValidationIssue::ControllerOutputNotBoundary { .. }
            | ValidationIssue::ControllerHeatInputTarget { .. }
            | ValidationIssue::ControllerTargetCollision { .. }
            | ValidationIssue::ControllerLimitsNotFinite { .. }
            | ValidationIssue::ControllerLimitsOrder { .. }
            | ValidationIssue::ControllerValveLimits { .. }
            | ValidationIssue::ControllerBoundaryLimits { .. }
            | ValidationIssue::ControllerInitialOutputNotFinite { .. }
            | ValidationIssue::ControllerPumpWithoutRatedSpeed { .. }
            | ValidationIssue::ControllerPumpCanStopWithoutLockedRotor { .. } => {
                Some(IssueField::Controllers)
            }
            ValidationIssue::ToleranceBelowRealFluidRounding { .. }
            | ValidationIssue::MixtureSetting { .. } => Some(IssueField::Settings),
            ValidationIssue::MixtureAsDefaultFluid
            | ValidationIssue::MixtureSpec { .. }
            | ValidationIssue::MixtureWithSpecies => Some(IssueField::Fluids),
            ValidationIssue::MixtureJunction { .. } => Some(IssueField::Junctions),
            ValidationIssue::Field { field, .. } => Some(*field),
            _ => None,
        }
    }
}

impl ComponentKind {
    /// The capitalised noun that opens a component's validation messages
    /// ("Pipe p1 length must be positive").
    fn issue_label(self) -> &'static str {
        match self {
            ComponentKind::Pipe => "Pipe",
            ComponentKind::Orifice => "Orifice",
            ComponentKind::CavitatingVenturi => "Cavitating venturi",
            ComponentKind::Resistance => "Resistance",
            ComponentKind::Valve => "Valve",
            ComponentKind::CheckValve => "Check valve",
            ComponentKind::DynamicCheckValve => "Dynamic check valve",
            ComponentKind::ReliefValve => "Relief valve",
            ComponentKind::Pump => "Pump",
            ComponentKind::Bend => "Bend",
            ComponentKind::AreaChange => "Area change",
            ComponentKind::FlowSource => "Flow source",
            ComponentKind::Regulator => "Regulator",
            ComponentKind::HeatedPipe => "Heated pipe",
            ComponentKind::DpTable => "DpTable",
            ComponentKind::CustomResistance => "Custom resistance",
            ComponentKind::RectChannel => "Rect channel",
            ComponentKind::CapillaryChannel => "Capillary channel",
            ComponentKind::Injector => "Injector",
            ComponentKind::Nozzle => "Nozzle",
            ComponentKind::HeatExchanger => "Heat exchanger",
            ComponentKind::Turbine => "Turbine",
            ComponentKind::Compressor => "Compressor",
            ComponentKind::UserComponent => "User component",
        }
    }
}

/// Render typed issues as the legacy message strings.
/// Ids in a sentence: `a`, `a and b`, `a, b and c`.
fn id_list<T: AsRef<str>>(ids: &[T]) -> String {
    match ids {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [head @ .., last] => format!(
            "{} and {}",
            head.iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
    }
}

/// The message of [`ValidationIssue::NodesIsolatedByClosedValves`].
fn isolation_message(nodes: &[NodeId], valves: &[BranchId]) -> String {
    let (valve, cuts) = if valves.len() == 1 {
        ("valve", "cuts")
    } else {
        ("valves", "cut")
    };
    let (node, pronoun) = if nodes.len() == 1 {
        ("node", "it")
    } else {
        ("nodes", "them")
    };
    format!(
        "Closed {valve} {} {cuts} {node} {} off from every boundary, so a steady solve has no pressure for {pronoun}. Open a valve, set its leakage, or solve a transient",
        id_list(valves),
        id_list(nodes)
    )
}

pub fn issue_messages(issues: Vec<ValidationIssue>) -> Vec<String> {
    issues.into_iter().map(|i| i.to_string()).collect()
}

/// Pushing untyped messages onto a list of issues, for the modules whose
/// messages are not individually typed.
pub(crate) trait IssueList {
    /// Push a message attributed to the singleton field `field`.
    fn push_field(&mut self, field: IssueField, message: impl Into<String>);
    /// Push a message with no attribution.
    fn push_other(&mut self, message: impl Into<String>);
}

impl IssueList for Vec<ValidationIssue> {
    fn push_field(&mut self, field: IssueField, message: impl Into<String>) {
        self.push(ValidationIssue::in_field(field, message));
    }

    fn push_other(&mut self, message: impl Into<String>) {
        self.push(ValidationIssue::other(message));
    }
}
