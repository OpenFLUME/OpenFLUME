//! Setup of one solve attempt: resolved settings, the warm-start vector of
//! unknowns, and the flow-scaled mass-row weights.
//!
//! Everything here runs once, before the first outer iteration.  None of it
//! iterates; it only decides which Newton system the attempt solves and where
//! the iteration starts.

use crate::fluids::FluidModelExt;
use crate::js_compat::{js_max, js_min};
use crate::schema::{ClosureFluidState, Globalization, JacobianKind, SteadySolverKind};
use crate::solver::dof_map::{DofKind, DofMap, EnergyKind};
use crate::solver::kernel::{MDOT_FD_FLOOR, use_coupled_h_mode};
use crate::solver::props::{clamp_to_valid_ph_for, safe_internal_energy_ph, safe_state_ph};
use crate::solver::types::{MomentumClosure, SolverContext, SolverResult, StepState};

use super::node_properties::set_h;
use super::options::{AttemptOverrides, Override, SolveStepOptions};
use super::thresholds::{MASS_ROW_REF_FLOW, MASS_ROW_WEIGHT_MAX, MAX_OUTER_DEFAULT};

/// The settings of one attempt after the retry cascade's overrides have been
/// applied, and the booleans that select which Newton system it solves.
/// Fixed for the whole attempt.
pub(super) struct AttemptConfig<'a> {
    /// Time-step size \[s\]; `None` for a steady solve.
    pub(super) dt: Option<f64>,
    /// Simulation time \[s\] at the end of the step (for time-dependent
    /// boundary conditions); `None` in steady solves.
    pub(super) t: Option<f64>,
    /// Stopping tolerance on the raw residual norm ‖R‖₂ (mixed units; see
    /// the module documentation) and, as a multiple, the settling bars.
    pub(super) tol: f64,
    /// Newton step under-relaxation factor (1 = full step).
    pub(super) relax: f64,
    /// Cap on the Newton iterations of ONE inner solve.
    pub(super) max_iterations: usize,
    /// Cap on the outer Picard iterations of this attempt.
    pub(super) max_outer: usize,
    /// The accepted state the step's storage terms are taken from; `None`
    /// for a steady solve.
    pub(super) prev_state: Option<&'a StepState>,
    /// Lagged closure fluid state (settings.closure_fluid_state = "lagged"):
    /// the h correlations read the fluid state of the start of this (sub)step
    /// — prev_state, the accepted state the step's storage terms are taken
    /// from (the initial state on the first step; the start of the half step
    /// under adaptive step-doubling; the same state for every retry tier) —
    /// and the CURRENT wall temperature.  Within the step h then depends only
    /// on the wall iterate.  h stays frozen inside each inner Newton solve
    /// either way (no h derivative enters the Jacobian), so nothing else
    /// changes.  Steady solves (no dt / prev_state) are unaffected.
    pub(super) lagged_fluid_state: Option<&'a StepState>,
    /// The soft convergence rule exists for the strong P–T–h coupling of
    /// EOS fluids with a dome.  A network whose enthalpy-state fluids are
    /// all single-phase fits (`incompCoolant`) settles to the full fluid_tol
    /// instead: its Jacobi energy sweep converges geometrically, and the soft
    /// bound (10⁴·fluid_tol of h per outer) would otherwise certify a closed
    /// loop with a ~1 % energy imbalance.  Networks with a HEOS fluid keep the
    /// soft rule, gated in steady solves on the energy closure.
    pub(super) any_dome_fluid: bool,
    /// Extended system: for real-fluid transient solves, [P, ṁ, h] are
    /// solved simultaneously.  The 3×3 Jacobian is ill-conditioned in the
    /// two-phase dome because density collapses and the FD derivatives become
    /// noisy, so dome nodes get heavy h under-relaxation (see
    /// `OuterLoop::refresh_dome_relaxation`).
    pub(super) use_extended_system: bool,
    /// Coupled h-system (settings.kineticEnergy): [P, ṁ, h] with
    /// stagnation-enthalpy energy rows, for any EOS class.
    pub(super) use_coupled_h: bool,
    /// Either coupled Newton system running IN TRANSIENT: the real-fluid
    /// extended system, or use_coupled_h's now-transient-capable analytic path
    /// (a reacting junction's closure row, in particular — see the doc comment
    /// at use_coupled_h_mode).  Both are large, expensive-per-iteration systems
    /// (every node carries an energy column) that a hopeless step can grind on
    /// for the full max_iterations/max_outer budget with no other guard: the
    /// three grind-detection bails were written when only the real-fluid
    /// extended system could reach the loop with dt defined, so they gate on
    /// this.  A steady coupled-h solve doesn't need this — a hopeless STEADY
    /// solve just returns non-converged once — but a hopeless TRANSIENT step
    /// left ungated burns the entire budget every single timestep of a run.
    pub(super) transient_coupled_system: bool,
    /// certify_after_coupling (EXPERIMENTAL, opt-in): when on, the certifying
    /// scaled residual is re-measured AFTER the correlation h-map update and
    /// wall re-solve of each outer iteration, and the best-outer / hopeless-step
    /// bookkeeping tracks that post-coupling value (the pre-coupling inner-Newton
    /// residual converges against the PREVIOUS outer's coupling and would
    /// falsely certify — the energy-certification finding).  Only meaningful
    /// for the extended system (real-fluid transient).
    pub(super) check_after_coupling: bool,
    /// Trust-region dogleg (real fluids, the default) rather than the
    /// backtracking line search.
    pub(super) use_trust_region: bool,
    /// Hybrid analytic-dual / finite-difference Jacobian rather than pure
    /// finite differences.
    pub(super) use_hybrid: bool,
    /// Pseudo-transient continuation for a steady real-fluid solve.
    pub(super) ptc_active: bool,
}

