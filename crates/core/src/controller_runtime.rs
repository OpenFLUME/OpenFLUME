//! Runtime for the declarative controller layer:
//!   - PID controllers at stepAccepted (after each accepted step);
//!   - register-following controllers at stepStart (after logic stepStart
//!     rules, before the candidate solve).
//!
//! Actuation writes component overrides (valve position, flow-source mass
//! flow) or the context's override maps; the written value takes effect on
//! the NEXT solve.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN, which
// is how the guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::components::{FlowSource, Pump, Valve};
use crate::js_compat::{js_max, js_min, js_number_to_string};
use crate::logic_runtime::LogicRuntime;
use crate::schema::{BranchId, NodeId};
use crate::schema::{
    ControllerConfig, ControllerOutputTarget, ControllerSense, NetworkConfig, NodeQuantity,
    OutputLimits,
};
use crate::solver::types::{SolverContext, SolverResult, StepState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputKind {
    ValvePosition,
    FlowRate,
    BoundaryPressure,
    BoundaryTemperature,
    HeatInput,
    PumpSpeed,
}

#[derive(Debug, Clone)]
enum Target {
    Valve(usize),
    FlowSource(usize),
    BoundaryPressure(NodeId),
    BoundaryTemperature(NodeId),
    HeatInput(NodeId),
    Pump(usize),
}

#[derive(Debug, Clone, Copy)]
enum Sense {
    Node(usize, NodeQuantity),
    Branch(usize),
}

#[derive(Debug, Clone)]
struct Actuator {
    id: String,
    output_kind: OutputKind,
    limits: Option<OutputLimits>,
    target: Target,
    output: f64,
}

#[derive(Debug, Clone)]
struct Pid {
    act: Actuator,
    setpoint: f64,
    kp: f64,
    ki: f64,
    kd: f64,
    initial_output: Option<f64>,
    sense: Sense,
    integral: f64,
    prev_error: Option<f64>,
}

#[derive(Debug, Clone)]
struct RegisterController {
    act: Actuator,
    register: String,
}

#[derive(Debug, Clone)]
pub struct ControllerRuntime {
    pid: Vec<Pid>,
    registers: Vec<RegisterController>,
}

/// A controller cannot be built from its configuration or produced an output
/// the actuator cannot take.  Becomes
/// [`SolverError::Controller`](crate::solver::SolverError::Controller).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ControllerError {
    #[error("Controller {controller} produced a non-finite output")]
    NonFiniteOutput { controller: String },
    #[error("Controller {controller} produced a non-positive boundary pressure ({} Pa)", js_number_to_string(*.value))]
    NonPositiveBoundaryPressure { controller: String, value: f64 },
    #[error("Controller {controller} produced a non-positive boundary temperature ({} K)", js_number_to_string(*.value))]
    NonPositiveBoundaryTemperature { controller: String, value: f64 },
    #[error("Controller {controller}: output target \"{target}\" is not a valve branch")]
    OutputTargetNotValve {
        controller: String,
        target: BranchId,
    },
    #[error("Controller {controller}: output target \"{target}\" is not a flowSource branch")]
    OutputTargetNotFlowSource {
        controller: String,
        target: BranchId,
    },
    #[error(
        "Controller {controller}: output target \"{target}\" is not a pump branch with a ratedSpeed"
    )]
    OutputTargetNotSpeedPump {
        controller: String,
        target: BranchId,
    },
    #[error("Controller {controller}: unknown sense node \"{node}\"")]
    UnknownSenseNode { controller: String, node: NodeId },
    #[error("Controller {controller}: unknown sense branch \"{branch}\"")]
    UnknownSenseBranch {
        controller: String,
        branch: BranchId,
    },
    #[error(
        "Controllers \"{first}\" and \"{second}\" both write output target \"{target}\" (duplicate actuation targets are not supported)"
    )]
    DuplicateOutputTarget {
        first: String,
        second: String,
        target: String,
    },
    #[error("Controller {controller}: unknown register \"{register}\"")]
    UnknownRegister {
        controller: String,
        register: String,
    },
}

