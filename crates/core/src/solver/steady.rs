//! Steady-state driver: resolve the config, build the context and initial
//! state, run ONE `solve_state_step` to convergence (no dt ⇒ steady residuals),
//! and package the converged state into the public [`SteadyResult`].

use std::cell::RefCell;

use indexmap::IndexMap;

use super::admissibility::{
    AdmissibilityViolation, ViolationKind, audit_second_law, reseed_inadmissible, violation_score,
};
use super::conductor_h::{compute_conductor_h_map, effective_h};
use super::context::{
    build_logic_scope, build_solver_context_resolved, create_initial_state, resolve_valid_config,
};
use super::derived_properties::{branch_derived_properties, conductor_heat_flux, node_derived_map};
use super::energy_closure::ENERGY_CLOSURE_REL_BOUND;
use super::heat_exchanger::heat_exchanger_results;
use super::junction_summary::compute_junction_summaries;
use super::mixture::{check_mixture_outflows, composition_report};
use super::step::{CancelToken, SolveStepResult, solve_state_step};
use super::step_controls::{StepControls, steady_step_controls};
use super::thermal::{
    compute_conductor_heat_rate, heat_pipe_report, melt_fraction, thermoelectric_report,
};
use super::turbomachinery::{balance_shafts, shaft_result, turbomachine_warnings};
use super::types::{MomentumClosure, SolverContext, SolverError, SolverResult, StepState};
use crate::fluids::FluidModelExt;
use crate::isolation::{Link, cut_off_by_shut_links};
use crate::js_compat::js_number_to_string;
use crate::logic_runtime::{
    LogicEventInfo, LogicRuntime, create_logic_runtime, logic_result_fields,
};
use crate::schema::{
    ConductorSteadyResult, EnergyClosureResult, HookEvent, MomentumFluxScheme, NetworkConfig,
    NozzleRegime, PtcDeltaTau, SolidSteadyResult, SteadyBranchResult, SteadyNodeResult,
    SteadyResult,
};
use crate::validate::valves::isolated_nodes_issue;

/// Cap on re-seeded re-solves after an inadmissible root.  Each retry must
/// shrink the total defect by 10 %; a 40-segment Fanno duct needed six retries
/// from a cold start.
const MAX_ADMISSIBILITY_RETRIES: usize = 12;

/// Progress of a steady solve: once per outer iteration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SteadyProgress {
    pub iteration: usize,
    pub residual: f64,
}

/// Options of [`solve_steady`].
#[derive(Default)]
pub struct SteadyOptions<'a> {
    pub on_progress: Option<Box<dyn FnMut(SteadyProgress) + 'a>>,
    pub should_abort: Option<Box<dyn Fn() -> bool + 'a>>,
    /// Cooperative cancellation, checked once per Newton iteration and once
    /// per outer iteration; a cancelled solve returns `aborted: true`.
    pub cancel: Option<CancelToken>,
}

