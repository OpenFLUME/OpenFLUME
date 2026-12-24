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
use super::linalg::{solve_dense, solve_dense_multi};
use super::matrix::Matrix;
use super::types::{
    ConductorEntry, ConductorKind, SolverContext, SolverError, SolverResult, StepState, TempRef,
};
use crate::dual::{constant, variable};
use crate::js_compat::{js_max, js_min, js_pow};
use crate::scalar::Scalar;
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
    // The condensing films of tank wall bands: h_c·A_dry·(T_s − T_w) into
    // the wall, with the surface temperature and the film area of `state`
    // (`solver::tanks`).
    for tank in &ctx.tanks {
        for (band, film) in tank.bands.iter().zip(tank.films(ctx, state)) {
            let (Some(film), Some(i)) = (film, ctx.solid_index[band.solid]) else {
                continue;
            };
            let t_s = ctx.node_fluid[tank.ullage]
                .saturation(state.node_p[tank.ullage])
                .map_or(f64::NAN, |s| s.tsat);
            f[i] += film.g_wall * (t_s - temp_of_solid(band.solid));
            jac[i][i] -= film.g_wall;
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
    /// Largest solid |ΔT| of the last Newton step \[K\].
    pub max_delta_t: f64,
    /// Largest solid |ΔT| over the whole solve, from the temperatures it
    /// started at \[K\].
    pub max_change_t: f64,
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
            max_change_t: 0.0,
        });
    }
    let max_iter = 100;
    // Phase change and heat-pipe limits switch between branches.  Their
    // corners are blended to C¹ (`smooth`), but the curvature inside a
    // band is high and the capped branch of a heat pipe is nearly flat in
    // T_v, so a full Newton step can overshoot far.  Those networks
    // backtrack on the residual norm.  Every other network takes the full
    // step.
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
    let start_t: Vec<f64> = (0..n)
        .map(|i| state.solid_t[ctx.solid_unknowns[i]])
        .collect();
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
            let mut lambda = heat_pipe_reversal_fraction(ctx, state, &steps);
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
    let mut max_change_t = 0.0;
    for (i, t0) in start_t.iter().enumerate() {
        max_change_t = js_max(
            max_change_t,
            (state.solid_t[ctx.solid_unknowns[i]] - t0).abs(),
        );
    }
    Ok(ThermalSolve {
        converged,
        max_delta_t,
        max_change_t,
    })
}

/// Linearized response of the solid-node temperatures to the temperatures of
/// the internal fluid nodes they convect with: T_s(T_f) = T_base + S·(T_f −
/// T_f0), with S = −J_ss⁻¹·J_sf and T_base one Newton step of the wall rows
/// from the current state, all at the frozen h map.
///
/// The wall subsystem is solved segregated from the fluid unknowns.  A fluid
/// energy balance that reads the walls at their last solved temperatures
/// makes the outer loop a block Gauss–Seidel iteration whose contraction
/// factor per outer, for one tie of conductance G between capacity rates
/// C_f and C_s, is G²/((G + C_f)(G + C_s)): it tends to 1 as G grows, the
/// state-settling bar stops it early, and the heat the fluid received
/// differs from the heat the wall gave by G times the last wall change.
/// Reading the walls through this response instead eliminates the wall rows
/// from the linearized coupled system (the Schur complement, static
/// condensation in the sense of Felippa, Park and Farhat, "Partitioned
/// analysis of coupled mechanical systems", Comput. Methods Appl. Mech.
/// Engrg. 190 (2001) 3247–3270).  For walls that are linear in T (constant or
/// time-frozen cp, conduction, convection) the response is exact, so the wall
/// solve that follows reproduces the temperatures the fluid used and both
/// ends of every tie carry the same heat to rounding.
#[derive(Debug, Clone)]
pub struct WallResponse {
    /// Internal fluid nodes with a convection conductor to a solid unknown,
    /// in conductor order.
    fluid_nodes: Vec<usize>,
    /// Position in `fluid_nodes` by fluid node index.
    fluid_slot: Vec<Option<usize>>,
    /// Fluid temperatures of the linearization \[K\], by slot.
    t_fluid0: Vec<f64>,
    /// Solid temperatures at `t_fluid0` \[K\], by thermal unknown.
    t_base: Vec<f64>,
    /// ∂T_s/∂T_f, thermal unknowns by slots.
    sens: Matrix,
}