fn clamp(c: &Actuator, v: f64) -> f64 {
    match c.limits {
        None => v,
        Some(l) => js_min(l.max, js_max(l.min, v)),
    }
}

fn sanitize(c: &Actuator, v: f64) -> SolverResult<f64> {
    if !v.is_finite() {
        return Err(ControllerError::NonFiniteOutput {
            controller: c.id.clone(),
        }
        .into());
    }
    Ok(match c.output_kind {
        OutputKind::ValvePosition => js_min(1.0, js_max(0.0, v)),
        OutputKind::PumpSpeed => js_max(0.0, v),
        OutputKind::BoundaryPressure if v <= 0.0 => {
            return Err(ControllerError::NonPositiveBoundaryPressure {
                controller: c.id.clone(),
                value: v,
            }
            .into());
        }
        OutputKind::BoundaryTemperature if v <= 0.0 => {
            return Err(ControllerError::NonPositiveBoundaryTemperature {
                controller: c.id.clone(),
                value: v,
            }
            .into());
        }
        _ => v,
    })
}

fn actuate(ctx: &mut SolverContext, target: &Target, v: f64) {
    match target {
        Target::Valve(j) => {
            if let Some(valve) = ctx.branches[*j]
                .component
                .as_any_mut()
                .downcast_mut::<Valve>()
            {
                valve.position_override = Some(v);
            }
        }
        Target::FlowSource(j) => {
            if let Some(fs) = ctx.branches[*j]
                .component
                .as_any_mut()
                .downcast_mut::<FlowSource>()
            {
                fs.mass_flow_override = Some(v);
            }
        }
        Target::Pump(j) => {
            if let Some(pump) = ctx.branches[*j]
                .component
                .as_any_mut()
                .downcast_mut::<Pump>()
            {
                pump.set_speed(v);
            }
        }
        Target::BoundaryPressure(id) => {
            ctx.boundary_pressure_override.insert(id.clone(), v);
        }
        Target::BoundaryTemperature(id) => {
            ctx.boundary_temperature_override.insert(id.clone(), v);
        }
        Target::HeatInput(id) => {
            ctx.heat_input_override.insert(id.clone(), v);
        }
    }
}

fn build_target(
    cid: &str,
    ctx: &SolverContext,
    out: &ControllerOutputTarget,
) -> SolverResult<(OutputKind, Target)> {
    Ok(match out {
        ControllerOutputTarget::ValvePosition { id } => {
            let j = ctx.branch_index.get(id).copied();
            match j {
                Some(j) if ctx.branches[j].component.as_any().is::<Valve>() => {
                    (OutputKind::ValvePosition, Target::Valve(j))
                }
                _ => {
                    return Err(ControllerError::OutputTargetNotValve {
                        controller: cid.to_string(),
                        target: id.clone(),
                    }
                    .into());
                }
            }
        }
        ControllerOutputTarget::FlowRate { id } => {
            let j = ctx.branch_index.get(id).copied();
            match j {
                Some(j) if ctx.branches[j].component.as_any().is::<FlowSource>() => {
                    (OutputKind::FlowRate, Target::FlowSource(j))
                }
                _ => {
                    return Err(ControllerError::OutputTargetNotFlowSource {
                        controller: cid.to_string(),
                        target: id.clone(),
                    }
                    .into());
                }
            }
        }
        ControllerOutputTarget::PumpSpeed { id } => {
            let j = ctx.branch_index.get(id).copied();
            let speed_pump = |j: usize| {
                ctx.branches[j]
                    .component
                    .as_any()
                    .downcast_ref::<Pump>()
                    .is_some_and(|p| p.speed.is_some())
            };
            match j {
                Some(j) if speed_pump(j) => (OutputKind::PumpSpeed, Target::Pump(j)),
                _ => {
                    return Err(ControllerError::OutputTargetNotSpeedPump {
                        controller: cid.to_string(),
                        target: id.clone(),
                    }
                    .into());
                }
            }
        }
        ControllerOutputTarget::BoundaryPressure { id } => (
            OutputKind::BoundaryPressure,
            Target::BoundaryPressure(id.clone()),
        ),
        ControllerOutputTarget::BoundaryTemperature { id } => (
            OutputKind::BoundaryTemperature,
            Target::BoundaryTemperature(id.clone()),
        ),
        ControllerOutputTarget::HeatInput { id } => {
            (OutputKind::HeatInput, Target::HeatInput(id.clone()))
        }
    })
}

