//! Solid/ambient thermal subsystem (`solver/thermal.ts`).
//!
//! Solid-node temperatures are solved in their own small Newton iteration
//! ([`solve_thermal_subsystem`]), segregated from the fluid unknowns: the
//! fluid side sees the walls through the conductor heat rates, and the wall
//! side sees the fluid through the (frozen) h map and fluid temperatures.  One
//! shared assembly function produces both the residual and its EXACT analytic
//! Jacobian, and the probe hook ([`probe_thermal_subsystem`]) exposes the same
//! assembly to the FD-vs-analytic Jacobian guard tests so probe and production
//! can never drift.

use super::conductor_h::{HMap, effective_h};
use super::linalg::solve_dense;
use super::types::{
    ConductorEntry, ConductorKind, SolverContext, SolverError, SolverResult, StepState,
};
use crate::js_compat::{js_max, js_min, js_pow};

pub const STEFAN_BOLTZMANN: f64 = 5.670374419e-8;

/// Conductor conductance G \[W/K\].  `t` is the candidate step's END time
/// (backward Euler): a `{ timeTable }` k reads its constant-for-the-step value
/// k(t) here.  Reading a time table with NO time context (steady solves) is
/// an error — validation rejects steady + timeTable first; this is the
/// solver-side defense so a time-varying property is never silently evaluated
/// at t = 0.
fn conductance(
    ctx: &SolverContext,
    k_idx: usize,
    t_from: f64,
    t_to: f64,
    h_map: Option<&HMap>,
    t: Option<f64>,
) -> SolverResult<f64> {
    let cond = &ctx.conductors[k_idx];
    match cond.kind {
        ConductorKind::Conduction { k, area, length } => {
            let kv = if let Some(curve) = &cond.k_time_curve {
                let Some(t) = t else {
                    return Err(SolverError::msg(format!(
                        "conductor {}: k timeTable requires a transient solve time (no steady-state meaning)",
                        cond.id
                    )));
                };
                curve.value(t)
            } else {
                // T-dependent k is evaluated at the endpoint mean temperature
                // (the standard mean-property approximation for a 1-D link;
                // exact for constant k).
                match &cond.k_curve {
                    Some(curve) => curve.value(0.5 * (t_from + t_to)),
                    None => k.unwrap_or(f64::NAN),
                }
            };
            Ok((kv * area) / length)
        }
        ConductorKind::Convection { area, .. } => Ok(effective_h(ctx, h_map, k_idx) * area),
        // Radiation has no single linear conductance: the T⁴ law is handled
        // explicitly by both callers before this function is reached.
        ConductorKind::Radiation { .. } => Err(SolverError::msg(format!(
            "conductor {}: getConductance is undefined for kind \"radiation\"",
            cond.id
        ))),
    }
}

/// Heat rate from → to \[W\] (`computeConductorHeatRate`).
pub fn compute_conductor_heat_rate(
    ctx: &SolverContext,
    k_idx: usize,
    t_from: f64,
    t_to: f64,
    h_map: Option<&HMap>,
    t: Option<f64>,
) -> SolverResult<f64> {
    let cond: &ConductorEntry = &ctx.conductors[k_idx];
    if let ConductorKind::Radiation {
        emissivity,
        area,
        view_factor,
    } = cond.kind
    {
        return Ok(STEFAN_BOLTZMANN
            * emissivity
            * area
            * view_factor
            * (js_pow(t_from, 4.0) - js_pow(t_to, 4.0)));
    }
    let g = conductance(ctx, k_idx, t_from, t_to, h_map, t)?;
    Ok(g * (t_from - t_to))
}

/// Options of one thermal solve.
#[derive(Debug, Clone, Copy, Default)]
pub struct ThermalOptions<'a> {
    pub dt: Option<f64>,
    pub prev_state: Option<&'a StepState>,
    pub t: Option<f64>,
}