/// Solve a steady-state thermal-fluid network to convergence (`solveSteady`).
///
/// Picard iteration with an inner Newton–Raphson solver: hybrid
/// analytic/finite-difference Jacobians, pseudo-transient continuation for
/// real fluids, trust-region or line-search globalization.
///
/// A model that [`validate_network`](crate::validate::validate_network)
/// rejects is refused with [`SolverError::InvalidModel`].
pub fn solve_steady(
    input: &NetworkConfig,
    options: SteadyOptions<'_>,
) -> SolverResult<SteadyResult> {
    // Replace any formula-bound fields with their static numbers, refuse an
    // invalid model, and solve the resolved clone.
    let resolved = resolve_valid_config(input, "solveSteady")?;
    let config: &NetworkConfig = &resolved;
    // Validation follows `settings.mode`, so a transient model solved steady
    // passes it; a tank has no steady form (its zones balance storage).
    let tanks = config.tanks.as_deref().unwrap_or(&[]);
    if !tanks.is_empty() {
        return Err(SolverError::InvalidModel {
            issues: tanks
                .iter()
                .map(|t| crate::validate::ValidationIssue::TankNeedsTransient { id: t.id.clone() })
                .collect(),
        });
    }
    let mut ctx = build_solver_context_resolved(&resolved)?;
    refuse_isolated_nodes(&ctx)?;
    let mut state = create_initial_state(&ctx, config)?;

    // User-logic runtime.  Steady lifecycle: init once at the initial state;
    // stepAccepted once per OUTER iteration; converged once after the loop
    // when converged; solveEnd once at the end.  A stop rule turns into an
    // early (aborted) exit.
    let logic: RefCell<Option<LogicRuntime>> = RefCell::new(create_logic_runtime(config)?);
    let logic_error: RefCell<Option<SolverError>> = RefCell::new(None);
    if let Some(l) = logic.borrow_mut().as_mut() {
        l.fire(
            HookEvent::Init,
            &build_logic_scope(&ctx, &state),
            LogicEventInfo::default(),
        )?;
    }
    let has_logic = logic.borrow().is_some();

    let SteadyOptions {
        mut on_progress,
        should_abort,
        cancel,
    } = options;
    let mut progress = |c: &SolverContext, s: &StepState, outer: usize, residual: f64| {
        if has_logic
            && let Some(l) = logic.borrow_mut().as_mut()
            && let Err(e) = l.fire(
                HookEvent::StepAccepted,
                &build_logic_scope(c, s),
                LogicEventInfo {
                    t: 0.0,
                    dt: None,
                    iter: Some(outer as f64),
                    residual: Some(residual),
                },
            )
            && logic_error.borrow().is_none()
        {
            *logic_error.borrow_mut() = Some(SolverError::from(e));
        }
        if let Some(cb) = on_progress.as_mut() {
            cb(SteadyProgress {
                iteration: outer,
                residual,
            });
        }
    };
    let abort = || -> bool {
        should_abort.as_ref().is_some_and(|f| f())
            || logic_error.borrow().is_some()
            || logic.borrow().as_ref().is_some_and(|l| l.user_terminated)
    };

    let controls = steady_step_controls(&config.settings);
    let mut res: SolveStepResult;
    {
        let mut opts = controls.options();
        opts.on_progress = Some(&mut progress);
        opts.should_abort = Some(&abort);
        opts.cancel = cancel.as_ref();
        res = solve_state_step(&mut ctx, &mut state, &mut opts)?;
    }
    if let Some(e) = logic_error.borrow_mut().take() {
        return Err(e);
    }
    let mut shaft_balance = None;
    if !ctx.shafts.is_empty() && res.converged() {
        let mut last = None;
        // The work of every network solve of the speed search counts; the
        // last one starts from a balanced state and may need almost none.
        let mut newton_iterations = res.newton_iterations;
        let balance = balance_shafts(&mut ctx, &mut state, &mut |c, s| {
            let mut opts = controls.options();
            opts.should_abort = Some(&abort);
            opts.cancel = cancel.as_ref();
            let r = solve_state_step(c, s, &mut opts)?;
            let ok = r.converged();
            newton_iterations += r.newton_iterations;
            last = Some(r);
            Ok(ok)
        })?;
        if let Some(r) = last {
            res = r;
        }
        res.newton_iterations = newton_iterations;
        shaft_balance = Some(balance);
    }

    let warnings = transonic_admissibility_retry(
        &mut ctx,
        &mut state,
        &mut res,
        config,
        &controls,
        &abort,
        cancel.as_ref(),
    )?;

    if let Some(l) = logic.borrow_mut().as_mut() {
        let info = LogicEventInfo {
            t: 0.0,
            dt: None,
            iter: Some(res.iterations as f64),
            residual: Some(res.residual),
        };
        if res.converged() {
            l.fire(HookEvent::Converged, &build_logic_scope(&ctx, &state), info)?;
        }
        l.fire(HookEvent::SolveEnd, &build_logic_scope(&ctx, &state), info)?;
    }

    if res.converged() {
        check_mixture_outflows(&ctx, &state)?;
    }
    let mut result = pack_steady_result(
        &ctx,
        config,
        &state,
        &res,
        warnings,
        logic.borrow().as_ref(),
    )?;
    if !ctx.shafts.is_empty() {
        let iterations = shaft_balance.as_ref().map(|b| b.iterations);
        let mut shafts = IndexMap::new();
        for k in 0..ctx.shafts.len() {
            shafts.insert(
                ctx.shafts[k].id.clone(),
                shaft_result(&ctx, &state, k, None, iterations)?,
            );
        }
        if let Some(b) = &shaft_balance
            && !b.converged
        {
            result.converged = false;
            result.warnings.get_or_insert_with(Vec::new).push(format!(
                "shaft speed balance did not converge in {} network solves; the reported speeds leave a net torque",
                b.iterations
            ));
        }
        result.shafts = Some(shafts);
    }
    Ok(result)
}

