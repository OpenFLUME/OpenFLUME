//! Legacy (ideal-gas / incompressible) outer temperature update.

use crate::components::{BranchEnd, kinetic_end_area};
use crate::fluids::MassFractions;
use crate::fluids::{FluidModelExt, MixtureFluidModel};
use crate::js_compat::{js_max, js_min, js_pow};
use indexmap::IndexMap;

use crate::solver::conductor_h::{HMap, effective_h};
use crate::solver::types::{ConductorKind, SolverContext, SolverResult, StepState};

/// Mixture-aware property access for the legacy energy update.  In a species
/// network a node's assigned fluid is the CARRIER continuum, whose
/// cp/cv/h/u/ρ are NOT the mixture's: reading them mixes substances inside
/// one energy balance (transported enthalpy from the carrier, stored internal
/// energy from the carrier, but the balance's own denominators and the
/// residual kernel's densities from the mixture).  Every property is routed
/// through the mixture rules when a composition exists.  With no species each
/// accessor is exactly the carrier call it replaces, so non-species solves
/// are bit-identical.
pub(super) struct LegacyProps<'a> {
    ctx: &'a SolverContext,
    mix: Option<&'a crate::fluids::IdealGasMixture>,
}

impl LegacyProps<'_> {
    pub(super) fn y(&self, state: &StepState, node: usize) -> MassFractions {
        state.node_y[node].as_deref().cloned().unwrap_or_default()
    }

    pub(super) fn cp(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.cp_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].cp(p, t)?,
        })
    }

    pub(super) fn cv(&self, state: &StepState, node: usize, p: f64, t: f64) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.cv_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].cv(p, t)?,
        })
    }

    pub(super) fn enthalpy(
        &self,
        state: &StepState,
        node: usize,
        p: f64,
        t: f64,
    ) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.enthalpy_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].enthalpy(p, t)?,
        })
    }

    pub(super) fn internal_energy(
        &self,
        state: &StepState,
        node: usize,
        p: f64,
        t: f64,
    ) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.internal_energy_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].internal_energy(p, t)?,
        })
    }

    pub(super) fn density(
        &self,
        state: &StepState,
        node: usize,
        p: f64,
        t: f64,
    ) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.density_mix(p, t, &self.y(state, node)),
            None => self.ctx.node_fluid[node].density(p, t)?,
        })
    }

    pub(super) fn temperature_from_enthalpy(
        &self,
        state: &StepState,
        node: usize,
        p: f64,
        h: f64,
    ) -> SolverResult<f64> {
        Ok(match self.mix {
            Some(m) => m.temperature_from_enthalpy_mix(p, h, &self.y(state, node)),
            None => self.ctx.node_fluid[node].temperature_from_enthalpy(p, h)?,
        })
    }
}

/// settings.kineticEnergy: specific kinetic energy V²/2 carried by branch j
/// at a node's state, with V = ṁ/(ρA) and the branch's own flow area —
/// stagnation-enthalpy transport for the quasi-1-D compressible
/// formulation.  ρ at the upstream endpoint comes from the current state
/// (Picard-lagged, exact at convergence); ρ at this node uses rhoCurr
/// computed below at the inner Newton's fresh pressure.
pub(super) fn kinetic_energy_at(
    ctx: &SolverContext,
    j: usize,
    end: BranchEnd,
    mdot: f64,
    rho: f64,
) -> f64 {
    if !ctx.kinetic_energy {
        return 0.0;
    }
    let comp = ctx.branches[j].component.as_ref();
    let Some(a) = kinetic_end_area(comp, end) else {
        return 0.0;
    };
    if !(a > 0.0) || !(rho > 0.0) {
        return 0.0;
    }
    let v = mdot / (rho * a);
    0.5 * v * v
}

/// Per-node adaptive T-Picard damping state (settings.kineticEnergy legacy
/// solves): `(last raw delta, relaxation)`.
pub(super) type TPicardDamp = IndexMap<usize, (f64, f64)>;

