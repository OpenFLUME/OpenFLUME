//! Turbines, compressors and shafts at a solver state: the shaft work that
//! enters the energy rows, the reported performance, and the shaft speed
//! (steady power balance and transient spin-up).
//!
//! # Where the shaft lives
//!
//! A shaft is a top-level element (`NetworkConfig.shafts`), beside the
//! controllers and the reacting junctions: it is not a fluid path, it links
//! branches.  Its speed is not an unknown of the Newton system.  Every
//! member reads its speed as frozen component state, as a pump driven by a
//! controller does, so the residual and its Jacobian keep their
//! layout:
//!
//! * transient: ω is a time-integrated state advanced once per accepted step
//!   from the torques of the solved state (`I dω/dt = Σ g τ + τ_m − τ_f − c ω`,
//!   implicit in the viscous loss), with snapshot/restore for the adaptive
//!   step doubling and ω in its error norm, exactly as the dynamic check
//!   valve and the capillary network;
//! * steady: the network is solved at fixed shaft speeds and an outer
//!   safeguarded secant (regula falsi once the root is bracketed) drives the
//!   net torque of every shaft to zero, each inner solve warm-started from
//!   the last.
//!
//! A network without shafts never enters this code, so its arithmetic is
//! that of a build without shafts.

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::HashMap;

use indexmap::IndexMap;

use super::kernel::state_cp;
use super::props::safe_state_ph;
use super::types::SolverContext;
use super::types::{MomentumClosure, SolverBranch, SolverError, SolverResult, StepState};
use crate::components::turbomachinery::{
    MachineInlet, RPM_TO_RAD_S, ideal_isentropic_dh, real_isentropic_dh,
};
use crate::components::{Compressor, Pump, Turbine, interpolate_schedule};
use crate::fluids::{FluidModel, FluidModelExt, ThermallyPerfectGas};
use crate::scalar::Scalar;
use crate::schema::{
    BranchId, Pair, ShaftConfig, ShaftHistory, ShaftResult, TurbomachinePerformance,
};

/// One shaft resolved to branch indices.
#[derive(Debug, Clone)]
pub struct SolverShaft {
    pub id: String,
    /// `(branch index, gear ratio)`.
    pub members: Vec<(usize, f64)>,
    /// Polar moment of inertia \[kg·m²\] (NaN when absent: steady only).
    pub inertia: f64,
    pub friction_torque: f64,
    pub damping: f64,
    pub motor_torque: f64,
    pub motor_schedule: Option<Vec<Pair>>,
    /// Current speed \[rpm\].
    pub speed: f64,
    /// Speed scale \[rpm\] of the adaptive error norm: the largest of the
    /// initial speed and the members' configured speeds over their gear
    /// ratios.
    pub speed_ref: f64,
}

/// The inputs of one machine's work evaluation, in the evaluation scalar.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MachineIn<S> {
    pub mdot: S,
    pub p_in: S,
    pub t_in: S,
    /// Inlet enthalpy \[J/kg\] (real-fluid isentrope).
    pub h_in: f64,
    /// Isobaric specific heat at the inlet (ideal-gas isentrope).
    pub cp: S,
    pub p_out: S,
    /// Real-fluid isentropic enthalpy change \[J/kg\], when the caller has
    /// evaluated it (the Newton kernel, from its memo and with its
    /// partials); otherwise it is flashed here.
    pub dh_real: Option<S>,
}

/// The ideal-gas `(γ, R)` of a fluid, if it is one.
pub(crate) fn ideal_gas(fluid: &dyn FluidModel) -> Option<(f64, f64)> {
    match (fluid.gamma(), fluid.gas_constant()) {
        (Some(g), Some(r)) => Some((g, r)),
        _ => None,
    }
}

/// The thermally perfect gas of a fluid, if it is one: its isentrope is
/// closed form in the evaluation scalar.
pub(crate) fn thermally_perfect(fluid: &dyn FluidModel) -> Option<&ThermallyPerfectGas> {
    fluid.as_any().downcast_ref::<ThermallyPerfectGas>()
}