/// Assemble the solid/ambient thermal-subsystem residual f and its EXACT
/// analytic Jacobian J = ∂f/∂T at the current solid temperatures (or at
/// `t_vec`, indexed by thermal unknown, without mutating state).
///
/// Residual f\[i\] = net heat INTO solid node i (0 at steady state):
///   - transient storage −(m/dt)·(H(T_i) − H(T_i_old)), H(T) = ∫ cp dT — the
///     ENTHALPY form, exact for the piecewise-linear cp curve; constant cp
///     keeps the legacy m·cp·ΔT/dt form bit-identical; a TIME-dependent cp is
///     frozen at the candidate step's END time;
///   - heatInput source +Q_i;
///   - conductors ∓Q per endpoint.  Conduction with T-dependent k uses k(Tm),
///     Tm = (Tf+Tt)/2, with exact derivative terms
///     ∂Q/∂Tf = G + G'(Tm)·(Tf−Tt)/2, ∂Q/∂Tt = −G + G'(Tm)·(Tf−Tt)/2.
///     Convection (fixed h map) is linear; radiation carries the exact
///     σ·ε·A·F·4T³ derivative.
fn assemble(
    ctx: &SolverContext,
    state: &StepState,
    options: ThermalOptions<'_>,
    h_map: Option<&HMap>,
    t_vec: Option<&[f64]>,
    f: &mut [f64],
    jac: &mut [Vec<f64>],
) -> SolverResult<()> {
    let n = ctx.n_solid;
    for v in f.iter_mut() {
        *v = 0.0;
    }
    for row in jac.iter_mut() {
        for v in row.iter_mut() {
            *v = 0.0;
        }
    }
    let temp_of_solid = |k: usize| -> f64 {
        match (ctx.solid_index[k], t_vec) {
            (Some(si), Some(tv)) => tv[si],
            _ => state.solid_t[k],
        }
    };
    let temp_of = |r: super::types::TempRef| -> f64 {
        match r {
            super::types::TempRef::Solid(k) => temp_of_solid(k),
            other => other.temperature(state),
        }
    };

    for i in 0..n {
        let k = ctx.solid_unknowns[i];
        let node = &ctx.solid_nodes[k];
        if let (Some(dt), Some(prev)) = (options.dt, options.prev_state) {
            if let Some(cp_curve) = &ctx.solid_cp_curves[k] {
                let m = node.mass.unwrap_or(0.0);
                if m > 0.0 {
                    let t_old = prev.solid_t[k];
                    let t_curr = temp_of_solid(k);
                    f[i] -= (m / dt) * (cp_curve.integral(t_curr) - cp_curve.integral(t_old));
                    jac[i][i] -= (m / dt) * cp_curve.value(t_curr);
                }
            } else if let Some(cp_time) = &ctx.solid_cp_time_curves[k] {
                // Time-varying cp: FROZEN at the candidate step's end time.
                let Some(t) = options.t else {
                    return Err(SolverError::msg(format!(
                        "solid node {}: cp timeTable requires a transient solve time (no steady-state meaning)",
                        node.id
                    )));
                };
                let m = node.mass.unwrap_or(0.0);
                if m > 0.0 {
                    let mc = m * cp_time.value(t);
                    let t_old = prev.solid_t[k];
                    let t_curr = temp_of_solid(k);
                    f[i] -= (mc / dt) * (t_curr - t_old);
                    jac[i][i] -= mc / dt;
                }
            } else {
                // Constant-cp legacy path; scale = 1 keeps the legacy
                // arithmetic EXACTLY (explicit guard — no rounding).
                let cp_scale = ctx.closure_params.solid_cp_scale;
                let mc_base = node.mass.unwrap_or(0.0) * node.cp_const.unwrap_or(0.0);
                let mc = if cp_scale == 1.0 {
                    mc_base
                } else {
                    mc_base * cp_scale
                };
                if mc > 0.0 {
                    let t_old = prev.solid_t[k];
                    let t_curr = temp_of_solid(k);
                    f[i] -= (mc / dt) * (t_curr - t_old);
                    jac[i][i] -= mc / dt;
                }
            }
        }
        f[i] += ctx.heat_input_of_solid(k);
    }

    for (ci, cond) in ctx.conductors.iter().enumerate() {
        let t_from = temp_of(cond.from_ref);
        let t_to = temp_of(cond.to_ref);
        // positive = from -> to
        let q = compute_conductor_heat_rate(ctx, ci, t_from, t_to, h_map, options.t)?;
        let from_solid = match cond.from_ref {
            super::types::TempRef::Solid(k) => ctx.solid_index[k],
            _ => None,
        };
        let to_solid = match cond.to_ref {
            super::types::TempRef::Solid(k) => ctx.solid_index[k],
            _ => None,
        };

        let (dq_dt_from, dq_dt_to);
        if let ConductorKind::Radiation {
            emissivity,
            area,
            view_factor,
        } = cond.kind
        {
            let coef = 4.0 * STEFAN_BOLTZMANN * emissivity * area * view_factor;
            dq_dt_from = coef * js_pow(t_from, 3.0);
            dq_dt_to = -coef * js_pow(t_to, 3.0);
        } else {
            let g = conductance(ctx, ci, t_from, t_to, h_map, options.t)?;
            let mut a = g;
            let mut b = -g;
            if let (ConductorKind::Conduction { area, length, .. }, Some(k_curve)) =
                (&cond.kind, &cond.k_curve)
            {
                // Q = G(Tm)·(Tfrom − Tto) ⇒ both endpoints get
                // +G'(Tm)·(Tfrom − Tto)/2.  (A k time curve contributes NO
                // T-slope term: its k is a step-frozen constant.)
                let dg_dtm = (k_curve.slope(0.5 * (t_from + t_to)) * area) / length;
                let dg = dg_dtm * 0.5 * (t_from - t_to);
                a += dg;
                b += dg;
            }
            dq_dt_from = a;
            dq_dt_to = b;
        }

        // Residual: heat INTO the node
        if let Some(i) = from_solid {
            f[i] -= q;
            jac[i][i] += -dq_dt_from;
            if let Some(j) = to_solid {
                jac[i][j] += -dq_dt_to;
            }
        }
        if let Some(j) = to_solid {
            f[j] += q;
            jac[j][j] += dq_dt_to;
            if let Some(i) = from_solid {
                jac[j][i] += dq_dt_from;
            }
        }
    }
    Ok(())
}