impl ControllerRuntime {
    pub fn new(config: &NetworkConfig, ctx: &SolverContext) -> SolverResult<Self> {
        let mut pid = Vec::new();
        let mut registers = Vec::new();
        for c in config.controllers.iter().flatten() {
            match c {
                ControllerConfig::Register(rc) => {
                    let (kind, target) = build_target(&rc.id, ctx, &rc.output)?;
                    let limits = rc.limits.or(if kind == OutputKind::ValvePosition {
                        Some(OutputLimits { min: 0.0, max: 1.0 })
                    } else {
                        None
                    });
                    registers.push(RegisterController {
                        act: Actuator {
                            id: rc.id.clone(),
                            output_kind: kind,
                            limits,
                            target,
                            output: 0.0,
                        },
                        register: rc.register.clone(),
                    });
                }
                ControllerConfig::Pid(pc) => {
                    let sense = match &pc.sense {
                        ControllerSense::Node { id, quantity } => {
                            let Some(i) = ctx.node_idx(id) else {
                                return Err(ControllerError::UnknownSenseNode {
                                    controller: pc.id.clone(),
                                    node: id.clone(),
                                }
                                .into());
                            };
                            Sense::Node(i, *quantity)
                        }
                        ControllerSense::Branch { id, .. } => {
                            let Some(&j) = ctx.branch_index.get(id) else {
                                return Err(ControllerError::UnknownSenseBranch {
                                    controller: pc.id.clone(),
                                    branch: id.clone(),
                                }
                                .into());
                            };
                            Sense::Branch(j)
                        }
                    };
                    let (kind, target) = build_target(&pc.id, ctx, &pc.output)?;
                    let limits = pc.limits.or(if kind == OutputKind::ValvePosition {
                        Some(OutputLimits { min: 0.0, max: 1.0 })
                    } else {
                        None
                    });
                    pid.push(Pid {
                        act: Actuator {
                            id: pc.id.clone(),
                            output_kind: kind,
                            limits,
                            target,
                            output: 0.0,
                        },
                        setpoint: pc.setpoint,
                        kp: pc.gains.kp,
                        ki: pc.gains.ki,
                        kd: pc.gains.kd,
                        initial_output: pc.initial_output,
                        sense,
                        integral: 0.0,
                        prev_error: None,
                    });
                }
            }
        }
        let mut owner: HashMap<String, String> = HashMap::new();
        for c in config.controllers.iter().flatten() {
            let out = match c {
                ControllerConfig::Pid(p) => &p.output,
                ControllerConfig::Register(r) => &r.output,
            };
            let kind = match out {
                ControllerOutputTarget::ValvePosition { .. } => "valvePosition",
                ControllerOutputTarget::FlowRate { .. } => "flowRate",
                ControllerOutputTarget::BoundaryPressure { .. } => "boundaryPressure",
                ControllerOutputTarget::BoundaryTemperature { .. } => "boundaryTemperature",
                ControllerOutputTarget::HeatInput { .. } => "heatInput",
                ControllerOutputTarget::PumpSpeed { .. } => "pumpSpeed",
            };
            let key = format!("{kind}:{}", out.id());
            if let Some(o) = owner.get(&key) {
                return Err(ControllerError::DuplicateOutputTarget {
                    first: o.clone(),
                    second: c.id().to_string(),
                    target: key,
                }
                .into());
            }
            owner.insert(key, c.id().to_string());
        }
        Ok(ControllerRuntime { pid, registers })
    }