/// Isentropic enthalpy change inlet → outlet \[J/kg\] (negative for an
/// expansion).
pub(crate) fn isentropic_dh<S: Scalar>(
    fluid: &dyn FluidModel,
    m: &MachineIn<S>,
) -> SolverResult<S> {
    if let Some((gamma, _)) = ideal_gas(fluid) {
        return Ok(ideal_isentropic_dh(m.cp, gamma, m.t_in, m.p_in, m.p_out));
    }
    if let Some(tpg) = thermally_perfect(fluid) {
        return Ok(tpg.isentropic_dh(m.t_in, m.p_in, m.p_out)?);
    }
    Ok(match m.dh_real {
        Some(dh) => dh,
        None => S::constant(real_isentropic_dh(
            fluid,
            m.p_in.value(),
            m.h_in,
            m.p_out.value(),
        )?),
    })
}

/// Power the machine on branch `b` adds to the fluid \[W\] (negative for a
/// turbine), with forward flow; 0 for reversed flow.  `None` when the
/// branch is no turbomachine.
pub(crate) fn work_into_fluid<S: Scalar>(
    b: &SolverBranch,
    fluid: &dyn FluidModel,
    m: &MachineIn<S>,
) -> SolverResult<S> {
    let zero = S::constant(0.0);
    if !(m.mdot.value() > 0.0) {
        return Ok(zero);
    }
    match b.closure {
        MomentumClosure::Compressor => {
            let dh = isentropic_dh(fluid, m)?;
            let pt = b.compressor()?.operating_point(
                &MachineInlet {
                    p: m.p_in,
                    t: m.t_in,
                },
                m.p_out,
            );
            // Below pressure ratio 1 the flow expands through the compressor
            // (windmilling, or a map extrapolated past choke): Δh_s < 0.
            // `Δh_s/η` would then take more enthalpy out than the isentrope
            // allows and destroy entropy.  An irreversible expansion keeps
            // Δh_s ≤ Δh ≤ 0; the machine expands with the map efficiency as a
            // turbine does, Δh = η·Δh_s (the turbine isentropic efficiency,
            // Dixon & Hall 2014, §1.11), so the outlet entropy rises.
            if dh.value() < 0.0 {
                return Ok(m.mdot * dh * pt.efficiency);
            }
            Ok(m.mdot * dh / pt.efficiency)
        }
        MomentumClosure::Turbine => {
            if !(m.p_in.value() > m.p_out.value()) {
                return Ok(zero);
            }
            let dh_s = -isentropic_dh(fluid, m)?;
            let pt = b.turbine()?.operating_point(
                &MachineInlet {
                    p: m.p_in,
                    t: m.t_in,
                },
                m.p_out,
                dh_s,
                ideal_gas(fluid),
            );
            Ok(-(m.mdot * pt.efficiency * dh_s))
        }
        _ => Ok(zero),
    }
}

/// Power the pump on branch `b` adds to the energy of its fluid \[W\] at
/// mass flow `mdot` and density `rho` of the node the flow leaves, in
/// either direction (see [`Pump::power_into_fluid`]).  `fluid` is that
/// node's fluid.
pub(crate) fn pump_power_into_fluid<S: Scalar>(
    b: &SolverBranch,
    fluid: &dyn FluidModel,
    mdot: S,
    rho: S,
) -> SolverResult<S> {
    let pump = b
        .component
        .as_any()
        .downcast_ref::<Pump>()
        .ok_or(SolverError::Invariant(
            "pump work on a branch that is no pump",
        ))?;
    Ok(pump.power_into_fluid(mdot, rho, fluid.enthalpy_includes_flow_work()))
}

/// `(node the flow leaves, node it discharges into)` of branch `b` at mass
/// flow `mdot`; forward at ṁ = 0.
pub(crate) fn pump_ends(b: &SolverBranch, mdot: f64) -> (usize, usize) {
    if mdot >= 0.0 {
        (b.from_idx, b.to_idx)
    } else {
        (b.to_idx, b.from_idx)
    }
}

/// Inlet enthalpy of node `i` at `state`.
fn node_h(ctx: &SolverContext, state: &StepState, i: usize) -> SolverResult<f64> {
    Ok(match state.h(i) {
        Some(h) => h,
        None => ctx.node_fluid[i].enthalpy_pt(state.node_p[i], state.node_t[i])?,
    })
}