/// Refuse a steady solve in which shut valves cut internal nodes off from
/// every boundary: their mass rows are sums of zero flows and fix no
/// pressure.  The rule of [`crate::validate::valves`], applied to the built
/// components; it also covers a transient model solved in steady mode, which
/// validation checks in its own mode.
fn refuse_isolated_nodes(ctx: &SolverContext) -> SolverResult<()> {
    let links: Vec<(usize, usize, Link)> = ctx
        .branches
        .iter()
        .map(|b| {
            let link = if b.closure == MomentumClosure::FlowSource {
                Link::Imposed
            } else if b.component.closed(None) {
                Link::Shut
            } else {
                Link::Open
            };
            (b.from_idx, b.to_idx, link)
        })
        .collect();
    let cut = cut_off_by_shut_links(ctx.nodes.len(), &ctx.boundary_nodes, &links);
    let valves = ctx
        .branches
        .iter()
        .zip(&links)
        .filter(|(_, (a, b, l))| *l == Link::Shut && (cut.contains(a) || cut.contains(b)))
        .map(|(b, _)| b.id.clone())
        .collect();
    let nodes = cut.iter().map(|&i| ctx.nodes[i].id.clone()).collect();
    match isolated_nodes_issue(nodes, valves) {
        Some(issue) => Err(SolverError::InvalidModel {
            issues: vec![issue],
        }),
        None => Ok(()),
    }
}

/// Transonic second-law audit (settings.transonicAdmissibility, default
/// on): only where the inadmissible roots live — steady momentum-flux
/// solves with a γ-carrying branch under the CENTRAL scheme.  Root
/// selection, never residual modification: a converged root with violations
/// is re-seeded and re-solved up to `MAX_ADMISSIBILITY_RETRIES` times, each
/// retry kept only if its violation score improves meaningfully; the
/// violations that remain become warnings.
fn transonic_admissibility_retry(
    ctx: &mut SolverContext,
    state: &mut StepState,
    res: &mut SolveStepResult,
    config: &NetworkConfig,
    controls: &StepControls,
    abort: &dyn Fn() -> bool,
    cancel: Option<&CancelToken>,
) -> SolverResult<Option<Vec<String>>> {
    let mut warnings: Option<Vec<String>> = None;
    let audit_on = config.settings.transonic_admissibility != Some(false)
        && ctx.momentum_flux
        && ctx.momentum_flux_scheme == MomentumFluxScheme::Central
        && ctx.branch_fluid.iter().any(|f| f.gamma().is_some());
    if audit_on && res.converged() {
        let mut violations = audit_second_law(ctx, state)?;
        let mut attempt = 0;
        while !violations.is_empty() && attempt < MAX_ADMISSIBILITY_RETRIES {
            let mut seeded = reseed_inadmissible(ctx, state, &violations);
            let mut opts = controls.options();
            opts.should_abort = Some(abort);
            opts.cancel = cancel;
            let retry = solve_state_step(ctx, &mut seeded, &mut opts)?;
            if !retry.converged() {
                break;
            }
            let retry_violations = audit_second_law(ctx, &seeded)?;
            if !retry_violations.is_empty()
                && violation_score(&retry_violations) >= 0.9 * violation_score(&violations)
            {
                break; // no meaningful progress — keep the current root
            }
            *res = retry;
            *state = seeded;
            violations = retry_violations;
            attempt += 1;
        }
        if !violations.is_empty() {
            warnings = Some(violations.iter().map(violation_warning).collect());
        }
    }
    Ok(warnings)
}