impl<'a> AttemptConfig<'a> {
    /// Resolve the options of the solve and the cascade's overrides for this
    /// attempt into the fixed settings and system selectors above.
    pub(super) fn resolve(
        ctx: &SolverContext,
        options: &SolveStepOptions<'a>,
        overrides: &AttemptOverrides,
    ) -> Self {
        let dt = options.dt;
        let globalization = match overrides.globalization {
            Override::Set(g) => g,
            Override::Inherit => options.globalization,
        };
        let prev_state = options.prev_state;
        let lagged_fluid_state =
            if options.closure_fluid_state == Some(ClosureFluidState::Lagged) && dt.is_some() {
                prev_state
            } else {
                None
            };
        let use_extended_system = ctx.is_real_fluid && dt.is_some();
        let use_coupled_h = use_coupled_h_mode(ctx, dt);
        AttemptConfig {
            dt,
            t: options.t,
            tol: options.tol,
            relax: overrides.relaxation.unwrap_or(options.relaxation),
            max_iterations: overrides.max_iterations.unwrap_or(options.max_iterations),
            max_outer: overrides
                .max_outer
                .or(options.max_outer)
                .unwrap_or(MAX_OUTER_DEFAULT),
            prev_state,
            lagged_fluid_state,
            any_dome_fluid: ctx.node_fluid.iter().any(|f| f.capabilities().two_phase),
            use_extended_system,
            use_coupled_h,
            transient_coupled_system: use_extended_system || (use_coupled_h && dt.is_some()),
            check_after_coupling: options.certify_after_coupling && use_extended_system,
            use_trust_region: globalization.unwrap_or(Globalization::TrustRegion)
                == Globalization::TrustRegion
                && ctx.is_real_fluid,
            use_hybrid: options.jacobian.unwrap_or(JacobianKind::Hybrid) == JacobianKind::Hybrid,
            ptc_active: dt.is_none()
                && ctx.is_real_fluid
                && options.steady_solver.unwrap_or(SteadySolverKind::Ptc)
                    != SteadySolverKind::Direct,
        }
    }
}

