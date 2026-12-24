//! Legacy (ideal-gas / incompressible / species-mixture) outer temperature
//! update.
//!
//! When the Newton system carries only [P, ṁ], each internal node's
//! temperature is updated once per outer iteration from its own energy
//! balance with P and ṁ frozen at the inner Newton's values.
//!
//! Transient: the implicit internal-energy balance over dt, linear in T_new:
//!
//! ```text
//! (m/dt)·cv·T_new + Σṁ_out·cp·T_new + Σ h·A·T_new
//!     = (m_prev/dt)·u(T_start) + Q + Σṁ_in·h_in + Σ h·A·T_wall + …
//! ```
//!
//! Steady: the enthalpy balance `Σṁ_out·h_node = Σṁ_in·h_in + Q + Σ h·A·ΔT`,
//! inverted for T through the node's own fluid.

use crate::components::{BranchEnd, kinetic_end_area};
use crate::fluids::MassFractions;
use crate::fluids::{FluidModelExt, MixtureFluidModel};
use crate::js_compat::{js_max, js_min, js_pow};
use indexmap::IndexMap;

use crate::solver::conductor_h::{HMap, effective_h};
use crate::solver::interfaces::positions_in;
use crate::solver::thermal::WallResponse;
use crate::solver::types::{ConductorKind, SolverContext, SolverResult, StepState, TempRef};

use super::real_fluid_energy::add_pump_work;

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

/// Denominators \[W/K or kg/s\] below this make the node's balance
/// degenerate (no storage, no outflow, no convection to fix T): T is left
/// alone.
const MIN_BALANCE_DENOM: f64 = 1e-12;
/// settings.kineticEnergy steady update: the outflow kinetic energy depends on
/// the node's own temperature (through ρ), so h is iterated to a fixed point;
/// at most this many rounds, stopping when the relative change of h falls
/// below `KE_FIXED_POINT_REL_TOL`.
const KE_FIXED_POINT_MAX_ITERS: usize = 60;
const KE_FIXED_POINT_REL_TOL: f64 = 1e-10;
/// Adaptive T-Picard relaxation (settings.kineticEnergy): starts at, and
/// recovers up to, `T_PICARD_RELAX_MAX`; halves on a sign flip of the raw
/// update, down to `T_PICARD_RELAX_MIN`; grows by `T_PICARD_RECOVERY` per
/// same-sign step.
const T_PICARD_RELAX_MAX: f64 = 0.5;
const T_PICARD_RELAX_MIN: f64 = 0.02;
const T_PICARD_BACKOFF: f64 = 0.5;
const T_PICARD_RECOVERY: f64 = 1.2;

/// Legacy (ideal-gas / incompressible / species-mixture) outer T-update for
/// one internal node: solve the nodal energy balance for T with P and ṁ
/// frozen at the inner Newton's values.  Returns the applied |ΔT| \[K\] against
/// `old_t` (the node's T at the start of this outer iteration), or 0 when the
/// balance is degenerate.  `tn_start` is the node's T at the start of the step
/// (the storage term's reference state).
#[allow(clippy::too_many_arguments)]
pub(super) fn update_legacy_node(
    ctx: &SolverContext,
    state: &mut StepState,
    x: &[f64],
    h_map: &HMap,
    wall: Option<&WallResponse>,
    node: usize,
    p_curr: f64,
    tn_start: f64,
    old_t: f64,
    dt: Option<f64>,
    prev_state: Option<&StepState>,
    t_picard_damp: Option<&mut TPicardDamp>,
) -> SolverResult<f64> {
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
    let conv = convection_coupling(ctx, state, h_map, wall, node);
    let balance = NodeBalance {
        ctx,
        state,
        x,
        props,
        node,
        p_curr,
        t_curr,
        cp,
        rho_curr,
        conv_coeff: conv.coeff,
        conv_rhs: conv.rhs,
        conv_conductance: conv.conductance,
    };
    let new_t = match dt {
        Some(dt) => balance.transient_temperature(dt, tn_start, prev_state)?,
        None => balance.steady_temperature(old_t, t_picard_damp)?,
    };
    match new_t {
        Some(new_t) => {
            state.node_t[node] = new_t;
            Ok((new_t - old_t).abs())
        }
        None => Ok(0.0),
    }
}