/// Legacy (ideal-gas / incompressible / species-mixture) outer T-update for
/// one internal node: solve the nodal energy balance for T with P and ṁ
/// frozen at the inner Newton's values.  Returns the applied |ΔT| against
/// `old_t` (the node's T at the start of this outer iteration), or 0 when the
/// balance is degenerate.
#[allow(clippy::too_many_arguments)]
pub(super) fn update_legacy_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    node: usize,
    p_curr: f64,
    tn_start: f64,
    old_t: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
    t_picard_damp: Option<&mut TPicardDamp>,
) -> SolverResult<f64> {
    let n_int = ctx.n_int;
    let n = &ctx.nodes[node];
    let incident = &ctx.incident_branches[node];
    let t_curr = state.node_t[node];
    let props = LegacyProps {
        ctx,
        mix: if ctx.has_species {
            ctx.mixture_fluid.as_ref()
        } else {
            None
        },
    };
    let cp = props.cp(state, node, p_curr, t_curr)?;
    let rho_curr = props.density(state, node, p_curr, t_curr)?;

    let mut conv_coeff = 0.0;
    let mut conv_rhs = 0.0;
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
        conv_coeff += g;
        conv_rhs += g * other.temperature(state);
    }

    if let Some(dt) = dt {
        let v_total = n.volume;
        let mut v = v_total;
        let mut m_curr = rho_curr * v;
        let m_prev;
        if let (Some((vg0, poly)), Some(prev)) = (n.gas_cushion, prev_state) {
            let p0 = n.pressure.unwrap_or(p_curr);
            let c = p0 * js_pow(vg0, poly);
            let vg_curr = js_pow(c / p_curr, 1.0 / poly);
            let vg_prev = js_pow(c / prev.node_p[node], 1.0 / poly);
            v = v_total - vg_curr;
            m_curr = rho_curr * v;
            m_prev = prev.node_rho[node] * (v_total - vg_prev);
        } else {
            let rho_prev = prev_state.map_or(rho_curr, |p| p.node_rho[node]);
            m_prev = rho_prev * v;
        }
        let tn = tn_start;
        let cv = props.cv(state, node, p_curr, t_curr)?;
        let coeff_storage = (m_curr * cv) / dt;
        let mut coeff_out = 0.0;
        let mut outflow_h = 0.0;
        let mut rhs = (m_prev / dt) * props.internal_energy(state, node, p_curr, tn)?
            + ctx.heat_input_of_node(node);
        for &j in incident {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            if b.to_idx == node && mdot > 0.0 {
                let up = b.from_idx;
                rhs += mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
                rhs += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, state.node_rho[up]);
            } else if b.from_idx == node && mdot < 0.0 {
                let up = b.to_idx;
                rhs += -mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
                rhs += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, state.node_rho[up]);
            } else if b.from_idx == node && mdot > 0.0 {
                coeff_out += mdot * cp;
                outflow_h += mdot * props.enthalpy(state, node, p_curr, t_curr)?;
                outflow_h += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_curr);
            } else if b.to_idx == node && mdot < 0.0 {
                coeff_out += -mdot * cp;
                outflow_h += -mdot * props.enthalpy(state, node, p_curr, t_curr)?;
                outflow_h += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_curr);
            }
        }
        for &j in incident {
            let b = &ctx.branches[j];
            let mdot = x[n_int + j];
            if b.component.has_branch_heat() {
                let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
                if dn == node {
                    let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                    // Non-real path: still hand the branch fluid and the
                    // available upstream pressure/state to the heat closure.
                    let bf = &ctx.branch_fluid[j];
                    let t_up = state.node_t[up];
                    let p_up = state.node_p[up];
                    let cp_up = bf.cp(p_up, t_up)?;
                    rhs +=
                        b.component
                            .branch_heat(mdot, t_up, cp_up, Some(bf), Some(p_up), None)?;
                }
            }
        }
        let denom = coeff_storage + coeff_out + conv_coeff;
        if denom > 1e-12 {
            let u_k = props.internal_energy(state, node, p_curr, t_curr)?;
            let rhs_adj = rhs - (m_curr / dt) * u_k - outflow_h
                + (m_curr / dt) * cv * t_curr
                + coeff_out * t_curr;
            let new_t = (rhs_adj + conv_rhs) / denom;
            state.node_t[node] = new_t;
            return Ok((new_t - old_t).abs());
        }
        return Ok(0.0);
    }

    let mut sum_out = 0.0;
    let mut sum_in = 0.0;
    let mut branch_heat_in = false;
    let mut h_sum = 0.0;
    // Kinetic energy leaving with the outflows at THIS node's state —
    // subtracted so the solved h is the STATIC enthalpy.
    let mut ke_out = 0.0;
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.to_idx == node && mdot > 0.0 {
            sum_in += mdot;
            let up = b.from_idx;
            h_sum += mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
            h_sum += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, state.node_rho[up]);
        } else if b.from_idx == node && mdot < 0.0 {
            sum_in += -mdot;
            let up = b.to_idx;
            h_sum += -mdot * props.enthalpy(state, up, state.node_p[up], state.node_t[up])?;
            h_sum += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, state.node_rho[up]);
        } else if b.from_idx == node && mdot > 0.0 {
            sum_out += mdot;
            ke_out += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_curr);
        } else if b.to_idx == node && mdot < 0.0 {
            sum_out += -mdot;
            ke_out += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_curr);
        }
    }
    for &j in incident {
        let b = &ctx.branches[j];
        let mdot = x[n_int + j];
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                let bf = &ctx.branch_fluid[j];
                let t_up = state.node_t[up];
                let p_up = state.node_p[up];
                let cp_up = bf.cp(p_up, t_up)?;
                let qb = b
                    .component
                    .branch_heat(mdot, t_up, cp_up, Some(bf), Some(p_up), None)?;
                h_sum += qb;
                if qb != 0.0 {
                    branch_heat_in = true;
                }
            }
        }
    }
    let q = ctx.heat_input_of_node(node);
    // No enthalpy enters the node at all — no inflow, no heat, no
    // convection — so the steady balance does not determine its T: with only
    // an outflow it returns h = −keOut/ṁ_out ≤ 0, i.e. T ≈ 0 K.  That is what
    // a dead end at its zero-flow root sees once a round-off ṁ ~ 1e-14 kg/s
    // happens to leave it (the next outer then evaluates ρ(P, 0 K) = ∞).
    // Hold T instead.
    if sum_in == 0.0 && q == 0.0 && !branch_heat_in && conv_coeff == 0.0 {
        return Ok(0.0);
    }
    let denom = sum_out * cp + conv_coeff;
    if denom > 1e-12 {
        let mut h_node = (h_sum + q + conv_rhs - ke_out) / (sum_out + conv_coeff / cp);
        if ctx.kinetic_energy && ke_out != 0.0 {
            // The outflow kinetic energy depends on this node's own temperature
            // (through ρ), so solve the scalar energy balance self-consistently
            // instead of lagging KE one outer iteration — at high subsonic Mach
            // the lag destabilises the T-Picard loop.  The fixed point is
            // contractive for subsonic flow (|d(KE)/dh| = (γ−1)M² < 1 for an
            // ideal gas), so a few iterations settle it.
            for _ in 0..60 {
                let t_try = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
                let rho_try = props.density(state, node, p_curr, t_try)?;
                let mut ke_out_try = 0.0;
                for &j in incident {
                    let b = &ctx.branches[j];
                    let mdot = x[n_int + j];
                    if b.from_idx == node && mdot > 0.0 {
                        ke_out_try +=
                            mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_try);
                    } else if b.to_idx == node && mdot < 0.0 {
                        ke_out_try +=
                            -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_try);
                    }
                }
                let h_next = (h_sum + q + conv_rhs - ke_out_try) / (sum_out + conv_coeff / cp);
                let settled = (h_next - h_node).abs() <= 1e-10 * js_max(1.0, h_node.abs());
                h_node = h_next;
                if settled {
                    break;
                }
            }
        }
        let mut new_t = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
        if ctx.kinetic_energy {
            // Damp the outer T-Picard.  The stagnation-enthalpy coupling closes a
            // T → ρ → V → T feedback loop through the momentum solve which
            // limit-cycles undamped near choking (per-outer |ΔT| plateaus above
            // the settle bar and the solve never certifies).  The damping is
            // ADAPTIVE per node: a sign flip of the raw update means the local
            // Picard slope is < −1, so the relaxation is halved until the damped
            // map contracts (λ < 2/(1+|slope|)); steady same-sign progress lets it
            // recover.  The fixed point is unchanged.
            let raw_delta = new_t - old_t;
            let mut relax_t = 0.5;
            if let Some(damp) = t_picard_damp {
                if let Some(&(last, relax)) = damp.get(&node) {
                    relax_t = if last * raw_delta < 0.0 {
                        js_max(0.02, relax * 0.5)
                    } else {
                        js_min(0.5, relax * 1.2)
                    };
                }
                damp.insert(node, (raw_delta, relax_t));
            }
            new_t = old_t + relax_t * raw_delta;
        }
        state.node_t[node] = new_t;
        return Ok((new_t - old_t).abs());
    }
    Ok(0.0)
}