/// The work inputs of turbomachine branch `j` at `state` (inlet = from
/// node).
pub(crate) fn machine_in_at_state(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
) -> SolverResult<MachineIn<f64>> {
    let b = &ctx.branches[j];
    let i = b.from_idx;
    let fluid = &*ctx.fluid_of(state, i)?;
    let p_in = state.node_p[i];
    let h_in = node_h(ctx, state, i)?;
    let st = safe_state_ph(fluid, p_in, h_in)?;
    Ok(MachineIn {
        mdot: state.mdots[j],
        p_in,
        t_in: st.t,
        h_in,
        cp: state_cp(fluid, p_in, &st)?,
        p_out: state.node_p[b.to_idx],
        dh_real: None,
    })
}

/// Machine power into the fluid delivered to the outlet node of each
/// turbomachine and to the node each pump of [`SolverContext::pumps`]
/// discharges into, at `state` (for the energy closure): `(node, W)`.
pub fn work_by_outlet(ctx: &SolverContext, state: &StepState) -> SolverResult<Vec<(usize, f64)>> {
    let mut out = Vec::new();
    for &j in &ctx.turbomachines {
        let b = &ctx.branches[j];
        let m = machine_in_at_state(ctx, state, j)?;
        let w = work_into_fluid(b, &*ctx.fluid_of(state, b.from_idx)?, &m)?;
        out.push((b.to_idx, w));
    }
    for &j in &ctx.pumps {
        let b = &ctx.branches[j];
        let mdot = state.mdots[j];
        let (up, down) = pump_ends(b, mdot);
        let w = pump_power_into_fluid(b, &*ctx.node_fluid[up], mdot, state.node_rho[up])?;
        out.push((down, w));
    }
    Ok(out)
}

/// Torque the machine on branch `j` applies to its shaft \[N·m\] at `state`
/// (positive drives the shaft), at the machine's own speed.
pub fn member_torque(ctx: &SolverContext, state: &StepState, j: usize) -> SolverResult<f64> {
    let b = &ctx.branches[j];
    let any = b.component.as_any();
    if let Some(pump) = any.downcast_ref::<Pump>() {
        let mdot = state.mdots[j];
        let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
        return Ok(-pump.shaft_torque(mdot / state.node_rho[up]));
    }
    let perf = performance(ctx, state, j)?;
    Ok(match b.closure {
        MomentumClosure::Turbine => perf.torque,
        _ => -perf.torque,
    })
}

/// Reported performance of turbomachine branch `j` at `state`.
pub fn performance(
    ctx: &SolverContext,
    state: &StepState,
    j: usize,
) -> SolverResult<TurbomachinePerformance> {
    let b = &ctx.branches[j];
    let fluid = &*ctx.fluid_of(state, b.from_idx)?;
    let m = machine_in_at_state(ctx, state, j)?;
    let inlet = MachineInlet {
        p: m.p_in,
        t: m.t_in,
    };
    let forward = m.mdot > 0.0;
    let dh = isentropic_dh(fluid, &m).unwrap_or(f64::NAN);
    let w = work_into_fluid(b, fluid, &m)?;
    let outlet_temperature = if forward {
        safe_state_ph(fluid, m.p_out, m.h_in + w / m.mdot)?.t
    } else {
        m.t_in
    };
    let out = match b.closure {
        MomentumClosure::Compressor => {
            let c: &Compressor = b.compressor()?;
            let pt = c.operating_point(&inlet, m.p_out);
            let omega = c.speed * RPM_TO_RAD_S;
            TurbomachinePerformance {
                speed: c.speed,
                corrected_speed: pt.map.corrected_speed,
                corrected_flow: pt.map.corrected_flow,
                pressure_ratio: m.p_out / m.p_in,
                efficiency: pt.efficiency,
                power: w,
                torque: if omega > 0.0 { w / omega } else { 0.0 },
                isentropic_enthalpy_change: dh.abs(),
                outlet_temperature,
                surge_margin: pt.map.surge_margin,
                surge: pt.map.flags.surge,
                choke: pt.map.flags.choke,
                outside_map: pt.map.flags.below_speed || pt.map.flags.above_speed,
            }
        }
        _ => {
            let t: &Turbine = b.turbine()?;
            let dh_s = (-dh).max(0.0);
            let pt = t.operating_point(&inlet, m.p_out, dh_s, ideal_gas(fluid));
            let torque = if forward && m.p_in > m.p_out {
                t.torque(m.mdot, dh_s, &pt)
            } else {
                0.0
            };
            let f = pt.map.flags;
            TurbomachinePerformance {
                speed: t.speed,
                corrected_speed: pt.map.corrected_speed,
                corrected_flow: pt.map.corrected_flow,
                pressure_ratio: m.p_in / m.p_out,
                efficiency: pt.efficiency,
                power: -w,
                torque,
                isentropic_enthalpy_change: dh.abs(),
                outlet_temperature,
                surge_margin: None,
                surge: false,
                choke: f.choke,
                outside_map: f.below_speed || f.above_speed || f.outside_pressure_ratio,
            }
        }
    };
    Ok(out)
}