/// Result of [`probe_thermal_subsystem`].
#[derive(Debug, Clone)]
pub struct ThermalProbe {
    pub ids: Vec<String>,
    pub f: Vec<f64>,
    pub j: Vec<Vec<f64>>,
}

/// TEST/PROBE HOOK: the solid-thermal residual f and its exact analytic
/// Jacobian J at the current state (or at `t_override`, indexed by thermal
/// unknown) WITHOUT mutating state.
pub fn probe_thermal_subsystem(
    ctx: &SolverContext,
    state: &StepState,
    options: ThermalOptions<'_>,
    h_map: Option<&HMap>,
    t_override: Option<&[f64]>,
) -> SolverResult<ThermalProbe> {
    let n = ctx.n_solid;
    let mut f = vec![0.0; n];
    let mut j = vec![vec![0.0; n]; n];
    assemble(ctx, state, options, h_map, t_override, &mut f, &mut j)?;
    Ok(ThermalProbe {
        ids: ctx.solid_ids.clone(),
        f,
        j,
    })
}

/// Outcome of [`solve_thermal_subsystem`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThermalSolve {
    pub converged: bool,
    pub max_delta_t: f64,
}

/// Solve the solid/ambient thermal subsystem with a dedicated Newton
/// iteration.  Conduction and convection are linear; radiation is handled via
/// its exact Jacobian.
pub fn solve_thermal_subsystem(
    ctx: &SolverContext,
    state: &mut StepState,
    options: ThermalOptions<'_>,
    tol: f64,
    h_map: Option<&HMap>,
) -> SolverResult<ThermalSolve> {
    let n = ctx.n_solid;
    if n == 0 {
        return Ok(ThermalSolve {
            converged: true,
            max_delta_t: 0.0,
        });
    }
    let max_iter = 100;
    let mut converged = false;
    let mut max_delta_t = 0.0;
    let mut f = vec![0.0; n];
    let mut jac = vec![vec![0.0; n]; n];
    let mut rhs = vec![0.0; n];
    for _ in 0..max_iter {
        assemble(ctx, state, options, h_map, None, &mut f, &mut jac)?;
        for i in 0..n {
            rhs[i] = -f[i];
        }
        // Newton step: J · dT = −f
        let d_t = solve_dense(&jac, &rhs);
        max_delta_t = 0.0;
        for i in 0..n {
            let k = ctx.solid_unknowns[i];
            let old_t = state.solid_t[k];
            // Limit the temperature step to avoid wild Newton overshoot in
            // radiation-dominated cases.
            let clamped = js_max(-100.0, js_min(100.0, d_t[i]));
            let new_t = js_max(1.0, old_t + clamped);
            max_delta_t = js_max(max_delta_t, clamped.abs());
            state.solid_t[k] = new_t;
        }
        if max_delta_t < tol * 100.0 {
            converged = true;
            break;
        }
    }
    Ok(ThermalSolve {
        converged,
        max_delta_t,
    })
}
