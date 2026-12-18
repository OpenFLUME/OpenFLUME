//! Solid/ambient thermal subsystem.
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
use super::matrix::Matrix;
use super::types::{
    ConductorEntry, ConductorKind, SolverContext, SolverError, SolverResult, StepState,
};
use crate::dual::{constant, variable};
use crate::js_compat::{js_max, js_min, js_pow};
use crate::schema::{HeatPipeSteadyResult, NodeId, ThermoelectricSteadyResult};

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
                    return Err(SolverError::ConductorTimeTableWithoutTime {
                        conductor: cond.id.clone(),
                    });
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
        ConductorKind::Radiation { .. } => Err(SolverError::RadiationConductance {
            conductor: cond.id.clone(),
        }),
        // Both have their own heat-rate laws (`two_port_link`).
        ConductorKind::HeatPipe(_) | ConductorKind::Thermoelectric(_) => {
            Err(SolverError::NoLinearConductance {
                conductor: cond.id.clone(),
            })
        }
    }
}

/// Heat leaving the `from` node and entering the `to` node of a heat-pipe
/// or thermoelectric conductor, with their exact partial derivatives.  The
/// two differ for a thermoelectric module by the electrical power.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TwoPortLink {
    q_from: f64,
    q_to: f64,
    dq_from_dt_from: f64,
    dq_from_dt_to: f64,
    dq_to_dt_from: f64,
    dq_to_dt_to: f64,
}

/// The [`TwoPortLink`] of conductor `cond`; `None` for the kinds with a
/// single from → to heat rate.
fn two_port_link(
    cond: &ConductorEntry,
    t_from: f64,
    t_to: f64,
    t: Option<f64>,
) -> Option<TwoPortLink> {
    match &cond.kind {
        ConductorKind::HeatPipe(hp) => {
            let by_from = hp.evaluate(variable(t_from), constant(t_to)).q;
            let by_to = hp.evaluate(constant(t_from), variable(t_to)).q;
            Some(TwoPortLink {
                q_from: by_from.v,
                q_to: by_from.v,
                dq_from_dt_from: by_from.d,
                dq_from_dt_to: by_to.d,
                dq_to_dt_from: by_from.d,
                dq_to_dt_to: by_to.d,
            })
        }
        ConductorKind::Thermoelectric(te) => {
            let current = te.current_at(t);
            let by_from = te.heats(current, variable(t_from), constant(t_to));
            let by_to = te.heats(current, constant(t_from), variable(t_to));
            Some(TwoPortLink {
                q_from: by_from.q_cold.v,
                q_to: by_from.q_hot.v,
                dq_from_dt_from: by_from.q_cold.d,
                dq_from_dt_to: by_to.q_cold.d,
                dq_to_dt_from: by_from.q_hot.d,
                dq_to_dt_to: by_to.q_hot.d,
            })
        }
        _ => None,
    }
}

