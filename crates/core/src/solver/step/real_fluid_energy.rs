//! Segregated real-fluid outer enthalpy update.
//!
//! When the Newton system does not carry h (steady real-fluid solves, and
//! transient real-fluid solves outside the extended system), each internal
//! node's enthalpy is updated once per outer iteration from its own energy
//! balance, with P and ṁ frozen at the inner Newton's values.
//!
//! Steady: the explicit enthalpy balance  Σṁ_out·h = Σṁ_in·h_in + Q + W_pump.
//! Transient: the implicit internal-energy balance over dt, solved for h by
//! bracketing + bisection (the Picard iteration on it is unstable in the
//! dome).  Either way the result is applied with under-relaxation `h_relax`.
//!
//! The transient branch is not reached by the mode selection: a transient solve
//! with any real-fluid node always uses the extended system, which carries h in
//! the Newton unknowns.

use crate::fluids::FluidModel;
use crate::js_compat::{js_max, js_min};
use crate::solver::conductor_h::{HMap, effective_h};
use crate::solver::props::{safe_internal_energy_ph, safe_state_ph};
use crate::solver::thermal::WallResponse;
use crate::solver::turbomachinery::{pump_ends, pump_power_into_fluid};
use crate::solver::types::{
    ConductorKind, SolverContext, SolverError, SolverResult, StepState, TempRef,
};

use super::node_properties::{publish_ph, set_h};

/// Outflow \[kg/s\] below which the steady enthalpy balance of a node is
/// degenerate (no outflow to carry the energy) and h is left alone.
const MIN_OUTFLOW: f64 = 1e-12;
/// |F| below which the implicit energy balance is taken as already solved at
/// the current h.
const ENERGY_BALANCE_SOLVED: f64 = 1e-12;
/// Geometric bracket expansion of the implicit solve: at most this many
/// rounds, each moving an end by `BRACKET_EXPANSION_FRACTION·|h| +
/// BRACKET_EXPANSION_OFFSET` \[J/kg\] (the offset lets a bracket at h ≈ 0
/// still grow).
const BRACKET_EXPANSIONS: usize = 12;
const BRACKET_EXPANSION_FRACTION: f64 = 0.5;
const BRACKET_EXPANSION_OFFSET: f64 = 1000.0;
/// Bisection of the bracketed implicit solve: at most this many halvings,
/// stopping early when |F| < `BISECTION_REL_TOL · max(1, |rhs|)`.
const BISECTION_MAX_ITERS: usize = 15;
const BISECTION_REL_TOL: f64 = 1e-6;

/// Segregated real-fluid outer h-update for one internal node: solve the
/// nodal energy balance for h with P and ṁ frozen at the inner Newton's
/// values (transient: implicit internal-energy balance via bracketing +
/// bisection; steady: explicit enthalpy balance), then apply it with
/// under-relaxation `h_relax`.  Returns the applied |Δh| \[J/kg\].
#[allow(clippy::too_many_arguments)]
pub(super) fn update_segregated_real_fluid_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    wall: Option<&WallResponse>,
    node: usize,
    p_curr: f64,
    h_relax: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
) -> SolverResult<f64> {
    let n = &ctx.nodes[node];
    let fluid: &dyn FluidModel = &*ctx.node_fluid[node];
    if !fluid.capabilities().bounded {
        return Err(SolverError::Invariant(
            "segregated real-fluid update on an analytic node",
        ));
    }
    let h_curr = state.h_or_nan(node);
    let ph_curr = safe_state_ph(fluid, p_curr, h_curr)?;
    let q_conv = convection_heat_rate(ctx, state, h_map, wall, node, ph_curr.t);
    let (mut h_sum, sum_out) = branch_enthalpy_flows(ctx, state, x, node);
    h_sum = add_branch_heat(ctx, state, x, node, fluid, h_sum)?;
    h_sum = add_pump_work(ctx, state, x, node, h_sum)?;
    let q = ctx.heat_input_of_node(node);

    let h_target = if let Some(dt) = dt {
        // Transient: implicit solve for h from the internal-energy balance.
        let rho_curr = ph_curr.rho;
        let rho_prev = prev_state.map_or(rho_curr, |p| p.node_rho[node]);
        let m_prev = rho_prev * n.volume;
        let u_prev = match prev_state {
            Some(p) => safe_internal_energy_ph(fluid, p.node_p[node], p.h_or_nan(node))?,
            None => safe_internal_energy_ph(fluid, p_curr, h_curr)?,
        };
        let balance = ImplicitEnergyBalance {
            fluid,
            p: p_curr,
            v_total: n.volume,
            m_prev,
            dt,
            rhs: m_prev * u_prev + dt * (h_sum + q + q_conv),
        };
        balance.solve(h_curr, rho_curr * n.volume)?
    } else if sum_out > MIN_OUTFLOW {
        // Steady: explicit enthalpy balance
        (h_sum + q + q_conv) / sum_out
    } else {
        return Ok(0.0);
    };

    let h_relaxed = h_curr + h_relax * (h_target - h_curr);
    let (_, clamped) = fluid.clamp_to_valid_ph(p_curr, h_relaxed);
    let delta_h = (clamped - h_curr).abs();
    set_h(state, node, clamped);
    let ph_new = safe_state_ph(fluid, p_curr, clamped)?;
    publish_ph(state, node, &ph_new);
    Ok(delta_h)
}