/// Warnings for machines outside their maps, or run outside their normal
/// operation, at a steady state with branch flow `mdot` \[kg/s\].
pub fn turbomachine_warnings(
    id: &BranchId,
    kind: &str,
    p: &TurbomachinePerformance,
    mdot: f64,
) -> Vec<String> {
    let mut out = Vec::new();
    if kind == "compressor" && mdot > 0.0 && p.pressure_ratio < 1.0 {
        out.push(format!(
            "{kind} {id}: compressor below pressure ratio 1 ({:.4}); the flow expands through it and the work is taken as \u{03b7}\u{00b7}\u{0394}h_s, the machine delivers {:.4e} W to its shaft",
            p.pressure_ratio, -p.power
        ));
    }
    if kind == "turbine" && mdot < 0.0 {
        out.push(format!(
            "{kind} {id}: the flow runs backwards through the turbine ({:.4e} kg/s, to \u{2192} from); a reversed turbine does no work and passes the flow without an enthalpy change",
            mdot
        ));
    }
    if p.surge {
        out.push(format!(
            "{kind} {id}: the operating point lies left of the surge line (pressure ratio {:.4} at corrected speed {:.1} rpm); the map is extrapolated and the compressor would surge",
            p.pressure_ratio, p.corrected_speed
        ));
    }
    if p.choke && kind == "compressor" {
        out.push(format!(
            "{kind} {id}: the operating point lies beyond the choke end of the speed line (pressure ratio {:.4}); the map is extrapolated",
            p.pressure_ratio
        ));
    }
    if p.outside_map {
        out.push(format!(
            "{kind} {id}: the operating point lies outside the map (corrected speed {:.1} rpm, pressure ratio {:.4}); the map is extended as the manual describes",
            p.corrected_speed, p.pressure_ratio
        ));
    }
    out
}

// ---------------------------------------------------------------------------
// Shafts
// ---------------------------------------------------------------------------

/// Resolve the shafts of a config to branch indices (validated config).
pub fn build_shafts(
    config: Option<&Vec<ShaftConfig>>,
    branch_index: &HashMap<BranchId, usize>,
    branches: &[SolverBranch],
) -> SolverResult<Vec<SolverShaft>> {
    let mut out = Vec::new();
    for s in config.into_iter().flatten() {
        let mut members = Vec::new();
        let speed = s.speed.resolved();
        let mut speed_ref = speed.abs();
        for m in &s.members {
            let j = *branch_index.get(&m.branch).ok_or(SolverError::Invariant(
                "shaft member does not resolve to a branch",
            ))?;
            let g = m.gear_ratio.unwrap_or(1.0);
            let any = branches[j].component.as_any();
            let n = if let Some(p) = any.downcast_ref::<Pump>() {
                p.speed.map_or(0.0, |s| s.rated)
            } else if let Some(t) = any.downcast_ref::<Turbine>() {
                t.speed
            } else if let Some(c) = any.downcast_ref::<Compressor>() {
                c.speed
            } else {
                0.0
            };
            speed_ref = speed_ref.max(n / g);
            members.push((j, g));
        }
        out.push(SolverShaft {
            id: s.id.clone(),
            members,
            inertia: s.inertia.as_ref().map_or(f64::NAN, |p| p.resolved()),
            friction_torque: s.friction_torque.as_ref().map_or(0.0, |p| p.resolved()),
            damping: s.damping.as_ref().map_or(0.0, |p| p.resolved()),
            motor_torque: s.motor_torque.as_ref().map_or(0.0, |p| p.resolved()),
            motor_schedule: s.motor_torque_schedule.clone(),
            speed,
            speed_ref: if speed_ref > 0.0 { speed_ref } else { 1.0 },
        });
    }
    Ok(out)
}

