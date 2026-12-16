//! One complete solve attempt: the outer Picard loop.

use crate::fluids::FluidModelExt;
use std::sync::Arc;

use crate::diagnostics::get_solver_diagnostics;
use crate::fluids::IdealGas;
use crate::js_compat::{js_max, js_min};
use crate::perf::record_outer_cycle_short_circuit;
use crate::schema::{ClosureFluidState, Globalization, JacobianKind, SteadySolverKind};
use indexmap::IndexMap;

use super::legacy_energy::{TPicardDamp, update_legacy_node};
use super::limit_cycle::snapshot_outer_carry;
use super::newton_system::Newton;
use super::node_properties::{
    any_two_phase_node, refresh_node_properties, set_h, sync_extended_node,
};
use super::options::{AttemptOverrides, SolveStepOptions, SolveStepResult};
use super::real_fluid_energy::update_segregated_real_fluid_node;
use super::species::{run_chemistry_sub_step, update_species_transport};
use super::thresholds::{
    CERTIFY_FLOOR_MASS, CERTIFY_FLOOR_POWER, CERTIFY_SCALED_BAR_FACTOR,
    HOPELESS_INNER_IMPROVE_FACTOR, HOPELESS_INNER_MIN_ITER, HOPELESS_INNER_WINDOW,
    INNER_BAIL_BAR_FACTOR, INNER_FLOOR_STALL_ITERS, INNER_NO_PROGRESS_LIMIT, INNER_REL_IMPROVE_BAR,
    JUNCTION_PARAM_SETTLE_REL, MASS_ROW_REF_FLOW, MASS_ROW_REFINE_ITERS, MASS_ROW_WEIGHT_MAX,
    MAX_OUTER_DEFAULT, OUTER_PROGRESS_IMPROVE_FACTOR, OUTER_PROGRESS_PATIENCE,
    SETTLE_FACTOR_ANALYTIC, SETTLE_FACTOR_REAL, SETTLE_FACTOR_TWO_PHASE, T_TO_H_SCALE,
};
use crate::solver::conductor_h::compute_conductor_h_map;
use crate::solver::dof_map::{DofKind, DofMap, EnergyKind};
use crate::solver::energy_closure::{ENERGY_CLOSURE_REL_BOUND, steady_energy_closure};
use crate::solver::kernel::{KernelIo, NewtonKernel, use_coupled_h_mode};
use crate::solver::linalg::norm2;
use crate::solver::outer_cycle::{
    OuterCycleDetector, OuterRecord, outer_cycle_short_circuit_enabled,
};
use crate::solver::props::{clamp_to_valid_ph_for, safe_internal_energy_ph, safe_state_ph};
use crate::solver::thermal::{ThermalOptions, solve_thermal_subsystem};
use crate::solver::types::{MomentumClosure, SolverContext, SolverError, SolverResult, StepState};