impl WallResponse {
    /// The response at the current state, or `None` when no solid unknown
    /// convects with an internal fluid node.
    pub fn build(
        ctx: &SolverContext,
        state: &StepState,
        options: ThermalOptions<'_>,
        h_map: Option<&HMap>,
    ) -> SolverResult<Option<Self>> {
        let n = ctx.n_solid;
        if n == 0 {
            return Ok(None);
        }
        let mut fluid_slot = vec![None; ctx.nodes.len()];
        let mut fluid_nodes = Vec::new();
        let mut ties = Vec::new();
        for (ci, cond) in ctx.conductors.iter().enumerate() {
            let Some((i, node)) = solid_fluid_tie(ctx, ci) else {
                continue;
            };
            let slot = *fluid_slot[node].get_or_insert_with(|| {
                fluid_nodes.push(node);
                fluid_nodes.len() - 1
            });
            let g = conductance(
                ctx,
                ci,
                cond.from_ref.temperature(state),
                cond.to_ref.temperature(state),
                h_map,
                options.t,
            )?;
            ties.push((i, slot, g));
        }
        if ties.is_empty() {
            return Ok(None);
        }
        let m = fluid_nodes.len();
        let mut f = vec![0.0; n];
        let mut jac = Matrix::square(n);
        assemble(ctx, state, options, h_map, None, &mut f, &mut jac)?;
        // Right-hand sides: −f (the Newton step), then −∂f/∂T_f per slot.
        // The convection heat into the wall, G·(T_f − T_s), has ∂/∂T_f = G.
        let mut rhs = Matrix::zeros(n, m + 1);
        for i in 0..n {
            rhs[i][0] = -f[i];
        }
        for &(i, slot, g) in &ties {
            rhs[i][slot + 1] -= g;
        }
        let sol = solve_dense_multi(&jac, &rhs);
        let mut t_base = vec![0.0; n];
        let mut sens = Matrix::zeros(n, m);
        for i in 0..n {
            // The step limit of `solve_thermal_subsystem`.
            let step = js_max(-100.0, js_min(100.0, sol[i][0]));
            t_base[i] = state.solid_t[ctx.solid_unknowns[i]] + step;
            for g in 0..m {
                sens[i][g] = sol[i][g + 1];
            }
        }
        let finite = t_base.iter().all(|v| v.is_finite())
            && sens.rows().all(|row| row.iter().all(|v| v.is_finite()));
        if !finite {
            return Ok(None);
        }
        let t_fluid0 = fluid_nodes.iter().map(|&node| state.node_t[node]).collect();
        Ok(Some(Self {
            fluid_nodes,
            fluid_slot,
            t_fluid0,
            t_base,
            sens,
        }))
    }

    /// The fluid nodes the response depends on, by slot.
    pub fn fluid_nodes(&self) -> &[usize] {
        &self.fluid_nodes
    }

    /// The slot of fluid node `node`.
    pub fn slot(&self, node: usize) -> Option<usize> {
        self.fluid_slot.get(node).copied().flatten()
    }

    /// Fluid temperature of slot `g` at the linearization \[K\].
    pub fn t_fluid0(&self, g: usize) -> f64 {
        self.t_fluid0[g]
    }

    /// Solid temperature of thermal unknown `i` at the linearization \[K\].
    pub fn t_base(&self, i: usize) -> f64 {
        self.t_base[i]
    }

    /// ∂T_s/∂T_f of thermal unknown `i` and slot `g`.
    pub fn sensitivity(&self, i: usize, g: usize) -> f64 {
        self.sens[i][g]
    }

    /// Temperature of thermal unknown `i` at the fluid temperatures `t_f`
    /// (by slot) \[K\].
    pub fn temperature<S: Scalar>(&self, i: usize, t_f: &[S]) -> S {
        let mut t = S::constant(self.t_base[i]);
        for (g, &tf) in t_f.iter().enumerate() {
            let s = self.sens[i][g];
            if s != 0.0 {
                t += (tf - S::constant(self.t_fluid0[g])) * s;
            }
        }
        t
    }
}

/// Wall-tie mismatch of the internal fluid nodes tied to solid unknowns
/// (`convection_mismatch`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WallMismatch {
    /// Largest |mismatch| of a node \[W\].
    pub heat_w: f64,
    /// Largest |mismatch| of a node as a fraction of its tie heat.
    pub fraction: f64,
}

