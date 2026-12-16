//! Segregated real-fluid outer enthalpy update.

use crate::fluids::FluidModel;
use crate::js_compat::{js_max, js_min};

use super::node_properties::{publish_ph, set_h};
use crate::solver::conductor_h::{HMap, effective_h};
use crate::solver::props::{safe_internal_energy_ph, safe_state_ph};
use crate::solver::types::{ConductorKind, SolverContext, SolverError, SolverResult, StepState};

/// Segregated real-fluid outer h-update for one internal node: solve the
/// nodal energy balance for h with P and ṁ frozen at the inner Newton's
/// values (transient: implicit internal-energy balance via bracketing +
/// bisection; steady: explicit enthalpy balance), then apply it with
/// under-relaxation `h_relax`.  Returns the applied |Δh|.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_segregated_real_fluid_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    node: usize,
    p_curr: f64,
    h_relax: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
) -> SolverResult<f64> {
    let n_int = ctx.n_int;
    let n = &ctx.nodes[node];
    let fluid: &dyn FluidModel = &*ctx.node_fluid[node];
    if !fluid.capabilities().bounded {
        return Err(SolverError::msg(
            "segregated real-fluid update on an analytic node",
        ));
    }
    let incident = &ctx.incident_branches[node];
    let h_curr = state.h(node).unwrap_or(f64::NAN);
    let ph_curr = safe_state_ph(fluid, p_curr, h_curr)?;
    let t_curr = ph_curr.t;

    // Convection heat rate (W) into the fluid node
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
        q_conv += g * (other.temperature(state) - t_curr);
    }

    // Branch enthalpy flows
    let mut h_sum = 0.0;
    let mut sum_out = 0.0;
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.to_idx == node && mdot > 0.0 {
            h_sum += mdot * state.h(b.from_idx).unwrap_or(f64::NAN);
        } else if b.from_idx == node && mdot < 0.0 {
            h_sum += -mdot * state.h(b.to_idx).unwrap_or(f64::NAN);
        } else if b.from_idx == node && mdot > 0.0 {
            sum_out += mdot;
        } else if b.to_idx == node && mdot < 0.0 {
            sum_out += -mdot;
        }
    }

    // HeatedPipe branch heat
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                let p_up = state.node_p[up];
                let h_up = state.h(up).unwrap_or(f64::NAN);
                // (The TS evaluates the upstream state with THIS node's fluid.)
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

    let q = ctx.heat_input_of_node(node);

    if let Some(dt) = dt {
        // Transient: implicit solve for h from the internal-energy balance.
        let v_total = n.volume;
        let rho_curr = ph_curr.rho;
        let m_curr = rho_curr * v_total;
        let rho_prev = prev_state.map_or(rho_curr, |p| p.node_rho[node]);
        let m_prev = rho_prev * v_total;
        let u_prev = match prev_state {
            Some(p) => {
                safe_internal_energy_ph(fluid, p.node_p[node], p.h(node).unwrap_or(f64::NAN))?
            }
            None => safe_internal_energy_ph(fluid, p_curr, h_curr)?,
        };
        let rhs = m_prev * u_prev + dt * (h_sum + q + q_conv);

        // Solve m(h)·u(h) + dt·sumOut·h = RHS with a hybrid fallback +
        // bisection.  The Picard loop is unstable in the dome (spectral
        // radius ≫ 1), so the root is bracketed and bisected from a good
        // initial guess.
        let limits = fluid
            .limits()
            .ok_or_else(|| SolverError::msg("bounded fluid without validity limits"))?;
        let energy_residual = |h_test: f64| -> SolverResult<f64> {
            let ph = safe_state_ph(fluid, p_curr, h_test)?;
            let m_test = ph.rho * v_total;
            let u_test = safe_internal_energy_ph(fluid, p_curr, h_test)?;
            // For nodes with no inflow, the outflow must satisfy the mass balance:
            //   sum_out = (m_prev - m_test) / dt.
            // Using the inner-loop mdot would make the energy equation inconsistent
            // when density collapses across the dome.  We keep the inflow fixed
            // (from the inner loop) and adjust only the net outflow side.
            let sum_out_test = js_max(0.0, (m_prev - m_test) / dt);
            Ok(m_test * u_test + dt * sum_out_test * h_test - rhs)
        };
        let mut h_new = h_curr;
        let f_curr = energy_residual(h_curr)?;
        if f_curr.abs() < 1e-12 {
            h_new = h_curr;
        } else {
            // Initial guess from the linearised implicit solve (du/dh ≈ 1)
            let sum_out_guess = js_max(0.0, (m_prev - m_curr) / dt);
            let h_guess = rhs / (m_curr + dt * sum_out_guess);
            let mut h_low = js_min(h_curr, h_guess);
            let mut h_high = js_max(h_curr, h_guess);
            let mut f_low = energy_residual(h_low)?;
            let mut f_high = energy_residual(h_high)?;
            // Same signs: expand outward geometrically on both sides.
            for _ in 0..12 {
                if f_low * f_high <= 0.0 {
                    break;
                }
                h_low = js_max(limits.hmin, h_low - h_low.abs() * 0.5 - 1000.0);
                f_low = energy_residual(h_low)?;
                if f_low * f_high <= 0.0 {
                    break;
                }
                h_high = js_min(limits.hmax, h_high + h_high.abs() * 0.5 + 1000.0);
                f_high = energy_residual(h_high)?;
            }
            if f_low * f_high <= 0.0 {
                for bisect in 0..15 {
                    let h_mid = (h_low + h_high) / 2.0;
                    let f_mid = energy_residual(h_mid)?;
                    if f_mid.abs() < 1e-6 * js_max(1.0, rhs.abs()) {
                        h_new = h_mid;
                        break;
                    }
                    if f_mid * f_low <= 0.0 {
                        h_high = h_mid;
                    } else {
                        h_low = h_mid;
                        f_low = f_mid;
                    }
                    if bisect == 14 {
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
        }
        let h_relaxed = h_curr + h_relax * (h_new - h_curr);
        let (_, clamped) = fluid.clamp_to_valid_ph(p_curr, h_relaxed);
        let delta_h = (clamped - h_curr).abs();
        set_h(state, node, clamped);
        let ph_new = safe_state_ph(fluid, p_curr, clamped)?;
        publish_ph(state, node, &ph_new);
        return Ok(delta_h);
    }

    // Steady: explicit enthalpy balance
    if sum_out > 1e-12 {
        let h_target = (h_sum + q + q_conv) / sum_out;
        let h_new = h_curr + h_relax * (h_target - h_curr);
        let (_, clamped) = fluid.clamp_to_valid_ph(p_curr, h_new);
        let delta_h = (clamped - h_curr).abs();
        set_h(state, node, clamped);
        let ph_new = safe_state_ph(fluid, p_curr, clamped)?;
        publish_ph(state, node, &ph_new);
        return Ok(delta_h);
    }
    Ok(0.0)
}