/// Convection into the node, as the linear form `Σ h·A·(T_other − T_node)`:
/// returns `(Σ h·A [W/K], Σ h·A·T_other [W])`.  A solid unknown the wall
/// response covers is read through it, `T_s = T_base + Σ S_g·(T_g − T_g0)`,
/// with the node's own temperature kept implicit: its term moves into the
/// coefficient as `h·A·(1 − S_own)`, the other fluid nodes enter at their
/// current temperatures.
fn convection_coupling(
    ctx: &SolverContext,
    state: &StepState,
    h_map: &HMap,
    wall: Option<&WallResponse>,
    node: usize,
) -> ConvectionCoupling {
    let n = &ctx.nodes[node];
    let own = wall.and_then(|w| w.slot(node));
    let mut c = ConvectionCoupling {
        coeff: 0.0,
        rhs: 0.0,
        conductance: 0.0,
    };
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
        c.conductance += g;
        let solid = match other {
            TempRef::Solid(s) => ctx.solid_index[s],
            _ => None,
        };
        if let (Some(w), Some(own), Some(si)) = (wall, own, solid) {
            let s_own = w.sensitivity(si, own);
            let mut t_rest = w.t_base(si) - s_own * w.t_fluid0(own);
            for (slot, &f) in w.fluid_nodes().iter().enumerate() {
                if slot != own {
                    t_rest += w.sensitivity(si, slot) * (state.node_t[f] - w.t_fluid0(slot));
                }
            }
            c.coeff += g * (1.0 - s_own);
            c.rhs += g * t_rest;
        } else {
            c.coeff += g;
            c.rhs += g * other.temperature(state);
        }
    }
    c
}

/// The linear convection form of [`convection_coupling`].
struct ConvectionCoupling {
    /// Coefficient of the node's own temperature \[W/K\].
    coeff: f64,
    /// Heat rate independent of it \[W\].
    rhs: f64,
    /// Σ h·A \[W/K\]: zero when no convection reaches the node.
    conductance: f64,
}

/// The inputs of one node's temperature balance, evaluated at the inner
/// Newton's pressure.
struct NodeBalance<'a> {
    ctx: &'a SolverContext,
    state: &'a StepState,
    /// The inner Newton's unknowns (ṁ of every branch after the pressures).
    x: &'a [f64],
    props: LegacyProps<'a>,
    node: usize,
    p_curr: f64,
    t_curr: f64,
    /// cp \[J/(kg·K)\] and ρ \[kg/m³\] at (p_curr, t_curr).
    cp: f64,
    rho_curr: f64,
    /// Convection coupling, see [`convection_coupling`].
    conv_coeff: f64,
    conv_rhs: f64,
    conv_conductance: f64,
}