/// Heat rate from → to \[W\] (`computeConductorHeatRate`).  For a
/// thermoelectric module it is the heat absorbed at the cold (`from`)
/// junction; the hot junction rejects that plus the electrical power.
pub fn compute_conductor_heat_rate(
    ctx: &SolverContext,
    k_idx: usize,
    t_from: f64,
    t_to: f64,
    h_map: Option<&HMap>,
    t: Option<f64>,
) -> SolverResult<f64> {
    let cond: &ConductorEntry = &ctx.conductors[k_idx];
    match &cond.kind {
        ConductorKind::HeatPipe(hp) => return Ok(hp.evaluate(t_from, t_to).q),
        ConductorKind::Thermoelectric(te) => {
            return Ok(te.heats(te.current_at(t), t_from, t_to).q_cold);
        }
        _ => {}
    }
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
    jac: &mut Matrix,
) -> SolverResult<()> {
    let n = ctx.n_solid;
    for v in f.iter_mut() {
        *v = 0.0;
    }
    jac.fill(0.0);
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
                    return Err(SolverError::SolidTimeTableWithoutTime {
                        node: node.id.clone(),
                    });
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
            // Latent enthalpy of a phase-change node, added to the sensible
            // storage of whichever cp form the node has.
            if let Some(pc) = &node.phase_change {
                let m = node.mass.unwrap_or(0.0);
                if m > 0.0 {
                    let t_old = prev.solid_t[k];
                    let t_curr = temp_of_solid(k);
                    f[i] -= (m / dt) * (pc.latent_enthalpy(t_curr) - pc.latent_enthalpy(t_old));
                    jac[i][i] -= (m / dt) * pc.latent_heat * pc.melt_fraction_slope(t_curr);
                }
            }
        }
        f[i] += ctx.heat_input_of_solid(k);
    }

    for (ci, cond) in ctx.conductors.iter().enumerate() {
        let t_from = temp_of(cond.from_ref);
        let t_to = temp_of(cond.to_ref);
        let from_solid = match cond.from_ref {
            super::types::TempRef::Solid(k) => ctx.solid_index[k],
            _ => None,
        };
        let to_solid = match cond.to_ref {
            super::types::TempRef::Solid(k) => ctx.solid_index[k],
            _ => None,
        };
        if let Some(link) = two_port_link(cond, t_from, t_to, options.t) {
            if let Some(i) = from_solid {
                f[i] -= link.q_from;
                jac[i][i] -= link.dq_from_dt_from;
                if let Some(j) = to_solid {
                    jac[i][j] -= link.dq_from_dt_to;
                }
            }
            if let Some(j) = to_solid {
                f[j] += link.q_to;
                jac[j][j] += link.dq_to_dt_to;
                if let Some(i) = from_solid {
                    jac[j][i] += link.dq_to_dt_from;
                }
            }
            continue;
        }
        // positive = from -> to
        let q = compute_conductor_heat_rate(ctx, ci, t_from, t_to, h_map, options.t)?;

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
    pub ids: Vec<NodeId>,
    pub f: Vec<f64>,
    pub j: Matrix,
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
    let mut j = Matrix::square(n);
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
    // Phase change and heat-pipe limits make the residual piecewise smooth;
    // a plain Newton step can cycle between the two sides of a kink there,
    // so those networks backtrack on the residual norm.  Every other network
    // takes the full step.
    let piecewise = ctx.solid_nodes.iter().any(|s| s.phase_change.is_some())
        || ctx
            .conductors
            .iter()
            .any(|c| matches!(c.kind, ConductorKind::HeatPipe(_)));
    let mut converged = false;
    let mut max_delta_t = 0.0;
    let mut f = vec![0.0; n];
    let mut jac = Matrix::square(n);
    let mut rhs = vec![0.0; n];
    let mut steps = vec![0.0; n];
    let mut f_trial = vec![0.0; n];
    let mut jac_trial = Matrix::square(n);
    for _ in 0..max_iter {
        assemble(ctx, state, options, h_map, None, &mut f, &mut jac)?;
        for i in 0..n {
            rhs[i] = -f[i];
        }
        // Newton step: J · dT = −f
        let d_t = solve_dense(&jac, &rhs);
        max_delta_t = 0.0;
        for i in 0..n {
            // Limit the temperature step to avoid wild Newton overshoot in
            // radiation-dominated cases.
            let clamped = js_max(-100.0, js_min(100.0, d_t[i]));
            max_delta_t = js_max(max_delta_t, clamped.abs());
            steps[i] = clamped;
        }
        if piecewise {
            // Scale the whole step to the 100 K bound instead of clamping
            // each component, so the trial direction stays the Newton
            // direction (a descent direction of the residual norm).
            let largest = d_t.iter().fold(0.0, |m: f64, v| js_max(m, v.abs()));
            let scale = if largest > 100.0 {
                100.0 / largest
            } else {
                1.0
            };
            for i in 0..n {
                steps[i] = d_t[i] * scale;
            }
            let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>();
            let f0 = norm(&f);
            let base: Vec<f64> = (0..n)
                .map(|i| state.solid_t[ctx.solid_unknowns[i]])
                .collect();
            let mut trial = vec![0.0; n];
            // Stop at the first heat pipe that switches between its
            // conductance and its limit along the step: the linearization of
            // one branch says nothing about the other, and on the capped
            // branch the weak slope of the limit in T_v points far away.
            let mut lambda = heat_pipe_switch_fraction(ctx, state, &base, &steps);
            // Halving 30 times reaches 1e-9 of the step, well below the
            // convergence threshold on the full step.
            for _ in 0..30 {
                for i in 0..n {
                    trial[i] = js_max(1.0, base[i] + lambda * steps[i]);
                }
                assemble(
                    ctx,
                    state,
                    options,
                    h_map,
                    Some(&trial),
                    &mut f_trial,
                    &mut jac_trial,
                )?;
                if norm(&f_trial) < f0 {
                    break;
                }
                lambda *= 0.5;
            }
            for i in 0..n {
                state.solid_t[ctx.solid_unknowns[i]] = trial[i];
            }
        } else {
            for i in 0..n {
                let k = ctx.solid_unknowns[i];
                let old_t = state.solid_t[k];
                state.solid_t[k] = js_max(1.0, old_t + steps[i]);
            }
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

/// Fraction λ ∈ (0, 1] of the Newton step `step` from the thermal unknowns
/// `base` at which the first heat pipe switches between its conductance
/// branch and its capped branch (g = G·|ΔT| − Q_max changes sign); 1 when
/// none switches.  g is not monotone along a step: it dips to −Q_max where
/// ΔT passes through zero, often over a sliver of the step.  The branch and
/// the sign of ΔT are sampled at 16 points and the first change of either
/// is bisected; a reversal stops the step where ΔT = 0, on the conductance
/// branch.  The fraction is floored at 1e-3 so a pipe on its switch point
/// does not stall the iteration.
fn heat_pipe_switch_fraction(
    ctx: &SolverContext,
    state: &StepState,
    base: &[f64],
    step: &[f64],
) -> f64 {
    const SAMPLES: usize = 16;
    const BISECTIONS: usize = 30;
    let at = |lambda: f64| -> Vec<f64> {
        base.iter()
            .zip(step)
            .map(|(b, d)| js_max(1.0, b + lambda * d))
            .collect()
    };
    let temp = |r: super::types::TempRef, tv: &[f64]| -> f64 {
        match r {
            super::types::TempRef::Solid(k) => match ctx.solid_index[k] {
                Some(i) => tv[i],
                None => state.solid_t[k],
            },
            other => other.temperature(state),
        }
    };
    let mut lambda: f64 = 1.0;
    for cond in &ctx.conductors {
        let ConductorKind::HeatPipe(hp) = &cond.kind else {
            continue;
        };
        let capped = |l: f64| {
            let tv = at(l);
            let (tf, tt) = (temp(cond.from_ref, &tv), temp(cond.to_ref, &tv));
            (hp.evaluate(tf, tt).at_limit(), tf >= tt)
        };
        let start = capped(0.0);
        let mut lo = 0.0;
        for k in 1..=SAMPLES {
            let hi = k as f64 / SAMPLES as f64;
            if hi >= lambda {
                break;
            }
            if capped(hi) != start {
                let (mut a, mut b) = (lo, hi);
                for _ in 0..BISECTIONS {
                    let m = 0.5 * (a + b);
                    if capped(m) == start {
                        a = m;
                    } else {
                        b = m;
                    }
                }
                lambda = js_min(lambda, js_max(1e-3, b));
                break;
            }
            lo = hi;
        }
    }
    lambda
}

/// Heat-pipe report of conductor `k_idx` at endpoint temperatures
/// `t_from`, `t_to`; `None` for other kinds.
pub fn heat_pipe_report(
    ctx: &SolverContext,
    k_idx: usize,
    t_from: f64,
    t_to: f64,
) -> Option<HeatPipeSteadyResult> {
    let ConductorKind::HeatPipe(hp) = &ctx.conductors[k_idx].kind else {
        return None;
    };
    let e = hp.evaluate(t_from, t_to);
    Some(HeatPipeSteadyResult {
        governing_limit: e.governing.as_str().to_string(),
        limit_heat_rate: e.q_limit,
        limit_margin: e.margin(),
        at_limit: e.at_limit(),
        capillary_limit: e.limits.capillary,
        sonic_limit: e.limits.sonic,
        entrainment_limit: e.limits.entrainment,
        boiling_limit: e.limits.boiling,
        viscous_limit: e.limits.viscous,
        conductance: e.conductance,
        vapor_temperature: e.vapor_temperature,
    })
}

/// Thermoelectric report of conductor `k_idx` (cold side `t_from`, hot
/// side `t_to`) at solve time `t`; `None` for other kinds.
pub fn thermoelectric_report(
    ctx: &SolverContext,
    k_idx: usize,
    t_from: f64,
    t_to: f64,
    t: Option<f64>,
) -> Option<ThermoelectricSteadyResult> {
    let ConductorKind::Thermoelectric(te) = &ctx.conductors[k_idx].kind else {
        return None;
    };
    let current = te.current_at(t);
    let heats = te.heats(current, t_from, t_to);
    let power = heats.q_hot - heats.q_cold;
    Some(ThermoelectricSteadyResult {
        current,
        heat_rejected: heats.q_hot,
        power,
        voltage: te.voltage(current, t_from, t_to),
        cop: if power != 0.0 {
            heats.q_cold / power
        } else {
            f64::NAN
        },
    })
}

/// Melt fraction of solid node `solid` (index into `solid_nodes`) at `t`;
/// `None` without a phase change.
pub fn melt_fraction(ctx: &SolverContext, solid: usize, t: f64) -> Option<f64> {
    ctx.solid_nodes[solid]
        .phase_change
        .as_ref()
        .map(|pc| pc.melt_fraction(t))
}