    /// t = 0: seed PID initialOutput values.
    pub fn initialize(&mut self, ctx: &mut SolverContext) -> SolverResult<()> {
        for c in &mut self.pid {
            if let Some(io) = c.initial_output {
                c.act.output = sanitize(&c.act, clamp(&c.act, io))?;
                actuate(ctx, &c.act.target, c.act.output);
            }
        }
        Ok(())
    }

    /// t = 0: after logic init, copy register values to actuation targets.
    pub fn sync_registers(
        &mut self,
        ctx: &mut SolverContext,
        logic: &LogicRuntime,
    ) -> SolverResult<()> {
        self.execute_registers(ctx, logic)
    }

    /// stepStart: apply register values before the candidate solve.
    pub fn execute_registers(
        &mut self,
        ctx: &mut SolverContext,
        logic: &LogicRuntime,
    ) -> SolverResult<()> {
        for c in &mut self.registers {
            let Some(raw) = logic.register_value(&c.register) else {
                return Err(ControllerError::UnknownRegister {
                    controller: c.act.id.clone(),
                    register: c.register.clone(),
                }
                .into());
            };
            let out = sanitize(&c.act, clamp(&c.act, raw))?;
            c.act.output = out;
            actuate(ctx, &c.act.target, out);
        }
        Ok(())
    }

    /// stepAccepted: run PID controllers against the accepted step state.
    pub fn execute_pid(
        &mut self,
        ctx: &mut SolverContext,
        state: &StepState,
        dt: f64,
    ) -> SolverResult<()> {
        for c in &mut self.pid {
            let value = match c.sense {
                Sense::Node(i, NodeQuantity::Pressure) => state.node_p[i],
                Sense::Node(i, NodeQuantity::Temperature) => state.node_t[i],
                Sense::Node(i, NodeQuantity::Density) => state.node_rho[i],
                Sense::Branch(j) => state.mdots[j],
            };
            let error = c.setpoint - value;
            let derivative = match c.prev_error {
                None => 0.0,
                Some(pe) => (error - pe) / dt,
            };
            c.prev_error = Some(error);
            let candidate_integral = c.integral + error * dt;
            let raw = c.kp * error + c.ki * candidate_integral + c.kd * derivative;
            let mut output = clamp(&c.act, raw);
            if let Some(l) = c.act.limits
                && output != raw
            {
                let driving_deeper = (raw > l.max && error > 0.0) || (raw < l.min && error < 0.0);
                if driving_deeper {
                    if c.ki != 0.0 {
                        c.integral = (output - c.kp * error - c.kd * derivative) / c.ki;
                    }
                } else {
                    c.integral = candidate_integral;
                }
            } else {
                c.integral = candidate_integral;
            }
            output = sanitize(&c.act, output)?;
            c.act.output = output;
            actuate(ctx, &c.act.target, output);
        }
        Ok(())
    }

    pub fn final_outputs(&self) -> IndexMap<String, f64> {
        let mut out = IndexMap::new();
        for c in &self.pid {
            out.insert(c.act.id.clone(), c.act.output);
        }
        for c in &self.registers {
            out.insert(c.act.id.clone(), c.act.output);
        }
        out
    }
}

pub fn create_controller_runtime(
    config: &NetworkConfig,
    ctx: &SolverContext,
) -> SolverResult<Option<ControllerRuntime>> {
    if config.controllers.as_ref().is_none_or(Vec::is_empty) {
        return Ok(None);
    }
    ControllerRuntime::new(config, ctx).map(Some)
}

pub fn controller_result_fields(rt: Option<&ControllerRuntime>) -> Option<IndexMap<String, f64>> {
    rt.map(ControllerRuntime::final_outputs)
}