/// The coupled h-system reads every node's enthalpy — boundaries included
/// — through state.nodeH; analytic nodes get h = h(P, T) (exact).
pub(super) fn seed_node_enthalpies(ctx: &SolverContext, state: &mut StepState) -> SolverResult<()> {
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
    Ok(())
}

/// Warm start: the pressure, mass-flow, interface, tank and mass-fraction entries
/// of the unknown vector from the current state.  The energy entries (if any) are zero until
/// [`seed_coupled_enthalpies`] / [`seed_extended_enthalpies`] set them.
pub(super) fn initial_unknowns(ctx: &SolverContext, state: &StepState, dof: &DofMap) -> Vec<f64> {
    let mut x = vec![0.0; dof.n_var];
    for &node in &ctx.internal_nodes {
        x[dof.internal_pressure_col(node)] = state.node_p[node];
    }
    for j in 0..ctx.n_branch {
        x[dof.mdot_col(j)] = state.mdots[j];
    }
    for k in 0..dof.n_iface {
        x[dof.position_col(k)] = state.iface_x[k];
    }
    for (k, flows) in state.tank_flows.iter().enumerate() {
        for (c, v) in dof.tank_flow_cols(k).into_iter().zip(flows) {
            x[c] = *v;
        }
        if let Some(c) = dof.surface_col(k) {
            x[c] = state.tank_surface_gas_p[k];
        }
    }
    crate::solver::mixture::fill_mass_fractions(ctx, state, dof, &mut x);
    x
}

/// Weights that make the mass rows of the merit norm relative to the flows
/// actually present.  Fixed for the whole step.
///
/// `tol` bounds a residual vector that mixes mass rows \[kg/s\] with momentum
/// \[Pa\] and energy rows, so as an absolute bar it judges a mass imbalance
/// against ~1 kg/s.  In a network whose flows are tiny (microfluidics:
/// 1e-14…1e-8 kg/s) every mass imbalance is already below it: a
/// storage-driven transient (gas cushion, compliance) then "converges" at the
/// warm start with zero Newton iterations and freezes.  Below
/// MASS_ROW_REF_FLOW the mass rows are therefore weighted by
/// MASS_ROW_REF_FLOW / F (F = largest |ṁ| of the warm start, weight capped at
/// MASS_ROW_WEIGHT_MAX) in both the stopping test and the line-search merit.
/// At or above MASS_ROW_REF_FLOW the weight is exactly 1 and every code path
/// is the legacy one, bit for bit.
pub(super) struct MassRowWeights {
    /// The weight of a mass row (1 when the flows are not tiny).
    pub(super) weight: f64,
    /// Per-row weights of the merit norm; `None` when `weight == 1`.
    pub(super) per_row: Option<Vec<f64>>,
    /// Largest |ṁ| of the warm start \[kg/s\].
    flow_scale: f64,
}

impl MassRowWeights {
    /// Weights for the warm start `x` (its ṁ entries set the flow scale).
    pub(super) fn new(ctx: &SolverContext, dof: &DofMap, x: &[f64]) -> Self {
        let mut flow_scale = 0.0;
        for j in 0..ctx.n_branch {
            flow_scale = js_max(flow_scale, x[dof.mdot_col(j)].abs());
        }
        let weight = if flow_scale >= MASS_ROW_REF_FLOW {
            1.0
        } else {
            js_min(
                MASS_ROW_WEIGHT_MAX,
                MASS_ROW_REF_FLOW / js_max(flow_scale, MASS_ROW_REF_FLOW / MASS_ROW_WEIGHT_MAX),
            )
        };
        // Rows whose residual is a mass flow: every nodal mass and species mass
        // balance, the tank complementarity and diffusion rows, plus the branch rows that impose ṁ directly (flow sources,
        // cavitating venturis).
        let per_row: Option<Vec<f64>> = if weight == 1.0 {
            None
        } else {
            let mut w: Vec<f64> = (0..dof.n_var)
                .map(|i| {
                    if matches!(
                        dof.kind_of(i),
                        DofKind::P
                            | DofKind::MassFraction
                            | DofKind::ExchangeFlow
                            | DofKind::SurfaceGasPressure
                    ) {
                        weight
                    } else {
                        1.0
                    }
                })
                .collect();
            for j in 0..ctx.n_branch {
                if matches!(
                    ctx.branches[j].closure,
                    MomentumClosure::FlowSource
                        | MomentumClosure::CavitatingVenturi
                        | MomentumClosure::Injector
                        | MomentumClosure::Nozzle
                        | MomentumClosure::Turbine
                        | MomentumClosure::Compressor
                ) {
                    w[dof.mdot_col(j)] = weight;
                }
            }
            Some(w)
        };
        MassRowWeights {
            weight,
            per_row,
            flow_scale,
        }
    }