impl NodeBalance<'_> {
    /// Heat \[W\] that HeatedPipe-type branches deliver into this node, one
    /// entry per such branch in incident order (the callers accumulate them
    /// one by one into their running sums, which fixes the summation order).
    /// Non-real path: the branch fluid and the available upstream
    /// pressure/state are handed to the heat closure.
    fn branch_heats(&self) -> SolverResult<Vec<f64>> {
        let ctx = self.ctx;
        let n_int = ctx.n_int;
        let mut heats = Vec::new();
        for &j in &ctx.incident_branches[self.node] {
            let b = &ctx.branches[j];
            let mdot = self.x[n_int + j];
            if b.component.has_branch_heat() {
                let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
                if dn == self.node {
                    let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
                    let bf = &ctx.branch_fluid[j];
                    let t_up = self.state.node_t[up];
                    let p_up = self.state.node_p[up];
                    let cp_up = bf.cp(p_up, t_up)?;
                    heats.push(b.component.branch_heat(
                        mdot,
                        t_up,
                        cp_up,
                        Some(bf),
                        Some(p_up),
                        None,
                    )?);
                }
            }
        }
        Ok(heats)
    }

    /// Transient: implicit internal-energy balance over `dt`, linear in the
    /// new temperature.  `None` when the denominator is degenerate.
    fn transient_temperature(
        &self,
        dt: f64,
        tn_start: f64,
        prev_state: Option<&StepState>,
    ) -> SolverResult<Option<f64>> {
        let (ctx, state, x, props) = (self.ctx, self.state, self.x, &self.props);
        let (node, p_curr, t_curr, cp, rho_curr) =
            (self.node, self.p_curr, self.t_curr, self.cp, self.rho_curr);
        let n_int = ctx.n_int;
        let (m_curr, m_prev) = self.node_masses(prev_state);
        let tn = tn_start;
        let cv = props.cv(state, node, p_curr, t_curr)?;
        let coeff_storage = (m_curr * cv) / dt;
        let mut coeff_out = 0.0;
        let mut outflow_h = 0.0;
        let mut rhs = (m_prev / dt) * props.internal_energy(state, node, p_curr, tn)?
            + ctx.heat_input_of_node(node);
        for &j in &ctx.incident_branches[node] {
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
        for qb in self.branch_heats()? {
            rhs += qb;
        }
        rhs = add_pump_work(ctx, state, x, node, rhs)?;
        rhs -= self.boundary_work(dt, prev_state);
        let denom = coeff_storage + coeff_out + self.conv_coeff;
        if denom > MIN_BALANCE_DENOM {
            let u_k = props.internal_energy(state, node, p_curr, t_curr)?;
            let rhs_adj = rhs - (m_curr / dt) * u_k - outflow_h
                + (m_curr / dt) * cv * t_curr
                + coeff_out * t_curr;
            return Ok(Some((rhs_adj + self.conv_rhs) / denom));
        }
        Ok(None)
    }

    /// Fluid mass in the node \[kg\] at the current and the previous state.  A
    /// gas-cushion node (settings: entrapped gas of polytropic exponent
    /// `poly`) holds liquid in the volume the gas does not occupy.
    fn node_masses(&self, prev_state: Option<&StepState>) -> (f64, f64) {
        if let Some(law) = &self.ctx.volume_laws[self.node] {
            let positions = positions_in(self.x, self.ctx.interfaces.len());
            let v_curr = law.volume(self.p_curr, positions);
            let m_curr = self.rho_curr * v_curr;
            let m_prev = prev_state.map_or(m_curr, |p| {
                p.node_rho[self.node] * law.volume_of_state(p, self.node)
            });
            return (m_curr, m_prev);
        }
        let n = &self.ctx.nodes[self.node];
        let (node, p_curr, rho_curr) = (self.node, self.p_curr, self.rho_curr);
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
        (m_curr, m_prev)
    }

    /// Boundary work rate P·(V − V_prev)/dt \[W\] the fluid of a
    /// variable-volume node does on its moving wall over the step; 0 for a
    /// constant-volume node and for fluid models without flow work.
    fn boundary_work(&self, dt: f64, prev_state: Option<&StepState>) -> f64 {
        let (Some(law), Some(prev)) = (&self.ctx.volume_laws[self.node], prev_state) else {
            return 0.0;
        };
        if !law.boundary_work {
            return 0.0;
        }
        let positions = positions_in(self.x, self.ctx.interfaces.len());
        let v_curr = law.volume(self.p_curr, positions);
        let v_prev = law.volume_of_state(prev, self.node);
        self.p_curr * (v_curr - v_prev) / dt
    }

    /// Steady: enthalpy balance inverted for T.  `None` when the balance is
    /// degenerate; otherwise the (damped, with settings.kineticEnergy) new T.
    fn steady_temperature(
        &self,
        old_t: f64,
        t_picard_damp: Option<&mut TPicardDamp>,
    ) -> SolverResult<Option<f64>> {
        let (ctx, state, x, props) = (self.ctx, self.state, self.x, &self.props);
        let (node, p_curr, cp, rho_curr) = (self.node, self.p_curr, self.cp, self.rho_curr);
        let (conv_coeff, conv_rhs) = (self.conv_coeff, self.conv_rhs);
        let n_int = ctx.n_int;
        let incident = &ctx.incident_branches[node];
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
                h_sum +=
                    mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, state.node_rho[up]);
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
        for qb in self.branch_heats()? {
            h_sum += qb;
            if qb != 0.0 {
                branch_heat_in = true;
            }
        }
        h_sum = add_pump_work(ctx, state, x, node, h_sum)?;
        let q = ctx.heat_input_of_node(node);
        // No enthalpy enters the node at all — no inflow, no heat, no
        // convection — so the steady balance does not determine its T: with only
        // an outflow it returns h = −keOut/ṁ_out ≤ 0, i.e. T ≈ 0 K.  That is what
        // a dead end at its zero-flow root sees once a round-off ṁ ~ 1e-14 kg/s
        // happens to leave it (the next outer then evaluates ρ(P, 0 K) = ∞).
        // Hold T instead.
        if sum_in == 0.0 && q == 0.0 && !branch_heat_in && self.conv_conductance == 0.0 {
            return Ok(None);
        }
        let denom = sum_out * cp + conv_coeff;
        if denom > MIN_BALANCE_DENOM {
            let mut h_node = (h_sum + q + conv_rhs - ke_out) / (sum_out + conv_coeff / cp);
            if ctx.kinetic_energy && ke_out != 0.0 {
                h_node = self.settle_outflow_kinetic_energy(h_node, h_sum, q, sum_out)?;
            }
            let mut new_t = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
            if ctx.kinetic_energy {
                new_t = damp_t_picard(node, old_t, new_t, t_picard_damp);
            }
            return Ok(Some(new_t));
        }
        Ok(None)
    }

    /// The outflow kinetic energy depends on this node's own temperature
    /// (through ρ), so solve the scalar energy balance self-consistently
    /// instead of lagging KE one outer iteration — at high subsonic Mach the
    /// lag destabilises the T-Picard loop.  The fixed point is contractive for
    /// subsonic flow (|d(KE)/dh| = (γ−1)M² < 1 for an ideal gas), so a few
    /// iterations settle it.  Returns the settled static enthalpy.
    fn settle_outflow_kinetic_energy(
        &self,
        h_start: f64,
        h_sum: f64,
        q: f64,
        sum_out: f64,
    ) -> SolverResult<f64> {
        let (ctx, state, x, props) = (self.ctx, self.state, self.x, &self.props);
        let (node, p_curr, cp) = (self.node, self.p_curr, self.cp);
        let n_int = ctx.n_int;
        let mut h_node = h_start;
        for _ in 0..KE_FIXED_POINT_MAX_ITERS {
            let t_try = props.temperature_from_enthalpy(state, node, p_curr, h_node)?;
            let rho_try = props.density(state, node, p_curr, t_try)?;
            let mut ke_out_try = 0.0;
            for &j in &ctx.incident_branches[node] {
                let b = &ctx.branches[j];
                let mdot = x[n_int + j];
                if b.from_idx == node && mdot > 0.0 {
                    ke_out_try += mdot * kinetic_energy_at(ctx, j, BranchEnd::From, mdot, rho_try);
                } else if b.to_idx == node && mdot < 0.0 {
                    ke_out_try += -mdot * kinetic_energy_at(ctx, j, BranchEnd::To, mdot, rho_try);
                }
            }
            let h_next =
                (h_sum + q + self.conv_rhs - ke_out_try) / (sum_out + self.conv_coeff / cp);
            let settled =
                (h_next - h_node).abs() <= KE_FIXED_POINT_REL_TOL * js_max(1.0, h_node.abs());
            h_node = h_next;
            if settled {
                break;
            }
        }
        Ok(h_node)
    }
}