/// Write each shaft's speed to its members.
pub fn apply_shaft_speeds(ctx: &mut SolverContext) {
    let shafts = std::mem::take(&mut ctx.shafts);
    for s in &shafts {
        for &(j, g) in &s.members {
            let n = s.speed * g;
            let any = ctx.branches[j].component.as_any_mut();
            if let Some(p) = any.downcast_mut::<Pump>() {
                p.set_speed(n);
            } else if let Some(t) = any.downcast_mut::<Turbine>() {
                t.set_speed(n);
            } else if let Some(c) = any.downcast_mut::<Compressor>() {
                c.set_speed(n);
            }
        }
    }
    ctx.shafts = shafts;
}

/// Torques on shaft `k` at `state` and time `t` (`None` for steady).
#[derive(Debug, Clone)]
pub struct ShaftTorques {
    /// Gear-weighted member torques \[N·m\], in member order.
    pub members: Vec<f64>,
    pub motor: f64,
    /// Friction (when turning) plus viscous loss \[N·m\].
    pub loss: f64,
    pub net: f64,
}

fn motor_torque(s: &SolverShaft, t: Option<f64>) -> f64 {
    match (&s.motor_schedule, t) {
        (Some(sched), Some(t)) if !sched.is_empty() => interpolate_schedule(sched, t),
        (Some(sched), None) if !sched.is_empty() => interpolate_schedule(sched, 0.0),
        _ => s.motor_torque,
    }
}

pub fn shaft_torques(
    ctx: &SolverContext,
    state: &StepState,
    k: usize,
    t: Option<f64>,
) -> SolverResult<ShaftTorques> {
    let s = &ctx.shafts[k];
    let mut members = Vec::with_capacity(s.members.len());
    let mut drive = 0.0;
    for &(j, g) in &s.members {
        let tau = g * member_torque(ctx, state, j)?;
        drive += tau;
        members.push(tau);
    }
    let motor = motor_torque(s, t);
    drive += motor;
    let omega = s.speed * RPM_TO_RAD_S;
    let friction = if omega > 0.0 {
        s.friction_torque
    } else {
        drive.clamp(0.0, s.friction_torque)
    };
    let loss = friction + s.damping * omega;
    Ok(ShaftTorques {
        members,
        motor,
        loss,
        net: drive - loss,
    })
}

/// Advance every shaft by one accepted step `dt` ending at `t`, then write
/// the new speeds to the members.  Implicit Euler in the viscous loss:
/// `ω₁ = (ω₀ + dt/I (τ_drive − τ_f)) / (1 + dt c/I)`, ω ≥ 0.  A shaft at
/// rest stays at rest while its drive does not exceed the friction torque.
pub fn advance_shafts(ctx: &mut SolverContext, state: &StepState, dt: f64, t: f64) {
    if ctx.shafts.is_empty() {
        return;
    }
    for k in 0..ctx.shafts.len() {
        // A torque that cannot be evaluated (failed property call at the
        // accepted state) holds the shaft speed for this step.
        let Ok(tq) = shaft_torques(ctx, state, k, Some(t)) else {
            continue;
        };
        let s = &mut ctx.shafts[k];
        let omega = s.speed * RPM_TO_RAD_S;
        let drive = tq.net + tq.loss - s.damping * omega; // members + motor
        let next = if !(omega > 0.0) && drive <= s.friction_torque {
            0.0
        } else {
            let i = s.inertia;
            ((omega + dt / i * (drive - s.friction_torque)) / (1.0 + dt * s.damping / i)).max(0.0)
        };
        s.speed = next / RPM_TO_RAD_S;
    }
    apply_shaft_speeds(ctx);
}