    /// The flow \[kg/s\] the merit norm judges a mass row against:
    /// MASS_ROW_REF_FLOW / weight (F below MASS_ROW_REF_FLOW).
    pub(super) fn guard_flow(&self) -> f64 {
        MASS_ROW_REF_FLOW / self.weight
    }

    /// Smallest finite-difference step of a mass-flow column \[kg/s\]:
    /// [`MDOT_FD_FLOOR`]/`weight`, or [`MDOT_FD_FLOOR`] for a warm start at
    /// rest.
    ///
    /// The step of a column is max(|ṁ|·1e-6, floor): a relative step on a
    /// typical magnitude of the unknown (Dennis & Schnabel, *Numerical
    /// Methods for Unconstrained Optimization and Nonlinear Equations*,
    /// 1983, §5.4).  The legacy floor takes that magnitude as 1 kg/s.  A
    /// forward difference of a row quadratic in ṁ (an orifice or turbulent
    /// drop, ∝ ṁ|ṁ|) has the relative slope error h/(2|ṁ|), so in a network
    /// whose flows are F ≪ 1 kg/s the 1e-6 kg/s floor misstates the stiffest
    /// entry of the momentum row: at F = 5e-6 kg/s by 10 %, and the Newton
    /// step then trades a watt of energy residual for hundreds of pascals of
    /// momentum residual, no step reduces the merit norm, and the step
    /// freezes at its warm start (issue #91).  Below MASS_ROW_REF_FLOW the
    /// floor scales with the flow, like the mass-row weight: 1e-3·F, the
    /// relative resolution the legacy floor has at MASS_ROW_REF_FLOW, a
    /// slope error of at most 5e-4 at |ṁ| = F.  At or above
    /// MASS_ROW_REF_FLOW the weight is 1 and the floor is the legacy one.
    /// A warm start at rest carries no flow scale and keeps the legacy
    /// floor, the zero-flow secant that gives a quadratic row a nonzero
    /// slope at ṁ = 0.
    pub(super) fn mdot_fd_floor(&self) -> f64 {
        if self.flow_scale > 0.0 {
            MDOT_FD_FLOOR / self.weight
        } else {
            MDOT_FD_FLOOR
        }
    }
}

/// Coupled h-system warm start: each node's enthalpy, clamped into the
/// fluid's validity range at the warm-start pressure.
pub(super) fn seed_coupled_enthalpies(
    ctx: &SolverContext,
    state: &StepState,
    dof: &DofMap,
    x: &mut [f64],
) {
    for &node in &dof.energy_nodes {
        let f = &ctx.node_fluid[node];
        let (_, ch) = clamp_to_valid_ph_for(
            &**f,
            x[dof.internal_pressure_col(node)],
            state.h_or_nan(node),
        );
        x[dof.energy_col_of(node)] = ch;
    }
}