/// Convection heat rate \[W\] into the fluid node at temperature `t_curr`:
/// Σ h_eff·A·(T_other − T_node) over its convection conductors, with the
/// solid unknowns the wall response covers read through it at the current
/// fluid temperatures.
fn convection_heat_rate(
    ctx: &SolverContext,
    state: &StepState,
    h_map: &HMap,
    wall: Option<&WallResponse>,
    node: usize,
    t_curr: f64,
) -> f64 {
    let n = &ctx.nodes[node];
    let wall = wall.filter(|w| w.slot(node).is_some());
    let wall_t: Vec<f64> = match wall {
        Some(w) => {
            let t_f: Vec<f64> = w
                .fluid_nodes()
                .iter()
                .map(|&f| if f == node { t_curr } else { state.node_t[f] })
                .collect();
            (0..ctx.n_solid).map(|i| w.temperature(i, &t_f)).collect()
        }
        None => Vec::new(),
    };
    let mut q_conv = 0.0;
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
        let g = effective_h(ctx, Some(h_map), k) * area;
        let t_other = match other {
            TempRef::Solid(s) if !wall_t.is_empty() => match ctx.solid_index[s] {
                Some(si) => wall_t[si],
                None => other.temperature(state),
            },
            _ => other.temperature(state),
        };
        q_conv += g * (t_other - t_curr);
    }
    q_conv
}

/// Branch enthalpy flows at the node, upwinded on the inner Newton's ṁ:
/// returns `(h_sum, sum_out)` = (Σ ṁ_in·h_upstream \[W\], Σ ṁ_out \[kg/s\]).
fn branch_enthalpy_flows(
    ctx: &SolverContext,
    state: &StepState,
    x: &[f64],
    node: usize,
) -> (f64, f64) {
    let n_int = ctx.n_int;
    let mut h_sum = 0.0;
    let mut sum_out = 0.0;
    for &j in &ctx.incident_branches[node] {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.to_idx == node && mdot > 0.0 {
            h_sum += mdot * state.h_or_nan(b.from_idx);
        } else if b.from_idx == node && mdot < 0.0 {
            h_sum += -mdot * state.h_or_nan(b.to_idx);
        } else if b.from_idx == node && mdot > 0.0 {
            sum_out += mdot;
        } else if b.to_idx == node && mdot < 0.0 {
            sum_out += -mdot;
        }
    }
    (h_sum, sum_out)
}

/// Add the HeatedPipe branch heat \[W\] delivered into this node (the
/// downstream end of the branch) to `h_sum`, and return the new sum.
/// Accumulates into the running sum (rather than summing the heats first) to
/// keep the floating-point order of the energy balance.
fn add_branch_heat(
    ctx: &SolverContext,
    state: &StepState,
    x: &[f64],
    node: usize,
    fluid: &dyn FluidModel,
    mut h_sum: f64,
) -> SolverResult<f64> {
    let n_int = ctx.n_int;
    for &j in &ctx.incident_branches[node] {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                let p_up = state.node_p[up];
                let h_up = state.h_or_nan(up);
                // The upstream state is evaluated with THIS node's fluid, as
                // the TypeScript goldens expect.
                let ph_up = safe_state_ph(fluid, p_up, h_up)?;
                h_sum += b.component.branch_heat(
                    mdot,
                    ph_up.t,
                    ph_up.cp.unwrap_or(0.0),
                    Some(&ctx.branch_fluid[j]),
                    Some(p_up),
                    Some(h_up),
                )?;
            }
        }
    }
    Ok(h_sum)
}

/// Add the power of the pumps that discharge into this node (the to node
/// for ṁ ≥ 0, the from node under reverse flow) to `h_sum`, at the inner
/// Newton's ṁ and the density of the node the flow leaves.
pub(super) fn add_pump_work(
    ctx: &SolverContext,
    state: &StepState,
    x: &[f64],
    node: usize,
    mut h_sum: f64,
) -> SolverResult<f64> {
    for &j in &ctx.pumps {
        let b = &ctx.branches[j];
        let mdot = x[ctx.n_int + j];
        let (up, down) = pump_ends(b, mdot);
        if down != node {
            continue;
        }
        h_sum += pump_power_into_fluid(b, &*ctx.node_fluid[up], mdot, state.node_rho[up])?;
    }
    Ok(h_sum)
}