#[allow(clippy::too_many_lines)]
pub(super) fn attempt_inner(
    ctx: &mut SolverContext,
    state: &mut StepState,
    options: &mut SolveStepOptions<'_>,
    ov: &AttemptOverrides,
) -> SolverResult<SolveStepResult> {
    let n_int = ctx.n_int;
    let n_branch = ctx.n_branch;
    let max_iterations = ov.max_iterations.unwrap_or(options.max_iterations);
    let dt = options.dt;
    let t = options.t;
    let tol = options.tol;
    let relax = ov.relaxation.unwrap_or(options.relaxation);
    let globalization = match ov.globalization {
        Some(g) => g,
        None => options.globalization,
    };
    let prev_state = options.prev_state;
    let max_outer = ov
        .max_outer
        .or(options.max_outer)
        .unwrap_or(MAX_OUTER_DEFAULT);
    // Lagged closure fluid state (settings.closure_fluid_state = "lagged"):
    // the h correlations read the fluid state of the start of this (sub)step
    // — prev_state, the accepted state the step's storage terms are taken
    // from (the initial state on the first step; the start of the half step
    // under adaptive step-doubling; the same state for every retry tier) —
    // and the CURRENT wall temperature.  Within the step h then depends only
    // on the wall iterate.  h stays frozen inside each inner Newton solve
    // either way (no h derivative enters the Jacobian), so nothing else
    // changes.  Steady solves (no dt / prev_state) are unaffected.
    let lagged = if options.closure_fluid_state == Some(ClosureFluidState::Lagged) && dt.is_some() {
        prev_state
    } else {
        None
    };
    // Extended system: for real-fluid transient single-phase, solve [P, mdot, h]
    // simultaneously.  The 3×3 Jacobian is ill-conditioned in the two-phase dome
    // because density collapses and the FD derivatives become noisy, so we fall
    // back to the segregated (Picard-like) outer loop for dome nodes.
    // Assigned (with h_relax) at the top of every outer iteration for
    // real-fluid transient solves; false otherwise.
    let mut any_node_two_phase = false;
    // The soft convergence below exists for the strong P–T–h coupling of
    // EOS fluids with a dome.  A network whose enthalpy-state fluids are
    // all single-phase fits (`incompCoolant`) settles to the full fluid_tol
    // instead: its Jacobi energy sweep converges geometrically, and the soft
    // bound (10⁴·fluid_tol of h per outer) would otherwise certify a closed
    // loop with a ~1 % energy imbalance.  Networks with a HEOS fluid keep the
    // soft rule, gated in steady solves on the energy closure (below).
    let any_dome_fluid = ctx.node_fluid.iter().any(|f| f.capabilities().two_phase);
    // For steady real-fluid h-updates, full relaxation is stable because the
    // energy balance is linear in h when P/ṁ are frozen.  Under-relaxation was
    // causing 40+ outer iterations to hit the 1e-7 tolerance.  For transient
    // real-fluid solves the value is reassigned at the top of every outer
    // iteration (heavy under-relaxation, 0.1, only while a node is in the
    // two-phase dome) — see the any_two_phase_node refresh in the outer loop
    // below.
    let mut h_relax = 1.0;
    let use_extended_system = ctx.is_real_fluid && dt.is_some();
    let use_coupled_h = use_coupled_h_mode(ctx, dt);
    // Either coupled Newton system running IN TRANSIENT: the real-fluid
    // extended system, or use_coupled_h's now-transient-capable analytic path
    // (a reacting junction's closure row, in particular — see the doc comment
    // at use_coupled_h_mode). Both are large, expensive-per-iteration systems
    // (every node carries an energy column) that a hopeless step can grind on
    // for the full max_iterations/max_outer budget with no other guard: the
    // three grind-detection bails below were written when only the real-fluid
    // extended system could reach this loop with dt defined, so they gated on
    // ctx.isRealFluid/useExtendedSystem specifically. A steady coupled-h solve
    // doesn't need this — a hopeless STEADY solve just returns non-converged
    // once — but a hopeless TRANSIENT step left ungated burns the entire
    // budget every single timestep of a run.
    let transient_coupled_system = use_extended_system || (use_coupled_h && dt.is_some());
    // certify_after_coupling (EXPERIMENTAL, opt-in): when on, the certifying
    // scaled residual is re-measured AFTER the correlation h-map update and
    // wall re-solve of each outer iteration, and the best-outer / hopeless-step
    // bookkeeping tracks that post-coupling value (the pre-coupling inner-Newton
    // residual converges against the PREVIOUS outer's coupling and would
    // falsely certify — the energy-certification finding).  Only meaningful
    // for the extended system (real-fluid transient).
    let check_after_coupling = options.certify_after_coupling && use_extended_system;
    let dof = DofMap::uniform(ctx, use_extended_system, use_coupled_h);
    let n_var = dof.n_var;

    // The coupled h-system reads every node's enthalpy — boundaries included
    // — through state.nodeH; analytic nodes get h = h(P, T) (exact).
    if use_coupled_h {
        if state.node_h.is_none() {
            state.node_h = Some(vec![f64::NAN; ctx.nodes.len()]);
        }
        for i in 0..ctx.nodes.len() {
            let f = &ctx.node_fluid[i];
            if !f.capabilities().enthalpy_state {
                let h = f.enthalpy_pt(state.node_p[i], state.node_t[i])?;
                set_h(state, i, h);
            }
        }
    }

    // ── Warm start: assemble the unknown vector from the current state ─────
    let mut x = vec![0.0; n_var];
    for &node in &ctx.internal_nodes {
        x[dof.pressure_col(node).unwrap()] = state.node_p[node];
    }
    for j in 0..n_branch {
        x[dof.mdot_col(j)] = state.mdots[j];
    }

    // Flow-scaled mass rows (weight fixed for the whole step).
    let mut flow_scale = 0.0;
    for j in 0..n_branch {
        flow_scale = js_max(flow_scale, x[dof.mdot_col(j)].abs());
    }
    let mass_row_weight = if flow_scale >= MASS_ROW_REF_FLOW {
        1.0
    } else {
        js_min(
            MASS_ROW_WEIGHT_MAX,
            MASS_ROW_REF_FLOW / js_max(flow_scale, MASS_ROW_REF_FLOW / MASS_ROW_WEIGHT_MAX),
        )
    };
    // Rows whose residual is a mass flow: every nodal mass balance, plus the
    // branch rows that impose ṁ directly (flow sources, cavitating venturis).
    let row_weight: Option<Vec<f64>> = if mass_row_weight == 1.0 {
        None
    } else {
        let mut w: Vec<f64> = (0..n_var)
            .map(|i| {
                if dof.kind_of(i) == DofKind::P {
                    mass_row_weight
                } else {
                    1.0
                }
            })
            .collect();
        for j in 0..n_branch {
            if matches!(
                ctx.branches[j].closure,
                MomentumClosure::FlowSource | MomentumClosure::CavitatingVenturi
            ) {
                w[dof.mdot_col(j)] = mass_row_weight;
            }
        }
        Some(w)
    };

    if use_coupled_h {
        for &node in &dof.energy_nodes {
            let f = &ctx.node_fluid[node];
            let (_, ch) = clamp_to_valid_ph_for(
                &**f,
                x[dof.pressure_col(node).unwrap()],
                state.h(node).unwrap_or(f64::NAN),
            );
            x[dof.energy_col(node).unwrap()] = ch;
        }
    }
    if use_extended_system {
        // Explicit enthalpy predictor for each internal node: keep the
        // previous enthalpy plus the Pv work term, and let Newton correct it.
        // For high-pressure real fluids h and u differ significantly
        // (h = u + P/ρ), so using RHS/m_prev (= u) as the h guess would place
        // the initial iterate far from the physical solution.
        for &node in &dof.energy_nodes {
            let n = &ctx.nodes[node];
            let fluid = &ctx.node_fluid[node];
            let (h_prev, p_prev) = match prev_state {
                Some(p) => (p.h(node).unwrap_or(f64::NAN), p.node_p[node]),
                None => (state.h(node).unwrap_or(f64::NAN), state.node_p[node]),
            };
            let ph_prev = safe_state_ph(&**fluid, p_prev, h_prev)?;
            let m_prev = ph_prev.rho * n.volume;
            let u_prev = safe_internal_energy_ph(&**fluid, p_prev, h_prev)?;
            let q = ctx.heat_input_of_node(node);
            let dt_local = dt.unwrap_or(0.0);
            let rhs = m_prev * u_prev + dt_local * q;
            let h_guess = rhs / m_prev + p_prev / ph_prev.rho;
            let (_, ch) =
                clamp_to_valid_ph_for(&**fluid, x[dof.pressure_col(node).unwrap()], h_guess);
            x[dof.energy_col(node).unwrap()] = ch;
        }
        // For the extended system we keep the previous mdot as the warm-start
        // rather than overwriting it with the mass-balance predictor.  The
        // mass-balance predictor can set mdot→0 for orifices (where the flow is
        // driven by ΔP, not by density changes), making the 3×3 Jacobian singular
        // at mdot=0 because d(dP)/dmdot=0 for incompressible orifices.  Keeping
        // the previous iterate avoids this singular start and lets the Newton
        // method correct mdot from the momentum balance directly.
        // (The mdot variables were already initialised from state.mdots at the
        // warm-start above, so no further action is needed here.)
        if let Some(ws) = &ov.energy_warm_start {
            for &(node, h) in ws {
                let Some(col) = dof.energy_col(node) else {
                    continue;
                };
                if dof.energy_kind(node) != EnergyKind::H {
                    continue;
                }
                let (_, ch) = clamp_to_valid_ph_for(
                    &*ctx.node_fluid[node],
                    x[dof.pressure_col(node).unwrap()],
                    h,
                );
                x[col] = ch;
            }
        }
    }

    // The residual evaluator and Jacobian builders for this attempt.
    let h_map0 = compute_conductor_h_map(ctx, state, None, t, lagged)?;
    let mut kernel = {
        let io = KernelIo {
            ctx,
            state,
            prev_state,
        };
        NewtonKernel::new(&io, dt, t, use_extended_system, use_coupled_h, dof, h_map0)?
    };

    let mut start_t = vec![0.0; ctx.nodes.len()];
    for &node in &ctx.internal_nodes {
        start_t[node] = prev_state.map_or(state.node_t[node], |p| p.node_t[node]);
    }

    // Row floors for the CERTIFYING scaled residual: mass rows in kg/s, every
    // other row (momentum in Pa, extended-system energy in W) on the coarse
    // floor.  Deliberately separate from the Newton row scaling sr above —
    // that exists to condition the linear solve and leaves the exact step
    // invariant, whereas this judges whether a step may be called converged.
    let certifying_row_floor = |dof: &DofMap, row: usize| -> f64 {
        if dof.kind_of(row) == DofKind::P {
            CERTIFY_FLOOR_MASS
        } else {
            CERTIFY_FLOOR_POWER
        }
    };

    let mut outer_converged = false;
    let mut final_residual = 1e99;
    let mut total_iter = 0usize;
    let mut newton_iters = 0usize;
    let mut roundoff_floor = f64::INFINITY;
    let floor_test_scaled_norm = |dof: &DofMap, rv: &[f64]| -> f64 {
        let mut acc = 0.0;
        for i in 0..dof.n_var {
            let floor = if dof.kind_of(i) == DofKind::P {
                CERTIFY_FLOOR_MASS / mass_row_weight
            } else {
                CERTIFY_FLOOR_POWER
            };
            let v = rv[i] / floor;
            acc += v * v;
        }
        acc.sqrt()
    };
    // Row-floor-scaled residual norm achieved by the MOST RECENT inner loop.
    // Unlike final_residual (which is only updated when the inner loop meets
    // tol and otherwise stays at the 1e99 sentinel), this always reflects the
    // true convergence of the current iterate on a dimensionless, physically
    // meaningful scale, and it gates the transient real-fluid convergence
    // flag below (residual-certification fix for the chilldown parked-state
    // bug, where steps with ~1e4 W energy residuals were certified as
    // converged).
    let mut last_inner_best_res_scaled = 1e99;
    let mut return_residual = 1e99;
    // Consecutive settled outer iterations without inner-Newton convergence
    // (legacy state-motion stall test, NON-extended paths only — the extended
    // system uses the residual-trend detector at the bottom of the outer
    // loop).  Used to break out instead of grinding to max_outer.
    let mut stalled_outers = 0usize;
    // Hopeless-step detection: best scaled residual seen so far and the outer
    // index it was last improved on (by > 2 %).  A step that cannot converge
    // (e.g. the emergent-venturi no-root discretisation) crawls at < 2 % per
    // outer without ever reaching the convergence bar; break out after a few
    // outers of no improvement instead of burning the full max_outer budget.
    let mut scaled_best_ever = 1e99;
    let mut scaled_best_outer = 0usize;
    // Most-converged outer iterate (scaled residual of the inner Newton's
    // best point).  Restored on a non-converged exit so the returned state is
    // the best discrete solution found, and its scaled value gates the
    // converged flag.
    let mut best_outer_scaled = 1e99;
    let mut best_outer_raw = 1e99;
    let mut best_outer_state: Option<StepState> = None;
    let mut best_outer_pending = false;

    // PTC (pseudo-transient continuation) state for steady real-fluid solves.
    // Adds 1/Δτ directly to each scaled diagonal to regularize stiff/choked-
    // flow cases.  Global Δτ ensures pressure variables (structural zero
    // diagonal, zero residual by mass conservation) grow alongside the
    // momentum variables, rather than staying pinned at the initial small
    // value.  Δτ grows via SER as the residual drops, recovering exact Newton
    // at Δτ → ∞.
    let ptc_active = dt.is_none()
        && ctx.is_real_fluid
        && options.steady_solver.unwrap_or(SteadySolverKind::Ptc) != SteadySolverKind::Direct;
    let ptc_delta_tau0 = 0.05; // 1/Δτ = 20, dominant for weak diagonals
    let ptc_min_tau = 0.005; // hard floor to prevent the freezing death spiral
    let ptc_max_tau = 1e12;
    let ptc_growth_cap = 5.0;
    let ptc_shrink_factor = 0.2;
    let mut ptc_shrinks = 0u32;
    let ptc_max_retries = 5;
    let mut delta_tau = if ptc_active { ptc_delta_tau0 } else { 0.0 };

    let use_trust_region = globalization.unwrap_or(Globalization::TrustRegion)
        == Globalization::TrustRegion
        && ctx.is_real_fluid;

    let mut t_picard_damp: Option<TPicardDamp> = if ctx.kinetic_energy {
        Some(IndexMap::new())
    } else {
        None
    };

    // Steady solves: internal nodes on a compressible-orifice branch.
    let mut orifice_nodes = Vec::new();
    if dt.is_none() {
        for b in &ctx.branches {
            if b.closure != MomentumClosure::Orifice {
                continue;
            }
            for id in [b.from_idx, b.to_idx] {
                if !orifice_nodes.contains(&id) && kernel.dof.pressure_col(id).is_some() {
                    orifice_nodes.push(id);
                }
            }
        }
    }

    // Exact limit-cycle detection (outer_cycle).  Restricted to the
    // configurations whose outer-to-outer carried state is fully captured by
    // snapshot_outer_carry below: the transient real-fluid extended system with
    // no species transport, no reacting junctions (their product-gas swap
    // mutates ctx), no per-outer progress callback (it would be called fewer
    // times) and the default pre-coupling certification bookkeeping.
    let mut cycle_detector = if outer_cycle_short_circuit_enabled()
        && use_extended_system
        && dt.is_some()
        && !ctx.has_species
        && ctx.junctions.is_empty()
        && !check_after_coupling
        && options.on_progress.is_none()
    {
        Some(OuterCycleDetector::new())
    } else {
        None
    };
    let mut outer_records: Vec<OuterRecord> = Vec::new();

    let use_hybrid = options.jacobian.unwrap_or(JacobianKind::Hybrid) == JacobianKind::Hybrid;
    let mut jac: Vec<Vec<f64>> = Vec::new();
    let mut trust_region_delta = 1.0;
    let mut outers_run = 0usize;

    for outer in 0..max_outer {
        outers_run = outer + 1;
        let newton_iters_at_outer_start = newton_iters;
        let last_resort_at_outer_start = if cycle_detector.is_some() {
            get_solver_diagnostics().state_ph_fallback_count.last_resort
        } else {
            0
        };
        let mut inner_stop_assigned = false;
        kernel.invalidate_stag_t_cache();
        if ctx.is_real_fluid && dt.is_some() {
            any_node_two_phase = any_two_phase_node(ctx, state)?;
            h_relax = if any_node_two_phase {
                js_min(relax, 0.1)
            } else {
                1.0
            };
        }

        // ── Inner Newton loop over x = [P, ṁ (, h)] ─────────────────────
        // `best_res_norm` is the RAW ‖R‖₂ (mixed units); `< tol` is only a
        // STOPPING rule.  What certifies a step is the row-floor-scaled norm.
        let mut nw = Newton {
            kernel: &mut kernel,
            relax,
            is_real_fluid: ctx.is_real_fluid,
            kinetic_energy: ctx.kinetic_energy,
            use_extended_system,
            row_weight: row_weight.clone(),
            orifice_nodes: orifice_nodes.clone(),
            x: std::mem::take(&mut x),
            sx: Vec::new(),
            sr: Vec::new(),
            r: Vec::new(),
            rscaled: Vec::new(),
            res_norm: 0.0,
            jscaled: Vec::new(),
            trust_region_delta,
        };
        let io = KernelIo {
            ctx,
            state,
            prev_state,
        };
        // ── Inner Newton loop over x = [P, ṁ (, h)] ─────────────────────────
        //
        // `best_res_norm` is the RAW ‖R‖₂, which sums rows in different units
        // (mass kg/s, momentum Pa, energy W).  It is therefore not a physically
        // meaningful measure of convergence — the momentum and energy rows
        // dominate it by their own magnitudes — and `best_res_norm < tol` is used
        // only as an inner-loop STOPPING rule, where a value that small means
        // every row is small in every unit and stopping is certainly safe.  What
        // certifies a step is the row-floor-scaled norm computed below
        // (`last_inner_best_res_scaled`, floors from certifyingRowFloor); the raw tol
        // is unreachable for stiff real-fluid steps, which is exactly why the
        // scaled bar exists.
        let mut best_res_norm = 1e99;
        let mut best_x = nw.x.clone();
        let mut best_raw_norm = 1e99;
        let mut raw_met_iter: Option<usize> = None;
        let mut accepted_on_raw_norm = false;
        let mut consecutive_no_progress = 0usize;
        let mut best_history: Vec<f64> = Vec::new();
        // Residual at the accepted trial point.  The trial evaluation already
        // computed R(xtrial) and X then BECOMES xtrial, so this is the next
        // iteration's base residual; recomputing it would spend a full residual
        // evaluation (and, for a real fluid, a round of property flashes) per
        // inner iteration on a bit-identical result.  Left None whenever X
        // moves by any route that did not evaluate its residual.
        let mut pending_r: Option<Vec<f64>> = None;

        let mut accept_on_raw = |nw: &mut Newton<'_>,
                                 best_x: &[f64],
                                 best_raw_norm: f64,
                                 iter: usize,
                                 final_residual: &mut f64,
                                 total_iter: &mut usize,
                                 inner_stop_assigned: &mut bool| {
            accepted_on_raw_norm = true;
            *final_residual = best_raw_norm;
            *total_iter = iter;
            *inner_stop_assigned = true;
            nw.x.copy_from_slice(best_x);
        };

        for iter in 0..max_iterations {
            if options.cancelled() {
                break;
            }
            if let Some(pr) = pending_r.take() {
                nw.r = pr;
            } else {
                let mut r = std::mem::take(&mut nw.r);
                if nw.kernel.compute_residual(&io, &nw.x, &mut r).is_err() {
                    // Property failure during NR: revert to best known state
                    if best_res_norm < 1e99 {
                        nw.x.copy_from_slice(&best_x);
                    }
                    nw.r = r;
                    break;
                }
                nw.r = r;
            }
            nw.res_norm = nw.merit_norm(&nw.r);
            if nw.res_norm < best_res_norm {
                best_res_norm = nw.res_norm;
                best_x.copy_from_slice(&nw.x);
                best_raw_norm = if mass_row_weight == 1.0 {
                    nw.res_norm
                } else {
                    norm2(&nw.r)
                };
            }
            if best_res_norm < tol {
                // inner loop converged
                final_residual = best_res_norm;
                total_iter = iter;
                inner_stop_assigned = true;
                nw.x.copy_from_slice(&best_x);
                break;
            }
            // An earlier inner loop of this solve exited on its round-off
            // floor and this one starts no higher: accept without iterating.
            if iter == 0
                && dt.is_some()
                && roundoff_floor.is_finite()
                && nw.res_norm <= roundoff_floor * (1.0 + INNER_REL_IMPROVE_BAR)
                && floor_test_scaled_norm(&nw.kernel.dof, &nw.r) < tol
            {
                break;
            }
            if mass_row_weight != 1.0 && best_raw_norm < tol {
                match raw_met_iter {
                    None => raw_met_iter = Some(iter),
                    Some(m) if iter - m >= MASS_ROW_REFINE_ITERS => {
                        accept_on_raw(
                            &mut nw,
                            &best_x,
                            best_raw_norm,
                            iter,
                            &mut final_residual,
                            &mut total_iter,
                            &mut inner_stop_assigned,
                        );
                        break;
                    }
                    _ => {}
                }
            }
            newton_iters += 1;
            {
                let x_cur = nw.x.clone();
                let r_cur = std::mem::take(&mut nw.r);
                let res = if use_hybrid {
                    nw.kernel
                        .hybrid_jacobian(&io, &x_cur, Some(&r_cur), &mut jac)
                } else {
                    nw.kernel
                        .numerical_jacobian(&io, &x_cur, Some(&r_cur), &mut jac)
                };
                nw.r = r_cur;
                res?;
            }

            // Scaling factors depend on X and R, which are fixed during a single
            // inner-loop iteration.  Compute them once so the PTC retry loop can
            // reuse them with different Jacobians.
            // Column scaling by what the column HOLDS, and row scaling by the
            // conservation law the row expresses — rows share the column layout
            // (mass rows sit opposite P columns, momentum rows opposite ṁ, energy
            // rows opposite the energy block), so one kind lookup serves both.
            let dof = &nw.kernel.dof;
            nw.sx = vec![1.0; n_var];
            nw.sr = vec![1.0; n_var];
            for k in 0..n_var {
                nw.sx[k] = match dof.kind_of(k) {
                    DofKind::P => js_max(js_max(1.0, nw.x[k].abs()), 1e5),
                    DofKind::H => js_max(js_max(1e3, nw.x[k].abs()), 1e6),
                    // Absolute temperature is its own characteristic scale.
                    DofKind::T => js_max(1.0, nw.x[k].abs()),
                    DofKind::Mdot => js_max(js_max(1e-6, nw.x[k].abs()), 0.1),
                };
            }
            for i in 0..n_var {
                nw.sr[i] = match dof.kind_of(i) {
                    // Mass rows [kg/s].
                    DofKind::P => js_max(js_max(1e-6, nw.r[i].abs()), CERTIFY_FLOOR_MASS),
                    // Coupled-compressible energy rows are already divided by the
                    // node's stagnation-enthalpy throughput in the kernel, so they
                    // arrive dimensionless and O(1).  The 1e4 floor the momentum
                    // rows need would flatten them against every other row.
                    DofKind::T => js_max(1.0, nw.r[i].abs()),
                    DofKind::H => {
                        if use_coupled_h {
                            js_max(1.0, nw.r[i].abs())
                        } else {
                            js_max(js_max(1.0, nw.r[i].abs()), CERTIFY_FLOOR_POWER)
                        }
                    }
                    // Momentum rows [Pa].
                    DofKind::Mdot => js_max(js_max(1.0, nw.r[i].abs()), CERTIFY_FLOOR_POWER),
                };
            }
            nw.rscaled = nw.r.iter().zip(&nw.sr).map(|(v, s)| v / s).collect();
            nw.jscaled = jac
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let mut out = vec![0.0; n_var];
                    for k in 0..n_var {
                        out[k] = (row[k] * nw.sx[k]) / nw.sr[i];
                    }
                    out
                })
                .collect();

            let mut step_accepted = false;
            let mut trial_norm = 1e99;
            let mut xtrial = nw.x.clone();

            if !ctx.is_real_fluid || !use_trust_region {
                // Legacy line-search / direct-step path.
                if ptc_active {
                    for ptc_retry in 0..=ptc_max_retries {
                        let use_ptc = ptc_retry > 0;
                        let (dx, _, _) =
                            nw.scale_and_solve(if use_ptc { Some(delta_tau) } else { None });
                        let result = nw.try_step(&io, &dx)?;
                        if result.reduced {
                            trial_norm = result.trial_norm;
                            xtrial = result.xtrial;
                            pending_r = result.rtrial;
                            step_accepted = true;
                            // SER growth after an accepted step.
                            let ratio = nw.res_norm / result.trial_norm;
                            delta_tau = js_min(
                                delta_tau * js_min(ptc_growth_cap, js_max(1.0, ratio)),
                                ptc_max_tau,
                            );
                            break;
                        } else if use_ptc {
                            let new_tau = js_max(delta_tau * ptc_shrink_factor, ptc_min_tau);
                            if new_tau < delta_tau {
                                ptc_shrinks += 1;
                            }
                            delta_tau = new_tau;
                        }
                    }
                } else {
                    let (dx, _, _) = nw.scale_and_solve(None);
                    let result = nw.try_step(&io, &dx)?;
                    if result.threw {
                        // The trial's residual could not be evaluated, so its norm is
                        // unknown.  Accepting it would move X to a point nothing has
                        // measured and record the CURRENT norm as that point's — the
                        // iteration then either grinds on a worse iterate or fails at the
                        // top of the next one and reverts to best_x anyway.  Rejecting
                        // lands on that same best_x one iteration earlier.
                        step_accepted = false;
                    } else {
                        trial_norm = result.trial_norm;
                        xtrial = result.xtrial;
                        pending_r = result.rtrial;
                        step_accepted = true;
                    }
                }
            } else if ptc_active {
                // Trust-region dogleg path (scaled space).
                for ptc_retry in 0..=ptc_max_retries {
                    let use_ptc = ptc_retry > 0;
                    let (_, dy, jsc) =
                        nw.scale_and_solve(if use_ptc { Some(delta_tau) } else { None });
                    let jsc = jsc.unwrap_or_else(|| nw.jscaled.clone());
                    if let Some((tn, xt, rt)) = nw.dogleg_trial(&io, &dy, &jsc) {
                        trial_norm = tn;
                        xtrial = xt;
                        pending_r = Some(rt);
                        step_accepted = true;
                        let ratio = nw.res_norm / trial_norm;
                        delta_tau = js_min(
                            delta_tau * js_min(ptc_growth_cap, js_max(1.0, ratio)),
                            ptc_max_tau,
                        );
                        break;
                    } else if use_ptc {
                        let new_tau = js_max(delta_tau * ptc_shrink_factor, ptc_min_tau);
                        if new_tau < delta_tau {
                            ptc_shrinks += 1;
                        }
                        delta_tau = new_tau;
                    }
                }
            } else {
                // Non-PTC real-fluid path with trust region.
                let (dx, dy, jsc) = nw.scale_and_solve(None);
                let jsc = jsc.unwrap_or_else(|| nw.jscaled.clone());
                if let Some((tn, xt, rt)) = nw.dogleg_trial(&io, &dy, &jsc) {
                    trial_norm = tn;
                    xtrial = xt;
                    pending_r = Some(rt);
                    step_accepted = true;
                } else {
                    // Fallback to the legacy line search; preserve legacy
                    // unconditional acceptance for the non-PTC path.
                    let result = nw.try_step(&io, &dx)?;
                    trial_norm = result.trial_norm;
                    xtrial = result.xtrial;
                    pending_r = result.rtrial;
                    step_accepted = true;
                }
            }

            if step_accepted {
                nw.x.copy_from_slice(&xtrial);
                let mut bail = false;
                if trial_norm < best_res_norm {
                    // Count only SIGNIFICANT improvement as progress: a stuck
                    // iteration can otherwise reset the no-progress counter
                    // forever with ~1e-5-relative crawl steps (the
                    // emergent-venturi no-root grind: 100+ iterations of
                    // 7e-5-relative improvements after the descent is done).
                    // The threshold is far below what a converging Newton
                    // iteration produces (orders of magnitude), and the
                    // still-far-from-the-bar gate below protects
                    // near-converged grinds, so convergence paths are
                    // unaffected.
                    let rel_improve = (best_res_norm - trial_norm) / js_max(best_res_norm, 1e-300);
                    best_res_norm = trial_norm;
                    best_x.copy_from_slice(&nw.x);
                    if mass_row_weight != 1.0 {
                        best_raw_norm = pending_r.as_deref().map_or(1e99, norm2);
                    }
                    if rel_improve > INNER_REL_IMPROVE_BAR {
                        consecutive_no_progress = 0;
                    } else {
                        consecutive_no_progress += 1;
                        bail = true;
                    }
                } else {
                    consecutive_no_progress += 1;
                    bail = true;
                }
                if bail {
                    if transient_coupled_system
                        && consecutive_no_progress >= INNER_NO_PROGRESS_LIMIT
                        && best_res_norm > tol * INNER_BAIL_BAR_FACTOR
                    {
                        break;
                    }
                    // Round-off floor test (§3.2): evaluated only every
                    // INNER_FLOOR_STALL_ITERS no-progress iterations inside
                    // the near-converged band.
                    if dt.is_some()
                        && consecutive_no_progress >= INNER_FLOOR_STALL_ITERS
                        && consecutive_no_progress.is_multiple_of(INNER_FLOOR_STALL_ITERS)
                        && best_res_norm < tol * INNER_BAIL_BAR_FACTOR
                    {
                        let mut rb = Vec::new();
                        if nw.kernel.compute_residual(&io, &best_x, &mut rb).is_ok()
                            && floor_test_scaled_norm(&nw.kernel.dof, &rb) < tol
                        {
                            roundoff_floor = js_min(roundoff_floor, best_res_norm);
                            nw.x.copy_from_slice(&best_x);
                            break;
                        }
                    }
                }
            }
            if !step_accepted {
                // No step reduces the weighted merit: with flow-scaled mass
                // rows that is round-off once the raw norm meets tol.
                if mass_row_weight != 1.0 && best_raw_norm < tol {
                    accept_on_raw(
                        &mut nw,
                        &best_x,
                        best_raw_norm,
                        iter,
                        &mut final_residual,
                        &mut total_iter,
                        &mut inner_stop_assigned,
                    );
                }
                break;
            }
            if best_res_norm < tol {
                // inner loop converged
                final_residual = best_res_norm;
                total_iter = iter;
                inner_stop_assigned = true;
                nw.x.copy_from_slice(&best_x);
                break;
            }
            // Hopeless inner grind: far from convergence and not improving
            // (< 10 % over the last HOPELESS_INNER_WINDOW iterations).
            // Converging Newton sequences descend many orders of magnitude
            // faster than this once they engage, so the break can only fire on
            // steps that are not going to converge this outer — stopping the
            // grind just makes the retry cascade cheaper (it bounds the
            // emergent-venturi no-root case, which otherwise burns the full
            // max_iterations budget per outer).
            //
            // The reference is the best norm from HOPELESS_INNER_WINDOW
            // iterations ago, so the window SLIDES (docs/solver-convergence.md
            // §3.1).  A single anchored mark (the earlier form, captured once at
            // iteration 15) is a 20-iteration window only on its first
            // evaluation: by iteration 100 it compares against 85 iterations of
            // history, and any early descent it recorded keeps excusing an
            // arbitrarily long flat grind afterwards.  At the first evaluation
            // the two forms agree exactly.
            if best_history.len() <= iter {
                best_history.resize(iter + 1, f64::NAN);
            }
            best_history[iter] = best_res_norm;
            if transient_coupled_system
                && iter >= HOPELESS_INNER_MIN_ITER
                && best_res_norm > tol * INNER_BAIL_BAR_FACTOR
                && best_res_norm
                    > HOPELESS_INNER_IMPROVE_FACTOR * best_history[iter - HOPELESS_INNER_WINDOW]
            {
                break;
            }
        }

        // Restore the best-known state so the next inner loop starts from the
        // most promising point.
        if best_res_norm < 1e99 {
            nw.x.copy_from_slice(&best_x);
        }
        return_residual = if accepted_on_raw_norm {
            best_raw_norm
        } else {
            best_res_norm
        };
        // Row-floor-scaled residual norm of the inner loop's best point, for the
        // transient convergence flag below.  Computed FRESH at the
        // restored best_x because best_res_norm can also improve via the
        // accepted-step update inside the inner loop (where the trial's
        // residual vector is not retained), so a cached scaled value can go
        // stale.  One extra residual evaluation per outer iteration (the inner
        // loop performs hundreds).  Coupling settling between Picard outer
        // iterations is governed separately by the maxDeltaT < fluid_tol check.
        if dt.is_some() && best_res_norm < 1e99 {
            let mut rb = Vec::new();
            last_inner_best_res_scaled = match nw.kernel.compute_residual(&io, &nw.x, &mut rb) {
                Ok(()) => {
                    let mut acc = 0.0;
                    for i in 0..n_var {
                        let v = rb[i] / certifying_row_floor(&nw.kernel.dof, i);
                        acc += v * v;
                    }
                    acc.sqrt()
                }
                Err(_) => 1e99,
            };
        } else {
            last_inner_best_res_scaled = return_residual;
        }
        trust_region_delta = nw.trust_region_delta;
        x = std::mem::take(&mut nw.x);
        drop(nw);

        if !check_after_coupling {
            if last_inner_best_res_scaled < scaled_best_ever * OUTER_PROGRESS_IMPROVE_FACTOR {
                scaled_best_ever = last_inner_best_res_scaled;
                scaled_best_outer = outer;
            }
            if last_inner_best_res_scaled < best_outer_scaled {
                best_outer_scaled = last_inner_best_res_scaled;
                best_outer_raw = return_residual;
                // Snapshot AFTER the sync + wall solve below.
                best_outer_pending = true;
            }
        }

        // ── Outer state sync: publish the inner Newton's solution and update
        //    everything solved segregatedly ──
        let old_t: Vec<f64> = state.node_t.clone();
        let mut max_delta_fluid_t = 0.0;
        let mut max_delta_fluid_h = 0.0;
        for i in 0..n_int {
            let node = ctx.internal_nodes[i];
            let p_curr = x[kernel.dof.pressure_col(node).unwrap()];
            if use_coupled_h || use_extended_system {
                // h was solved in the inner Newton — publish it directly.
                let h_curr = x[kernel.dof.energy_col(node).unwrap()];
                if ctx.node_fluid[node].capabilities().enthalpy_state {
                    max_delta_fluid_h = js_max(
                        max_delta_fluid_h,
                        sync_extended_node(ctx, state, node, p_curr, h_curr)?,
                    );
                } else {
                    set_h(state, node, h_curr);
                    let ph = ctx.node_fluid[node].state_ph(p_curr, h_curr)?;
                    max_delta_fluid_t = js_max(max_delta_fluid_t, (ph.t - old_t[node]).abs());
                    state.node_t[node] = ph.t;
                    state.node_rho[node] = ph.rho;
                    state.node_mu[node] = ph.mu;
                }
            } else if ctx.node_fluid[node].capabilities().enthalpy_state {
                max_delta_fluid_h = js_max(
                    max_delta_fluid_h,
                    update_segregated_real_fluid_node(
                        ctx,
                        state,
                        &x,
                        &kernel.conductor_h_map,
                        node,
                        p_curr,
                        h_relax,
                        dt,
                        prev_state,
                    )?,
                );
            } else {
                max_delta_fluid_t = js_max(
                    max_delta_fluid_t,
                    update_legacy_node(
                        ctx,
                        state,
                        &x,
                        &kernel.conductor_h_map,
                        node,
                        p_curr,
                        start_t[node],
                        old_t[node],
                        dt,
                        prev_state,
                        t_picard_damp.as_mut(),
                    )?,
                );
            }
        }

        update_species_transport(ctx, state, &x, dt, prev_state);

        for i in 0..n_int {
            state.node_p[ctx.internal_nodes[i]] = x[i];
        }

        // ── Reacting-junction product-gas property lag (Picard) ─────────────
        // T0 itself is coupled inside the Newton residual (kernel.ts); only the
        // weakly-sensitive property closure (R, γ, μ, cp) of each junction's
        // product continuum is refreshed here, from the model at the
        // just-published (Pc, per-role ṁ).  The swap goes through the LIVE
        // named-fluid map backing fluidAssignment, so the property refresh
        // below and the next inner Newton read the updated gas.  The largest
        // relative parameter change gates certification (settle criterion).
        let mut max_junction_param_delta = 0.0;
        let mut swapped: Vec<String> = Vec::new();
        if !ctx.junctions.is_empty() && ctx.has_named_fluids {
            let mut swaps: Vec<(String, IdealGas)> = Vec::new();
            for jn in &ctx.junctions {
                let mut by_role = IndexMap::new();
                for (role, idxs) in &jn.role_branches {
                    let mut sum = 0.0;
                    for &jb in idxs {
                        sum += x[n_int + jb].abs();
                    }
                    by_role.insert(role.clone(), sum);
                }
                let pc = state.node_p[jn.node_idx];
                let gas = jn
                    .model
                    .evaluate(pc, &by_role)
                    .map_err(|e| SolverError::msg(e.to_string()))?
                    .gas;
                let Some(current) = named_model(ctx, &jn.product_fluid_name) else {
                    continue;
                };
                let Some(ig) = current.as_any().downcast_ref::<IdealGas>() else {
                    continue; // validated upstream
                };
                let rel = |next: f64, prev: f64| (next - prev).abs() / js_max(prev.abs(), 1e-12);
                let delta = js_max(
                    js_max(rel(gas.r, ig.r), rel(gas.gamma, ig.gamma)),
                    js_max(rel(gas.mu, ig.mu), rel(gas.cp, ig.cp(pc, gas.t0)?)),
                );
                max_junction_param_delta = js_max(max_junction_param_delta, delta);
                if delta > 0.0 {
                    swaps.push((
                        jn.product_fluid_name.clone(),
                        IdealGas::new(gas.r, gas.gamma, gas.mu, gas.cp),
                    ));
                }
            }
            for (name, next) in swaps {
                ctx.fluid_assignment.set_named(&name, Arc::new(next));
                swapped.push(name);
            }
            if !swapped.is_empty() {
                ctx.refresh_fluid_tables();
            }
        }

        refresh_node_properties(ctx, state)?;
        // A product-fluid swap re-interprets h = cp·T.  refresh_node_properties
        // above re-derived state.node_h from the (continuous) temperature under
        // the NEW cp; the inner Newton's persistent unknown vector must follow,
        // or the next outer warm-starts from enthalpies that decode to
        // (cp_old/cp_new)-scaled temperatures and can strand the Newton.
        if !swapped.is_empty() && use_coupled_h {
            for &node in &kernel.dof.energy_nodes {
                let named = ctx.nodes[node].config.fluid.as_deref();
                if named.is_some_and(|n| swapped.iter().any(|s| s == n)) {
                    x[kernel.dof.energy_col(node).unwrap()] = state.h(node).unwrap_or(f64::NAN);
                }
            }
        }
        state.mdots[..n_branch].copy_from_slice(&x[n_int..n_int + n_branch]);
        kernel.invalidate_stag_t_cache();

        // Recompute correlation-based h after the state update, then solve the
        // thermal subsystem.
        kernel.conductor_h_map =
            compute_conductor_h_map(ctx, state, Some(&kernel.conductor_h_map), t, lagged)?;
        let mut max_delta_solid_t = 0.0;
        if ctx.n_solid > 0 {
            let res = solve_thermal_subsystem(
                ctx,
                state,
                ThermalOptions { dt, prev_state, t },
                tol,
                Some(&kernel.conductor_h_map),
            )?;
            max_delta_solid_t = res.max_delta_t;
        }

        // certify_after_coupling (opt-in): re-measure the scaled residual at the
        // POST-wall-solve / POST-h-map state.  X still holds the inner Newton's
        // best point; state.solid_t and kernel.conductor_h_map now reflect this
        // outer's coupling, so compute_residual(X) measures the residual at the
        // actual candidate-certified state.  This replaces the pre-coupling
        // metric for certification, best-outer tracking, and hopeless-step
        // detection (the pre-coupling value converges against the previous
        // outer's coupling and would falsely certify — the certification-lag
        // finding).
        if check_after_coupling {
            let io = KernelIo {
                ctx,
                state,
                prev_state,
            };
            let mut rc = Vec::new();
            match kernel.compute_residual(&io, &x, &mut rc) {
                Ok(()) => {
                    let mut raw = 0.0;
                    let mut acc = 0.0;
                    for i in 0..n_var {
                        raw += rc[i] * rc[i];
                        let v = rc[i] / certifying_row_floor(&kernel.dof, i);
                        acc += v * v;
                    }
                    return_residual = raw.sqrt();
                    last_inner_best_res_scaled = acc.sqrt();
                }
                Err(_) => {
                    last_inner_best_res_scaled = 1e99;
                    return_residual = 1e99;
                }
            }
            if last_inner_best_res_scaled < scaled_best_ever * OUTER_PROGRESS_IMPROVE_FACTOR {
                scaled_best_ever = last_inner_best_res_scaled;
                scaled_best_outer = outer;
            }
            if last_inner_best_res_scaled < best_outer_scaled {
                best_outer_scaled = last_inner_best_res_scaled;
                best_outer_raw = return_residual;
                best_outer_pending = true;
            }
        }

        if best_outer_pending {
            best_outer_pending = false;
            best_outer_state = Some(state.clone());
        }

        // ── Convergence certification and stall detection ────────────────────
        // The two per-node energy deltas live in different units (Δh in J/kg,
        // ΔT in K) and are judged against ONE fluid_tol below.  In a real-fluid
        // network fluid_tol is tol·1e7 (h-scale) and in an analytic network
        // tol·1e3 (T-scale) — a 1e4 J·kg⁻¹·K⁻¹ factor, cp-magnitude, so mapping
        // ΔT through it preserves BOTH historical bars exactly: pure networks
        // see one term and the identical test, mixed networks require each
        // class to meet its own bar.
        let max_delta_fluid = if ctx.is_real_fluid {
            js_max(max_delta_fluid_h, max_delta_fluid_t * T_TO_H_SCALE)
        } else {
            max_delta_fluid_t
        };
        let max_delta_t = js_max(max_delta_fluid, max_delta_solid_t);

        if std::env::var_os("FN_DEBUG_OUTER").is_some() {
            eprintln!(
                "[outer {outer}] res={return_residual:e} maxDeltaT={max_delta_t:e} jnParamDelta={max_junction_param_delta:e} newton={newton_iters}"
            );
        }
        if let Some(cb) = options.on_progress.as_mut() {
            cb(ctx, state, outer, return_residual);
        }
        if options.should_abort() {
            return Ok(SolveStepResult {
                converged: outer_converged,
                iterations: total_iter,
                newton_iterations: newton_iters,
                outer_iterations: outers_run,
                residual: return_residual,
                residual_scaled: Some(last_inner_best_res_scaled),
                aborted: true,
                ..Default::default()
            });
        }

        let fluid_tol = if any_node_two_phase {
            tol * SETTLE_FACTOR_TWO_PHASE
        } else if ctx.is_real_fluid {
            tol * SETTLE_FACTOR_REAL
        } else {
            tol * SETTLE_FACTOR_ANALYTIC
        };
        // Every TRANSIENT step, whatever the EOS, certifies on the row-floor
        // scaled residual of its best inner iterate: scaled norm < tol*1e3,
        // the scaled-norm analogue of the state-settling fluid_tol used
        // below.  The raw-norm tol is unreachable for stiff steps (it would
        // require sub-µW energy residuals), which is why the legacy code
        // bypassed the residual check for transient entirely — and thereby
        // hid the subcooled-chilldown parked-state bug, where a stalled inner
        // Newton with ~2.5e4 W of energy imbalance (scaled norm ~1.3) was
        // certified as converged.  Genuinely converged steps sit at the
        // FD-Newton noise floor (scaled ~1e-5…1e-4, i.e. ~1 W energy
        // imbalance); stalled steps sit at scaled ~0.1…10 — a ~1000×
        // separation, so the bar is robust to its exact placement.
        // Non-real-fluid transients kept the bypass for a while longer on the
        // argument that a small dt keeps the state near the previous
        // solution; that argument bounds the ERROR of an unconverged step,
        // not the claim that it converged, so it too now certifies on the
        // scaled residual.  Steady solves (dt = None) insist on the raw tol,
        // to avoid garbage temperature updates from unconverged
        // mass/momentum residuals.
        let inner_converged = if dt.is_some() {
            last_inner_best_res_scaled < tol * CERTIFY_SCALED_BAR_FACTOR
        } else if ctx.is_real_fluid {
            final_residual < tol
        } else {
            // Legacy steady: judge by the CURRENT outer's inner residual, not
            // the sticky final_residual — an inner loop that converged at an
            // early outer iteration must not certify a later outer whose
            // Newton drifted (observed as a certified supersonic "shock
            // train" in the compressible duct validation).
            return_residual < tol
        };
        // Reacting junctions: the product-gas property lag must have settled
        // — a residual measured against properties that materially moved
        // this outer iteration must not certify (see
        // JUNCTION_PARAM_SETTLE_REL).
        let junctions_settled = max_junction_param_delta < JUNCTION_PARAM_SETTLE_REL;
        if max_delta_t < fluid_tol && inner_converged && junctions_settled {
            outer_converged = true;
            break;
        }
        // ── Outer-loop non-convergence detection ────────────────────────
        // Extended system (transient real-fluid): judge by the RESIDUAL TREND
        // of the certifying scaled residual, never by state motion.
        // Rationale (measured, docs/solver-convergence.md): near the
        // saturated-liquid dome edge a converging coupled Picard iteration
        // legitimately moves the state by less than fluid_tol per outer while
        // the residual descends geometrically (~0.83/outer, no floor,
        // certifying around outer ~19–25 on the subcooled-chilldown trailing
        // steps); the legacy state-motion stall test killed those at outer
        // ~9–25, ~0.5 kW short of the bar, and the 5-outer hopeless rule
        // killed the converging t = 90 s step mid-bump.
        //
        // The detector has ONE trigger, above-bar only: the best certifying
        // scaled residual has not improved by > 2 % for
        // OUTER_PROGRESS_PATIENCE outer iterations (scaled_best_outer records
        // the last material improvement).  Any descent faster than ~2 % per
        // 14 outers resets the clock every window and is never cut off — the
        // iteration grinds as long as it is converging.  A flat no-root grind
        // trips it; a limit cycle trips it ~14 outers after its envelope
        // minimum is first visited (a cycle's minimum never improves
        // afterwards — envelope stagnation IS the cycle signature).
        // Iteration caps are unchanged.  Non-extended paths keep the legacy
        // state-motion stall test.
        if use_extended_system {
            if last_inner_best_res_scaled > tol * CERTIFY_SCALED_BAR_FACTOR
                && outer - scaled_best_outer >= OUTER_PROGRESS_PATIENCE
            {
                outer_converged = false;
                break;
            }
        } else if max_delta_t < fluid_tol && junctions_settled {
            // Legacy stalled-step test (non-extended paths): the state
            // stopped moving but the inner Newton did not meet tolerance.  A
            // still-moving junction property lag is NOT a stall — the
            // properties keep the residual moving, so let the iteration
            // continue.
            stalled_outers += 1;
            if stalled_outers >= 3 {
                outer_converged = false;
                break;
            }
        } else {
            stalled_outers = 0;
        }
        // Soft convergence for real-fluid single-phase: if the inner loop is
        // well-converged and the outer loop change is within a reasonable
        // bound, accept it to avoid limit cycles caused by strong P-T-h
        // coupling.  Skip for two-phase where h_relax is already very tight
        // and accuracy matters more.  Uses the CURRENT outer's residual
        // (return_residual), not the sticky final_residual — a residual met
        // at an early outer iteration must not certify a later outer whose
        // inner loop drifted far from convergence.
        //
        // Steady solves additionally require the candidate to CLOSE ITS
        // ENERGY BALANCE (global and every node within
        // ENERGY_CLOSURE_REL_BOUND of the throughput scale; see
        // energy_closure.rs).  The per-outer Δh bar alone does not bound the
        // remaining error of the segregated energy sweep: it converges
        // geometrically (ratio ρ per outer), so its remaining error is
        // ≈ Δh/(1 − ρ), and in a closed real-fluid loop (ρ → 1) the TS rule
        // certified states far from closure (a pumped water loop: 2.2e-3 of
        // its throughput, 0.9 % of its duty, at outer 13; closes to 8.8e-5 at
        // outer 33 under the gate — docs/solver-convergence.md §3.4).  A refused candidate
        // keeps iterating to the strict settle bar or the outer cap, with
        // the usual non-convergence reporting.  Transient steps keep the TS
        // rule (their extended system solves h inside the Newton).
        if ctx.is_real_fluid
            && any_dome_fluid
            && !any_node_two_phase
            && outer >= 5
            && return_residual < tol * 10.0
            && max_delta_t < 10000.0 * fluid_tol
        {
            let closes = match dt {
                Some(_) => true,
                None => steady_energy_closure(ctx, state, &kernel.conductor_h_map, use_coupled_h)
                    .is_ok_and(|c| c.within(ENERGY_CLOSURE_REL_BOUND)),
            };
            if std::env::var_os("FN_DEBUG_OUTER").is_some() {
                eprintln!("[outer {outer}] soft-exit candidate: closes={closes}");
            }
            if closes {
                outer_converged = true;
                break;
            }
        }

        // ── Exact limit-cycle short-circuit (outer_cycle) ────────────────
        if let Some(det) = cycle_detector.as_mut() {
            let rec = OuterRecord {
                newton_iters: (newton_iters - newton_iters_at_outer_start) as u64,
                inner_stop_assigned,
                final_residual,
                total_iter: total_iter as u64,
                return_residual,
                last_inner_best_res_scaled,
                above_bar: !(last_inner_best_res_scaled <= tol * CERTIFY_SCALED_BAR_FACTOR),
                last_resort_delta: get_solver_diagnostics().state_ph_fallback_count.last_resort
                    - last_resort_at_outer_start,
            };
            if outer_records.len() <= outer {
                outer_records.resize(outer + 1, OuterRecord::default());
            }
            outer_records[outer] = rec;
            let snap = snapshot_outer_carry(
                ctx,
                state,
                &x,
                trust_region_delta,
                delta_tau,
                roundoff_floor,
                stalled_outers,
                &kernel.conductor_h_map,
                t_picard_damp.as_ref(),
            );
            if let Some(j) = det.record(outer, snap) {
                // The end-state of `outer` equals that of outer j: outers
                // outer+1, outer+2, … would replay j+1 … outer verbatim until
                // max_outer.  Short-circuit only when that replay provably cannot
                // change the outcome, i.e. when the orbit
                //   • starts at j+1 ≥ 5, so the outer ≥ 5 soft-convergence test has
                //     already been evaluated (and failed) on every orbit member;
                //   • stays at or below the certifying bar throughout, so the
                //     above-bar residual-trend detector (the only outer-index-
                //     dependent exit) can never fire;
                //   • recorded no last-resort property fallback (that global count
                //     is reported per attempt as propertyFallbacks).
                // The convergence test failed on every member, and no member can
                // improve the best-outer bookkeeping again (strict <), so running on
                // would end at max_outer with the state restored from bestOuterState
                // — exactly what the post-loop code below does after this break.
                // Only the per-outer counters of the skipped replay remain; they are
                // accumulated here so the reported values are identical too.
                let period = outer - j;
                let mut replayable = j + 1 >= 5 && best_outer_state.is_some();
                let mut m = j + 1;
                while replayable && m <= outer {
                    let r = &outer_records[m];
                    if r.above_bar || r.last_resort_delta != 0 {
                        replayable = false;
                    }
                    m += 1;
                }
                if replayable {
                    for m in outer + 1..max_outer {
                        let r = outer_records[j + 1 + ((m - j - 1) % period)];
                        newton_iters += r.newton_iters as usize;
                        if r.inner_stop_assigned {
                            final_residual = r.final_residual;
                            total_iter = r.total_iter as usize;
                        }
                        return_residual = r.return_residual;
                        last_inner_best_res_scaled = r.last_inner_best_res_scaled;
                    }
                    record_outer_cycle_short_circuit((max_outer - 1 - outer) as u64);
                    outers_run = max_outer;
                    outer_converged = false;
                    break;
                }
            }
        }
    }

    let hit_outer_cap = !outer_converged && outers_run >= max_outer;

    // Non-converged exit (stalled / hopeless / max_outer): restore the
    // most-converged outer iterate found (its residual is measured against
    // its own final coupling), and judge the converged flag by the same bar.
    // For the limit-cycling dome-edge steps this rescues a fully-converged
    // Picard iterate that the oscillating later outers would have buried;
    // for unsolvable steps (no root within reach) the best iterate
    // is still far above the bar and the flag stays false.
    if !outer_converged && let Some(best) = &best_outer_state {
        state.copy_from(best);
        return_residual = best_outer_raw;
        last_inner_best_res_scaled = best_outer_scaled;
        if dt.is_some() {
            outer_converged = best_outer_scaled < tol * CERTIFY_SCALED_BAR_FACTOR;
        }
    }

    // Operator split: the reaction sub-step runs after the transport solve;
    // its own failure withdraws the certification.
    let chemistry_failed = run_chemistry_sub_step(ctx, state, dt);

    // Reported on every steady result, at the returned state with the
    // solver's last h map (the one its next energy update would use; on a
    // non-converged exit restored from best_outer_state, the map of the last
    // outer).  A property failure leaves it absent rather than failing an
    // otherwise packaged solve.
    let energy_closure = match dt {
        Some(_) => None,
        None => steady_energy_closure(ctx, state, &kernel.conductor_h_map, use_coupled_h).ok(),
    };

    Ok(SolveStepResult {
        converged: outer_converged && chemistry_failed.is_empty(),
        iterations: total_iter,
        newton_iterations: newton_iters,
        outer_iterations: outers_run,
        hit_outer_cap,
        residual: if return_residual < 1e99 {
            return_residual
        } else {
            final_residual
        },
        residual_scaled: Some(last_inner_best_res_scaled),
        aborted: false,
        ptc_delta_tau: ptc_active.then_some(delta_tau),
        ptc_shrinks: ptc_active.then_some(ptc_shrinks),
        chemistry_failed,
        property_fallbacks: 0,
        energy_closure,
    })
}

pub(super) fn named_model(
    ctx: &SolverContext,
    name: &str,
) -> Option<crate::components::SharedFluid> {
    ctx.fluid_assignment.named(name).cloned()
}