/// Extended-system warm start: an explicit enthalpy predictor for each
/// internal node — keep the previous enthalpy plus the Pv work term, and let
/// Newton correct it.  For high-pressure real fluids h and u differ
/// significantly (h = u + P/ρ), so using RHS/m_prev (= u) as the h guess would
/// place the initial iterate far from the physical solution.
///
/// The mass flows keep the previous values rather than the mass-balance
/// predictor.  The mass-balance predictor can set ṁ→0 for orifices (where the
/// flow is driven by ΔP, not by density changes), making the 3×3 Jacobian
/// singular at ṁ=0 because d(dP)/dṁ=0 for incompressible orifices.  Keeping
/// the previous iterate avoids this singular start and lets the Newton method
/// correct ṁ from the momentum balance directly.
pub(super) fn seed_extended_enthalpies(
    ctx: &SolverContext,
    state: &StepState,
    cfg: &AttemptConfig<'_>,
    dof: &DofMap,
    x: &mut [f64],
) -> SolverResult<()> {
    for &node in &dof.energy_nodes {
        let n = &ctx.nodes[node];
        // A mixture node at the composition of the state its h belongs to.
        let fluid = &ctx.fluid_of(cfg.prev_state.unwrap_or(state), node)?;
        let (h_prev, p_prev) = match cfg.prev_state {
            Some(p) => (p.h_or_nan(node), p.node_p[node]),
            None => (state.h_or_nan(node), state.node_p[node]),
        };
        let ph_prev = safe_state_ph(&**fluid, p_prev, h_prev)?;
        let m_prev = ph_prev.rho * n.volume;
        let u_prev = safe_internal_energy_ph(&**fluid, p_prev, h_prev)?;
        let q = ctx.heat_input_of_node(node);
        let dt_local = cfg.dt.unwrap_or(0.0);
        let rhs = m_prev * u_prev + dt_local * q;
        let h_guess = rhs / m_prev + p_prev / ph_prev.rho;
        let (_, ch) = clamp_to_valid_ph_for(&**fluid, x[dof.internal_pressure_col(node)], h_guess);
        x[dof.energy_col_of(node)] = ch;
    }
    Ok(())
}

/// Dome-exit restart: replace the explicit predictor of selected nodes by the
/// enthalpy the retry cascade asks for (just outside the dome edge).
pub(super) fn apply_energy_warm_start(
    ctx: &SolverContext,
    warm_start: &[(usize, f64)],
    dof: &DofMap,
    x: &mut [f64],
) {
    for &(node, h) in warm_start {
        let Some(col) = dof.energy_col(node) else {
            continue;
        };
        if dof.energy_kind(node) != EnergyKind::H {
            continue;
        }
        let (_, ch) = clamp_to_valid_ph_for(
            &*ctx.node_fluid[node],
            x[dof.internal_pressure_col(node)],
            h,
        );
        x[col] = ch;
    }
}

/// Steady solves: internal nodes on a compressible-orifice branch, whose
/// pressure drop per Newton iteration is bounded (see
/// `STEADY_ORIFICE_MAX_P_DROP`).  Empty for transient solves.
pub(super) fn steady_orifice_nodes(
    ctx: &SolverContext,
    dof: &DofMap,
    dt: Option<f64>,
) -> Vec<usize> {
    let mut orifice_nodes = Vec::new();
    if dt.is_none() {
        for b in &ctx.branches {
            if b.closure != MomentumClosure::Orifice {
                continue;
            }
            for id in [b.from_idx, b.to_idx] {
                if !orifice_nodes.contains(&id) && dof.pressure_col(id).is_some() {
                    orifice_nodes.push(id);
                }
            }
        }
    }
    orifice_nodes
}

/// Node temperatures at the start of the step: the previous accepted state
/// for a transient, the warm start for a steady solve.  Only internal nodes
/// are filled in.  The legacy transient energy update takes its storage term
/// u(T) from here.
pub(super) fn step_start_temperatures(
    ctx: &SolverContext,
    state: &StepState,
    prev_state: Option<&StepState>,
) -> Vec<f64> {
    let mut start_t = vec![0.0; ctx.nodes.len()];
    for &node in &ctx.internal_nodes {
        start_t[node] = prev_state.map_or(state.node_t[node], |p| p.node_t[node]);
    }
    start_t
}