/// Shaft speeds (the time-integrated state), for snapshot and restore.
pub fn shaft_speeds(ctx: &SolverContext) -> Vec<f64> {
    ctx.shafts.iter().map(|s| s.speed).collect()
}

pub fn restore_shaft_speeds(ctx: &mut SolverContext, speeds: &[f64]) {
    for (s, &n) in ctx.shafts.iter_mut().zip(speeds) {
        s.speed = n;
    }
    apply_shaft_speeds(ctx);
}

/// Shaft speeds over their reference speeds, for the adaptive error norm.
pub fn shaft_dynamic_state(ctx: &SolverContext) -> Vec<f64> {
    ctx.shafts.iter().map(|s| s.speed / s.speed_ref).collect()
}

/// The steady or transient report of shaft `k`.
pub fn shaft_result(
    ctx: &SolverContext,
    state: &StepState,
    k: usize,
    t: Option<f64>,
    iterations: Option<u32>,
) -> SolverResult<ShaftResult> {
    let s = &ctx.shafts[k];
    let tq = shaft_torques(ctx, state, k, t)?;
    Ok(ShaftResult {
        speed: s.speed,
        member_torques: s
            .members
            .iter()
            .zip(&tq.members)
            .map(|(&(j, _), &tau)| (ctx.branches[j].id.clone(), tau))
            .collect(),
        motor_torque: tq.motor,
        loss_torque: tq.loss,
        net_torque: tq.net,
        iterations,
    })
}

/// One sample of every shaft at `state` and time `t`, at the shafts'
/// current speeds.
pub fn shaft_samples(
    ctx: &SolverContext,
    state: &StepState,
    t: f64,
) -> SolverResult<Vec<ShaftResult>> {
    (0..ctx.shafts.len())
        .map(|k| shaft_result(ctx, state, k, Some(t), None))
        .collect()
}

/// Append `samples` (one per shaft, in shaft order) to `hist`.
pub fn push_shaft_samples(
    ctx: &SolverContext,
    samples: &[ShaftResult],
    hist: &mut IndexMap<String, ShaftHistory>,
) {
    for (s, r) in ctx.shafts.iter().zip(samples) {
        let h = hist.entry(s.id.clone()).or_default();
        h.speed.push(r.speed);
        h.motor_torque.push(r.motor_torque);
        h.loss_torque.push(r.loss_torque);
        h.net_torque.push(r.net_torque);
        for (b, tq) in &r.member_torques {
            h.member_torques.entry(b.to_string()).or_default().push(*tq);
        }
    }
}

/// Append one sample of every shaft to `hist`.
pub fn record_shafts(
    ctx: &SolverContext,
    state: &StepState,
    t: f64,
    hist: &mut IndexMap<String, ShaftHistory>,
) -> SolverResult<()> {
    let samples = shaft_samples(ctx, state, t)?;
    push_shaft_samples(ctx, &samples, hist);
    Ok(())
}

// ---------------------------------------------------------------------------
// Steady speed balance
// ---------------------------------------------------------------------------

/// Outer iterations of the steady shaft balance.
pub const SHAFT_MAX_ITER: usize = 60;

/// Net torque at which a steady shaft is balanced, relative to the sum of
/// the magnitudes of its torques.  The inner solves converge their
/// residuals far below this, so the balance is limited by the secant, not by
/// solver noise.
pub const SHAFT_TORQUE_REL_TOL: f64 = 1e-8;

/// Relative speed change at which the secant has stalled at the root
/// (rounding of the inner solve).
const SHAFT_SPEED_REL_STEP: f64 = 1e-12;

/// Relative net torque below which a stalled secant is at the root.
const SHAFT_STALL_REL_TOL: f64 = 1e-6;

/// First secant step as a fraction of the speed.
const SHAFT_FIRST_STEP: f64 = 0.05;