/// The user-facing warning for one remaining second-law violation.
fn violation_warning(v: &AdmissibilityViolation) -> String {
    let head = match v.kind {
        ViolationKind::Entropy => format!(
            "second-law violation on branch {} ({} \u{2192} {}): \u{0394}s = {} J/(kg\u{00b7}K) vs allowance {} \u{2212} tolerance {}",
            v.branch_id,
            v.donor,
            v.downwind,
            to_fixed(v.delta_s, 1),
            to_fixed(v.allowance, 1),
            to_fixed(v.tolerance, 1)
        ),
        ViolationKind::SonicCrossing => format!(
            "subsonic-to-supersonic jump on branch {} ({} \u{2192} {}): M {} \u{2192} {} away from an area minimum",
            v.branch_id,
            v.donor,
            v.downwind,
            to_fixed(v.mach_donor, 3),
            to_fixed(v.mach_downwind, 3)
        ),
    };
    format!(
        "{head} \u{2014} the converged root is likely a nonphysical transonic branch jump near these nodes (re-seeded re-solves did not find an admissible root; try a warm start on the subsonic branch)"
    )
}

/// Three-significant-digit exponent form for the closure warning.
fn to_exp(x: f64) -> String {
    if !x.is_finite() {
        return js_number_to_string(x);
    }
    format!("{x:.2e}")
}

/// JS `Number.prototype.toFixed` for the warning text (|x| < 1e21).
fn to_fixed(x: f64, digits: usize) -> String {
    if !x.is_finite() {
        return js_number_to_string(x);
    }
    format!("{x:.digits$}")
}

