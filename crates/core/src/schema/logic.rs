//! User-code / declarative-extension types.
//!
//! `componentLibrary` branches (`dpTable` / `customResistance` /
//! `userComponent`) are constructed by `build_solver_context`, and registers +
//! logic rules drive the solve lifecycle via `logic_runtime` (wired in the
//! steady and transient solvers). `controllers` are minimal PID controllers
//! executed by `controller_runtime` after each accepted transient step.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::ids::{BranchId, NodeId};

/// Lifecycle events at which logic rules / controllers may fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HookEvent {
    Init,
    StepStart,
    StepAccepted,
    StepRejected,
    Converged,
    SolveEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ComponentSourceFormat {
    DefineComponent,
    Inline,
}

/// Declarative parameter descriptor for a user component (UI + defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserComponentParamSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    pub default: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// `UserComponentMetadata.version`: a string or a number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MetadataVersion {
    Number(f64),
    Text(String),
}

/// Trusted descriptor of a user component (`usercode::sandbox` owns the
/// runtime side; this is the persisted form).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserComponentMetadata {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<MetadataVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Vec<UserComponentParamSpec>>,
}

/// A user component in the network-level library.  `code` is user source in
/// one of two formats (see `usercode::sandbox`):
///   `defineComponent` (default) — body calling `defineComponent({...})`;
///   `inline`                    — bare pressure-drop function body.
/// Branches reference an entry via `{ type: "userComponent", component: key }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UserComponentLibraryEntry {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ComponentSourceFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Trusted descriptor captured when the source is authored/selected.
    /// UI rendering reads this field and never executes embedded source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<UserComponentMetadata>,
}

/// Declarative logic rule: when `when` (expression string) is truthy at the
/// hook event (`on`, default `stepAccepted`), assign each register in `set`
/// the value of its expression string.  Expression syntax:
/// `usercode::expression`; runtime semantics: `logic_runtime`.
/// `stop: true` requests a user termination of the solve when the rule
/// fires (the result carries `userTerminated`/`terminationReason`); `reason`
/// is the optional human-readable termination message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicRule {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<HookEvent>,
    pub when: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeQuantity {
    Pressure,
    Temperature,
    Density,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchQuantity {
    MassFlow,
}

/// PID controller sense input: a fluid-node quantity (pressure /
/// temperature / density) or a branch mass flow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ControllerSense {
    Node {
        id: NodeId,
        quantity: NodeQuantity,
    },
    Branch {
        id: BranchId,
        quantity: BranchQuantity,
    },
}

/// PID controller actuation target:
///
/// - `valvePosition` — position of a `valve` branch (overrides its
///   position / positionSchedule until changed);
/// - `flowRate` — mass flow of a `flowSource` branch (overrides massFlow /
///   massFlowSchedule);
/// - `boundaryPressure` — pressure of a BOUNDARY node (overrides pressure /
///   pressureSchedule);
/// - `boundaryTemperature` — temperature of a BOUNDARY node (overrides
///   temperature / temperatureSchedule);
/// - `heatInput` — heat input \[W\] of a fluid or solid node;
/// - `pumpSpeed` — operating speed \[rpm\] of a `pump` branch with a
///   `ratedSpeed` (overrides `speed`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ControllerOutputTarget {
    ValvePosition { id: BranchId },
    FlowRate { id: BranchId },
    BoundaryPressure { id: NodeId },
    BoundaryTemperature { id: NodeId },
    HeatInput { id: NodeId },
    PumpSpeed { id: BranchId },
}

impl ControllerOutputTarget {
    /// The persisted `kind` tag.
    pub fn kind_name(&self) -> &'static str {
        match self {
            ControllerOutputTarget::ValvePosition { .. } => "valvePosition",
            ControllerOutputTarget::FlowRate { .. } => "flowRate",
            ControllerOutputTarget::BoundaryPressure { .. } => "boundaryPressure",
            ControllerOutputTarget::BoundaryTemperature { .. } => "boundaryTemperature",
            ControllerOutputTarget::HeatInput { .. } => "heatInput",
            ControllerOutputTarget::PumpSpeed { .. } => "pumpSpeed",
        }
    }

    /// Id of the branch or node the controller actuates.
    pub fn id(&self) -> &str {
        match self {
            ControllerOutputTarget::ValvePosition { id }
            | ControllerOutputTarget::FlowRate { id }
            | ControllerOutputTarget::PumpSpeed { id } => id.as_str(),
            ControllerOutputTarget::BoundaryPressure { id }
            | ControllerOutputTarget::BoundaryTemperature { id }
            | ControllerOutputTarget::HeatInput { id } => id.as_str(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputLimits {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PidGains {
    pub kp: f64,
    pub ki: f64,
    pub kd: f64,
}

/// The only trigger a PID controller supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PidTrigger {
    StepAccepted,
}

/// The only trigger a register controller supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RegisterTrigger {
    StepStart,
}

/// Minimal PID controller (`controller_runtime`).  Transient solves
/// only (validation rejects controllers for steady mode); `on` supports
/// `stepAccepted` only (the default): after each accepted step the error
/// (setpoint − sensed value) drives
///   output = kp·e + ki·∫e dt + kd·de/dt
/// (backward-Euler integral with the accepted dt; derivative zero on the
/// first execution), clamped to `limits` when given.  The clamped output is
/// written to the actuation target IMMEDIATELY, so it takes effect on the
/// NEXT transient step (base schedules still apply whenever no override has
/// been written — the controller override always wins once written).
/// `initial_output` seeds the reported output and is written to the target at
/// t = 0 (so it already affects the first step).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PidControllerConfig {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<PidTrigger>,
    pub sense: ControllerSense,
    pub setpoint: f64,
    pub gains: PidGains,
    pub output: ControllerOutputTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<OutputLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_output: Option<f64>,
}

/// Register-following controller: copies a logic register to an actuation
/// target at stepStart (after logic stepStart rules have run).  Used to
/// drive bang-bang valve actuation from hysteresis logic without PID
/// hunting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RegisterControllerConfig {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on: Option<RegisterTrigger>,
    pub register: String,
    pub output: ControllerOutputTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<OutputLimits>,
}

/// A controller, tagged on `type` (`"pid"` / `"register"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControllerConfig {
    Pid(PidControllerConfig),
    Register(RegisterControllerConfig),
}

impl ControllerConfig {
    pub fn id(&self) -> &str {
        match self {
            ControllerConfig::Pid(c) => &c.id,
            ControllerConfig::Register(c) => &c.id,
        }
    }

    pub fn output(&self) -> &ControllerOutputTarget {
        match self {
            ControllerConfig::Pid(c) => &c.output,
            ControllerConfig::Register(c) => &c.output,
        }
    }

    /// The output clamp, when one is set.
    pub fn limits(&self) -> Option<OutputLimits> {
        match self {
            ControllerConfig::Pid(c) => c.limits,
            ControllerConfig::Register(c) => c.limits,
        }
    }
}