/// Ceiling of the steady speed search over the shaft's reference speed: a
/// shaft that still accelerates there has no balance (a runaway, for
/// example above the top map speed line, where the map is held).
const SHAFT_MAX_SPEED_FACTOR: f64 = 10.0;

/// Outcome of the steady shaft balance.
#[derive(Debug, Clone)]
pub struct ShaftBalance {
    pub iterations: u32,
    pub converged: bool,
}

/// Torque magnitude scale of shaft `k`.
fn torque_scale(tq: &ShaftTorques) -> f64 {
    let s: f64 = tq.members.iter().map(|t| t.abs()).sum::<f64>() + tq.motor.abs() + tq.loss.abs();
    s.max(1e-12)
}

/// Drive every shaft's net torque to zero by re-solving the network at
/// updated speeds.  `solve` runs one network solve on the current context and
/// state (warm-started) and reports whether it converged.
pub fn balance_shafts(
    ctx: &mut SolverContext,
    state: &mut StepState,
    solve: &mut dyn FnMut(&mut SolverContext, &mut StepState) -> SolverResult<bool>,
) -> SolverResult<ShaftBalance> {
    let n = ctx.shafts.len();
    let mut prev: Vec<Option<(f64, f64)>> = vec![None; n];
    let mut lo: Vec<Option<f64>> = vec![None; n]; // F > 0 (accelerating)
    let mut hi: Vec<Option<f64>> = vec![None; n]; // F < 0
    for it in 0..SHAFT_MAX_ITER {
        let mut done = true;
        let mut balanced_all = true;
        let mut next = Vec::with_capacity(n);
        for k in 0..n {
            let tq = shaft_torques(ctx, state, k, None)?;
            let s = &ctx.shafts[k];
            let w = s.speed;
            let f = tq.net;
            let stalled_at_rest = !(w > 0.0) && f <= 0.0;
            let balanced = f.abs() <= SHAFT_TORQUE_REL_TOL * torque_scale(&tq) || stalled_at_rest;
            let stepped =
                prev[k].is_some_and(|(wp, _)| (w - wp).abs() <= SHAFT_SPEED_REL_STEP * s.speed_ref);
            if balanced || stepped {
                // A stalled secant counts as balanced only near the root
                // (inner-solve rounding), not at the search ceiling.
                balanced_all &= balanced || f.abs() <= SHAFT_STALL_REL_TOL * torque_scale(&tq);
                next.push(w);
                continue;
            }
            done = false;
            if f > 0.0 {
                lo[k] = Some(lo[k].map_or(w, |l: f64| l.max(w)));
            } else {
                hi[k] = Some(hi[k].map_or(w, |h: f64| h.min(w)));
            }
            let mut cand = match prev[k] {
                Some((wp, fp)) if fp != f => w - f * (w - wp) / (f - fp),
                _ => {
                    let base = if w > 0.0 { w } else { s.speed_ref };
                    base * (1.0 + SHAFT_FIRST_STEP * f.signum())
                }
            };
            match (lo[k], hi[k]) {
                (Some(a), Some(b)) => {
                    let (l, h) = if a < b { (a, b) } else { (b, a) };
                    if !(cand > l && cand < h) {
                        cand = 0.5 * (l + h);
                    }
                }
                _ => {
                    let base = if w > 0.0 { w } else { s.speed_ref };
                    cand = cand.clamp(0.5 * base, 2.0 * base);
                }
            }
            prev[k] = Some((w, f));
            next.push(cand.clamp(0.0, SHAFT_MAX_SPEED_FACTOR * s.speed_ref));
        }
        if done {
            return Ok(ShaftBalance {
                iterations: it as u32,
                converged: balanced_all,
            });
        }
        for (s, w) in ctx.shafts.iter_mut().zip(next) {
            s.speed = w;
        }
        apply_shaft_speeds(ctx);
        if !solve(ctx, state)? {
            return Ok(ShaftBalance {
                iterations: it as u32 + 1,
                converged: false,
            });
        }
    }
    Ok(ShaftBalance {
        iterations: SHAFT_MAX_ITER as u32,
        converged: false,
    })
}