/// Package the solved state into the public [`SteadyResult`]: node, branch,
/// solid, conductor and junction results, derived properties, energy closure
/// and warnings.
fn pack_steady_result(
    ctx: &SolverContext,
    config: &NetworkConfig,
    state: &StepState,
    res: &SolveStepResult,
    warnings: Option<Vec<String>>,
    logic: Option<&LogicRuntime>,
) -> SolverResult<SteadyResult> {
    let node_props = node_derived_map(ctx, state);
    let mut nodes = IndexMap::new();
    for (i, node) in config.nodes.iter().enumerate() {
        let mut r = SteadyNodeResult {
            properties: node_props[i].clone(),
            pressure: state.node_p[i],
            temperature: state.node_t[i],
            density: state.node_rho[i],
            quality: None,
            phase: None,
            mass_fractions: None,
            mole_fractions: None,
            partial_pressures: None,
            condensate_fractions: None,
        };
        if ctx.is_real_fluid {
            r.quality = state.quality(i);
            r.phase = state.phase(i).map(|p| p.as_str().to_string());
        }
        if ctx.has_species
            && let Some(y) = &state.node_y[i]
        {
            r.mass_fractions = Some((**y).clone());
        }
        if let Some(c) = composition_report(ctx, state, i) {
            r.mass_fractions = Some(c.mass_fractions);
            r.mole_fractions = Some(c.mole_fractions);
            r.partial_pressures = Some(c.partial_pressures);
            r.condensate_fractions = Some(c.condensate_fractions);
        }
        nodes.insert(node.id.clone(), r);
    }
    let mut branches = IndexMap::new();
    for j in 0..ctx.n_branch {
        let d = branch_derived_properties(ctx, state, j, Some(&node_props), None, None)?;
        branches.insert(
            ctx.branches[j].id.clone(),
            SteadyBranchResult {
                mdot: state.mdots[j],
                velocity: d.velocity,
                d_p: d.d_p,
                reynolds: d.reynolds,
                mach: d.mach,
                volumetric_flow: d.volumetric_flow,
                mass_flux: d.mass_flux,
                dynamic_pressure: d.dynamic_pressure,
                nozzle: d.nozzle,
                turbomachine: d.turbomachine,
            },
        );
    }
    let mut solid_nodes = IndexMap::new();
    for (k, s) in ctx.solid_nodes.iter().enumerate() {
        solid_nodes.insert(
            s.id.clone(),
            SolidSteadyResult {
                temperature: state.solid_t[k],
                melt_fraction: melt_fraction(ctx, k, state.solid_t[k]),
            },
        );
    }
    let junctions = compute_junction_summaries(ctx, state)?;

    // Reported h is a fresh h map (no prevH) at the converged state — see
    // docs/solver-convergence.md §4 for why it can differ from the relaxed
    // map the solution was built on.
    let final_h = compute_conductor_h_map(ctx, state, None, None, None)?;
    let mut conductors = IndexMap::new();
    for (k, cond) in ctx.conductors.iter().enumerate() {
        let tf = cond.from_ref.temperature(state);
        let tt = cond.to_ref.temperature(state);
        let heat_rate = compute_conductor_heat_rate(ctx, k, tf, tt, Some(&final_h), None)?;
        conductors.insert(
            cond.id.clone(),
            ConductorSteadyResult {
                heat_rate,
                heat_transfer_coeff: cond
                    .is_convection()
                    .then(|| effective_h(ctx, Some(&final_h), k)),
                heat_flux: conductor_heat_flux(cond, heat_rate),
                heat_pipe: heat_pipe_report(ctx, k, tf, tt),
                thermoelectric: thermoelectric_report(ctx, k, tf, tt, None),
            },
        );
    }

    let energy_closure = res.energy_closure.as_ref().map(|c| EnergyClosureResult {
        global_w: c.global_w,
        global_relative: c.global_rel(),
        worst_node: c.worst_node.map(|i| ctx.nodes[i].id.clone()),
        worst_node_w: c.worst_node_w,
        worst_node_relative: c.worst_node_rel(),
        scale_w: c.scale_w,
        bound: ENERGY_CLOSURE_REL_BOUND,
        nodes_excluded: c.nodes_excluded as u32,
    });
    // A CONVERGED result must close its energy balance, by whichever exit it
    // certified (the soft exit is gated on it; the strict settle bar and the
    // coupled h-system normally close far below the bound): say so when it
    // does not, rather than certify a state that silently loses energy.
    let mut warnings = warnings;
    for (id, b) in &branches {
        if let Some(n) = &b.nozzle
            && n.regime == NozzleRegime::ShockInNozzle
        {
            warnings.get_or_insert_with(Vec::new).push(format!(
                "nozzle {id}: a normal shock stands inside the divergent section at this back pressure; thrust and exit state are not reported (the nozzle model has no shock capture)"
            ));
        }
    }
    for (j, (id, b)) in branches.iter().enumerate() {
        if let Some(p) = &b.turbomachine {
            let kind = ctx.branches[j].component.type_name();
            let w = turbomachine_warnings(id, kind, p, b.mdot);
            if !w.is_empty() {
                warnings.get_or_insert_with(Vec::new).extend(w);
            }
        }
    }
    if res.converged()
        && let Some(c) = &res.energy_closure
        && !c.within(ENERGY_CLOSURE_REL_BOUND)
    {
        let worst = c
            .worst_node
            .map_or_else(|| "-".to_string(), |i| ctx.nodes[i].id.to_string());
        warnings.get_or_insert_with(Vec::new).push(format!(
            "energy balance closes only to {} of the {} W throughput (global {} W, worst node {} {} W; bound {}) \u{2014} the converged state is not a steady energy balance to the solver's accuracy; tighten settings.tolerance or check the energy coupling of that node",
            to_exp(c.global_rel().max(c.worst_node_rel())),
            to_exp(c.scale_w),
            to_exp(c.global_w),
            worst,
            to_exp(c.worst_node_w),
            to_exp(ENERGY_CLOSURE_REL_BOUND),
        ));
    }

    let heat_exchangers = if ctx.heat_exchangers.is_empty() {
        None
    } else {
        let (results, hx_warnings) = heat_exchanger_results(ctx, state)?;
        if !hx_warnings.is_empty() {
            warnings.get_or_insert_with(Vec::new).extend(hx_warnings);
        }
        Some(results)
    };

    let lf = logic_result_fields(logic);
    Ok(SteadyResult {
        converged: res.converged(),
        iterations: res.iterations as u32,
        newton_iterations: Some(res.newton_iterations as u32),
        residual: res.residual,
        junctions,
        nodes,
        branches,
        solid_nodes: Some(solid_nodes),
        capillary: ctx.capillary.as_ref().map(|c| c.report(&ctx.branches)),
        conductors: Some(conductors),
        aborted: res.aborted().then_some(true),
        ptc_delta_tau: res.ptc_delta_tau.map(PtcDeltaTau::Scalar),
        ptc_shrinks: res.ptc_shrinks,
        user_terminated: lf.user_terminated,
        termination_reason: lf.termination_reason,
        final_registers: lf.final_registers,
        warnings,
        energy_closure,
        heat_exchangers,
        shafts: None,
        interfaces: (!ctx.interfaces.is_empty()).then(|| {
            super::interfaces::interface_report(ctx, state, None)
                .into_iter()
                .collect()
        }),
    })
}