/// The implicit transient energy balance of one node over dt, as a scalar
/// equation in its enthalpy h at the frozen pressure `p`:
///
///   F(h) = m(h)·u(h) + dt·ṁ_out(h)·h − RHS = 0
///
/// with m(h) = ρ(p, h)·V, RHS = m_prev·u_prev + dt·(Σṁ_in·h_in + Q + Q_conv).
struct ImplicitEnergyBalance<'a> {
    fluid: &'a dyn FluidModel,
    /// Frozen node pressure \[Pa\].
    p: f64,
    /// Node volume \[m³\].
    v_total: f64,
    /// Fluid mass at the start of the step \[kg\].
    m_prev: f64,
    /// Time step \[s\].
    dt: f64,
    /// RHS of the balance \[J\].
    rhs: f64,
}

impl ImplicitEnergyBalance<'_> {
    /// F(h) at the trial enthalpy `h_test`.
    fn residual(&self, h_test: f64) -> SolverResult<f64> {
        let ph = safe_state_ph(self.fluid, self.p, h_test)?;
        let m_test = ph.rho * self.v_total;
        let u_test = safe_internal_energy_ph(self.fluid, self.p, h_test)?;
        // For nodes with no inflow, the outflow must satisfy the mass balance:
        //   sum_out = (m_prev - m_test) / dt.
        // Using the inner-loop mdot would make the energy equation inconsistent
        // when density collapses across the dome.  We keep the inflow fixed
        // (from the inner loop) and adjust only the net outflow side.
        let sum_out_test = js_max(0.0, (self.m_prev - m_test) / self.dt);
        Ok(m_test * u_test + self.dt * sum_out_test * h_test - self.rhs)
    }

    /// Solve m(h)·u(h) + dt·sumOut·h = RHS with a hybrid fallback +
    /// bisection.  The Picard loop is unstable in the dome (spectral radius
    /// ≫ 1), so the root is bracketed and bisected from a good initial guess.
    /// `m_curr` is the fluid mass at the current h.
    fn solve(&self, h_curr: f64, m_curr: f64) -> SolverResult<f64> {
        let limits = self.fluid.limits().ok_or(SolverError::Invariant(
            "bounded fluid without validity limits",
        ))?;
        let mut h_new = h_curr;
        let f_curr = self.residual(h_curr)?;
        if f_curr.abs() < ENERGY_BALANCE_SOLVED {
            return Ok(h_curr);
        }
        // Initial guess from the linearised implicit solve (du/dh ≈ 1)
        let sum_out_guess = js_max(0.0, (self.m_prev - m_curr) / self.dt);
        let h_guess = self.rhs / (m_curr + self.dt * sum_out_guess);
        let mut h_low = js_min(h_curr, h_guess);
        let mut h_high = js_max(h_curr, h_guess);
        let mut f_low = self.residual(h_low)?;
        let mut f_high = self.residual(h_high)?;
        // Same signs: expand outward geometrically on both sides.
        for _ in 0..BRACKET_EXPANSIONS {
            if f_low * f_high <= 0.0 {
                break;
            }
            h_low = js_max(
                limits.hmin,
                h_low - h_low.abs() * BRACKET_EXPANSION_FRACTION - BRACKET_EXPANSION_OFFSET,
            );
            f_low = self.residual(h_low)?;
            if f_low * f_high <= 0.0 {
                break;
            }
            h_high = js_min(
                limits.hmax,
                h_high + h_high.abs() * BRACKET_EXPANSION_FRACTION + BRACKET_EXPANSION_OFFSET,
            );
            f_high = self.residual(h_high)?;
        }
        if f_low * f_high <= 0.0 {
            for bisect in 0..BISECTION_MAX_ITERS {
                let h_mid = (h_low + h_high) / 2.0;
                let f_mid = self.residual(h_mid)?;
                if f_mid.abs() < BISECTION_REL_TOL * js_max(1.0, self.rhs.abs()) {
                    h_new = h_mid;
                    break;
                }
                if f_mid * f_low <= 0.0 {
                    h_high = h_mid;
                } else {
                    h_low = h_mid;
                    f_low = f_mid;
                }
                if bisect == BISECTION_MAX_ITERS - 1 {
                    h_new = h_mid;
                }
            }
        } else {
            // Fallback: pick the endpoint with smaller |F|
            h_new = if f_low.abs() < f_high.abs() {
                h_low
            } else {
                h_high
            };
        }
        Ok(h_new)
    }
}