/// Convection mismatch of each internal fluid node tied to a solid unknown:
/// the heat its convection conductors carry at `state` against the heat its
/// energy balance received with the walls read through `wall` at the fluid
/// temperatures of `state`, both at the h map `h_map`.  It is the energy by
/// which that balance and the reported conductor heat disagree, reported in
/// watts and as a fraction of the larger of the node's tie heat
/// Σ|G·(T_s − T_f)| and `guard` \[W\]; `guard` keeps a tie that carries
/// almost no heat from demanding a fraction below round-off.
pub fn convection_mismatch(
    ctx: &SolverContext,
    state: &StepState,
    wall: &WallResponse,
    h_map: &HMap,
    guard: f64,
) -> WallMismatch {
    let t_f: Vec<f64> = wall.fluid_nodes.iter().map(|&n| state.node_t[n]).collect();
    let mut worst = WallMismatch::default();
    for &node in &wall.fluid_nodes {
        let n = &ctx.nodes[node];
        let (mut diff, mut tie) = (0.0, 0.0);
        for &k in &ctx.convection_conductors[node] {
            let cond = &ctx.conductors[k];
            let ConductorKind::Convection { area, .. } = cond.kind else {
                continue;
            };
            let other = if cond.from == n.id {
                cond.to_ref
            } else {
                cond.from_ref
            };
            let Some(i) = (match other {
                TempRef::Solid(s) => ctx.solid_index[s],
                _ => None,
            }) else {
                continue;
            };
            let t_read = wall.temperature(i, &t_f);
            let g = effective_h(ctx, Some(h_map), k) * area;
            diff += g * (other.temperature(state) - t_read);
            tie += (g * (other.temperature(state) - state.node_t[node])).abs();
        }
        worst.heat_w = js_max(worst.heat_w, diff.abs());
        worst.fraction = js_max(worst.fraction, diff.abs() / js_max(tie, guard));
    }
    worst
}

/// `(thermal unknown, fluid node)` of convection conductor `ci` when it ties
/// a solid unknown to an internal fluid node.
fn solid_fluid_tie(ctx: &SolverContext, ci: usize) -> Option<(usize, usize)> {
    let cond = &ctx.conductors[ci];
    if !matches!(cond.kind, ConductorKind::Convection { .. }) {
        return None;
    }
    let (solid, fluid) = match (cond.from_ref, cond.to_ref) {
        (TempRef::Solid(k), TempRef::Fluid(f)) | (TempRef::Fluid(f), TempRef::Solid(k)) => (k, f),
        _ => return None,
    };
    let i = ctx.solid_index[solid]?;
    ctx.nodes[fluid].internal.is_some().then_some((i, fluid))
}

/// Fraction λ ∈ (0, 1] of the Newton step `step` at which the first heat
/// pipe reverses (its ΔT passes through 0); 1 when none reverses.  ΔT is
/// linear along the step, so λ = −ΔT₀/δΔT in closed form.
///
/// On the capped branch the heat rate depends on T_v alone, so the Newton
/// step carries no information about ΔT and can carry a pipe through
/// ΔT = 0 onto its reversed capped branch.  There the residual norm falls
/// as every temperature drops toward the 1 K floor, and the line search
/// follows it.  Stopping at ΔT = 0 puts the pipe on its conductance
/// branch, where the next linearization sees G.  The fraction is strictly
/// positive: a pipe with ΔT₀ = 0 takes the full step.
fn heat_pipe_reversal_fraction(ctx: &SolverContext, state: &StepState, step: &[f64]) -> f64 {
    let delta = |r: super::types::TempRef| -> f64 {
        match r {
            super::types::TempRef::Solid(k) => ctx.solid_index[k].map_or(0.0, |i| step[i]),
            _ => 0.0,
        }
    };
    let mut lambda: f64 = 1.0;
    for cond in &ctx.conductors {
        if !matches!(cond.kind, ConductorKind::HeatPipe(_)) {
            continue;
        }
        let dt0 = cond.from_ref.temperature(state) - cond.to_ref.temperature(state);
        let d_dt = delta(cond.from_ref) - delta(cond.to_ref);
        let dt1 = dt0 + d_dt;
        if dt0 * dt1 < 0.0 {
            lambda = js_min(lambda, -dt0 / d_dt);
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