/// Damp the outer T-Picard.  The stagnation-enthalpy coupling closes a
/// T → ρ → V → T feedback loop through the momentum solve which limit-cycles
/// undamped near choking (per-outer |ΔT| plateaus above the settle bar and the
/// solve never certifies).  The damping is ADAPTIVE per node: a sign flip of
/// the raw update means the local Picard slope is < −1, so the relaxation is
/// halved until the damped map contracts (λ < 2/(1+|slope|)); steady same-sign
/// progress lets it recover.  The fixed point is unchanged.
fn damp_t_picard(
    node: usize,
    old_t: f64,
    new_t: f64,
    t_picard_damp: Option<&mut TPicardDamp>,
) -> f64 {
    let raw_delta = new_t - old_t;
    let mut relax_t = T_PICARD_RELAX_MAX;
    if let Some(damp) = t_picard_damp {
        if let Some(&(last, relax)) = damp.get(&node) {
            relax_t = if last * raw_delta < 0.0 {
                js_max(T_PICARD_RELAX_MIN, relax * T_PICARD_BACKOFF)
            } else {
                js_min(T_PICARD_RELAX_MAX, relax * T_PICARD_RECOVERY)
            };
        }
        damp.insert(node, (raw_delta, relax_t));
    }
    old_t + relax_t * raw_delta
}
