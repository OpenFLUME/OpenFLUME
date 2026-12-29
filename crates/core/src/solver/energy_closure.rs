//! Steady energy closure: how well a candidate steady state satisfies the
//! nodal energy balances the solver itself solves.
//!
//! For every internal fluid node the closure is the steady energy row,
//! evaluated at the state with the solver's own bookkeeping:
//!
//! ```text
//!   R_i = Σ_in ṁ (h_up + V²/2)  −  Σ_out ṁ (h_i + V²/2)  +  Q_i
//!         + Σ_conv G_k (T_k − T_i)  +  Σ q_branch  +  Σ W_machine   [W]
//! ```
//!
//! — the same terms, upwinding, kinetic-energy evaluation, conductor h map and
//! branch-heat closure call as the energy update of the path that owns the
//! node (coupled h-system row in `kernel.rs`, segregated real-fluid balance in
//! `step/real_fluid_energy.rs`, legacy T balance in `step/legacy_energy.rs`).
//! Turbine, compressor and pump shaft work enters the outlet node's balance
//! as in the row (a pump's on a caloric fluid only its dissipated share,
//! see `FluidModel::enthalpy_includes_flow_work`).  R_i is not normalised
//! by an enthalpy: enthalpy offsets are arbitrary (the reference state of
//! each EOS), so a relative closure built on |ṁ h| would be
//! offset-dependent.  The scale is instead
//! the network's energy THROUGHPUT, built only from offset-free magnitudes:
//!
//! ```text
//!   S = max(1 W, Σ_i [ Σ_in ṁ |h_up − h_i| + |Q_i| + Σ_conv |G_k (T_k − T_i)|
//!                      + Σ |q_branch| + Σ |W_machine|
//!                      + Σ ṁ V²/2 (in and out) ])
//! ```
//!
//! i.e. every enthalpy change a node imposes on the fluid it receives and
//! every heat rate it exchanges — ṁ·cp·ΔT-like and |Q|-like terms.  Both the
//! global closure |Σ_i R_i| (internal advection cancels; what remains is the
//! net boundary-flow, heat-input and wall exchange) and the worst node
//! max_i |R_i| are judged against the SAME network scale, so a passive node
//! (its own throughput ≈ 0) is not divided by ~0.  The 1 W floor is the
//! coupled h-system's own row floor (`h_power_ref`) and keeps an isothermal
//! adiabatic network (S → 0) from dividing round-off by round-off.
//!
//! Excluded nodes (`nodes_excluded`): reacting-junction nodes, whose energy
//! row is the thermochemical closure (h pinned to the junction model's T0),
//! not a balance; and nodes with neither outflow nor a convection conductor,
//! whose balance does not determine their state (every path holds or pins h
//! there).

use super::conductor_h::{HMap, effective_h};
use super::heat_exchanger::{
    exchanger_heat_into, exchanger_heat_into_boundaries, exchangers_at_state,
};
use super::props::safe_state_ph;
use super::turbomachinery::work_by_outlet;
use super::types::{ConductorKind, SolverContext, SolverResult, StepState, TempRef};
use crate::components::{BranchEnd, kinetic_end_area};
use crate::fluids::{FluidModelExt, IdealGasMixture, MixtureFluidModel};
use crate::js_compat::js_max;

/// Relative bound on the steady energy closure (global and per node, both
/// against the throughput scale S): 1e-4.  A converged steady result whose
/// closure exceeds it carries a warning, and the soft-convergence exit of the
/// outer loop is refused above it.  Measured (docs/dev/verification-record.md,
/// "Deliberate deviations from 0.4.1"): the 190 steady
/// solves of the core test suite certified by the strict settle bar close to
/// ≤ 2.0e-6 of S (real fluids ≤ 6.5e-7), while the ungated soft exit
/// certified a pumped water loop at 2.2e-3 (0.9 % of its duty).  The bound
/// sits 50× above every strict-bar closure and 20× below that defect; at it
/// the loop's temperatures are within 5 mK of the settled state.
pub const ENERGY_CLOSURE_REL_BOUND: f64 = 1e-4;

/// Floor of the throughput scale \[W\] (see the module doc).
const SCALE_FLOOR_W: f64 = 1.0;

/// Energy closure of one candidate steady state.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EnergyClosure {
    /// Σ_i R_i over the checked internal nodes \[W\] (positive: energy
    /// accumulates, i.e. more enters than leaves).
    pub global_w: f64,
    /// Node with the largest |R_i| (None when no node was checked).
    pub worst_node: Option<usize>,
    /// R_i of [`worst_node`](Self::worst_node) \[W\].
    pub worst_node_w: f64,
    /// Throughput scale S \[W\].
    pub scale_w: f64,
    pub nodes_checked: usize,
    pub nodes_excluded: usize,
}

impl EnergyClosure {
    /// |Σ R_i| / S.
    pub fn global_rel(&self) -> f64 {
        self.global_w.abs() / self.scale_w
    }

    /// max |R_i| / S.
    pub fn worst_node_rel(&self) -> f64 {
        self.worst_node_w.abs() / self.scale_w
    }

    /// Both the global and every per-node closure within `bound` (relative
    /// to S).  A non-finite closure is never within any bound.
    pub fn within(&self, bound: f64) -> bool {
        self.global_rel() <= bound && self.worst_node_rel() <= bound
    }
}

/// Which energy update owns a node, and so which bookkeeping its row uses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RowPath {
    /// Steady coupled h-system (settings.kineticEnergy): the kernel's row.
    Coupled,
    /// Segregated real-fluid enthalpy balance (`update_segregated_real_fluid_node`).
    Segregated,
    /// Legacy T balance (`update_legacy_node`).
    Legacy,
}

/// The property readers of the closure, each exactly as the energy update
/// that owns the node reads it.
struct ClosureReader<'a> {
    ctx: &'a SolverContext,
    state: &'a StepState,
    /// The species mixture, when the network has one.
    mix: Option<&'a IdealGasMixture>,
    use_coupled_h: bool,
}

impl ClosureReader<'_> {
    /// Which energy update owns `node`.
    fn path_of(&self, node: usize) -> RowPath {
        if self.use_coupled_h {
            RowPath::Coupled
        } else if self.ctx.node_fluid[node].capabilities().enthalpy_state {
            RowPath::Segregated
        } else {
            RowPath::Legacy
        }
    }

    /// Node enthalpy as the owning update reads it: the h unknown on the
    /// h-primary paths, the (mixture-aware) h(P, T) on the legacy one.
    fn enthalpy(&self, node: usize, path: RowPath) -> SolverResult<f64> {
        let (ctx, state) = (self.ctx, self.state);
        if path != RowPath::Legacy
            && let Some(h) = state.h(node)
        {
            return Ok(h);
        }
        let (p, t) = (state.node_p[node], state.node_t[node]);
        if path == RowPath::Legacy {
            if let Some(m) = self.mix {
                let y = state.node_y[node].as_deref().cloned().unwrap_or_default();
                return Ok(m.enthalpy_mix(p, t, &y));
            }
            return Ok(ctx.node_fluid[node].enthalpy(p, t)?);
        }
        Ok(ctx.node_fluid[node].enthalpy_pt(p, t)?)
    }

    /// Specific kinetic energy v²/2 \[J/kg\] carried by branch `j` at the
    /// given end and density (0 unless settings.kineticEnergy).
    fn half_v2(&self, j: usize, end: BranchEnd, mdot: f64, rho: f64) -> f64 {
        let ctx = self.ctx;
        if !ctx.kinetic_energy {
            return 0.0;
        }
        let Some(a) = kinetic_end_area(ctx.branches[j].component.as_ref(), end) else {
            return 0.0;
        };
        if !(a > 0.0) || !(rho > 0.0) {
            return 0.0;
        }
        let v = mdot / (rho * a);
        0.5 * v * v
    }

    /// Branch heat \[W\] a HeatedPipe-type branch `j` delivers into `node`,
    /// evaluated as the owning update does (`path`).
    fn branch_heat_into(&self, node: usize, j: usize, path: RowPath) -> SolverResult<f64> {
        let (ctx, state) = (self.ctx, self.state);
        let b = &ctx.branches[j];
        let mdot = state.mdots[j];
        let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
        let p_up = state.node_p[up];
        Ok(match path {
            RowPath::Legacy => {
                let bf = &ctx.branch_fluid[j];
                let t_up = state.node_t[up];
                let cp_up = bf.cp(p_up, t_up)?;
                b.component
                    .branch_heat(mdot, t_up, cp_up, Some(bf), Some(p_up), None)?
            }
            RowPath::Coupled | RowPath::Segregated => {
                let h_up = self.enthalpy(up, path)?;
                // The kernel evaluates the upstream state with the upstream
                // node's fluid; the segregated update with THIS node's.
                let fluid = if path == RowPath::Coupled {
                    ctx.fluid_of(state, up)?
                } else {
                    ctx.node_fluid[node].clone()
                };
                let ph_up = safe_state_ph(&*fluid, p_up, h_up)?;
                // As the kernel: a mixture stream at its own composition.
                let branch_fluid = if ctx.node_mixture[up].is_some() {
                    &fluid
                } else {
                    &ctx.branch_fluid[j]
                };
                b.component.branch_heat(
                    mdot,
                    ph_up.t,
                    ph_up.cp.unwrap_or(0.0),
                    Some(branch_fluid),
                    Some(p_up),
                    Some(h_up),
                )?
            }
        })
    }
}

/// The energy bookkeeping of one node.
struct NodeClosure {
    /// Residual of the node's energy balance \[W\].
    bal: f64,
    /// Throughput of the node: Σ |each energy flow| \[W\].
    throughput: f64,
    /// Σ ṁ_out \[kg/s\].
    sum_out: f64,
}

/// Energy balance of one internal node from the branch flows, branch heat and
/// convection (not yet the node's own heat input).
fn node_closure(
    ctx: &SolverContext,
    reader: &ClosureReader<'_>,
    h_map: &HMap,
    node: usize,
    path: RowPath,
) -> SolverResult<NodeClosure> {
    let state = reader.state;
    let h_i = reader.enthalpy(node, path)?;
    let t_i = state.node_t[node];
    let rho_i = state.node_rho[node];
    let mut bal = 0.0;
    let mut throughput = 0.0;
    let mut sum_out = 0.0;
    for &j in &ctx.incident_branches[node] {
        let b = &ctx.branches[j];
        let mdot = state.mdots[j];
        let inflow = if b.to_idx == node && mdot > 0.0 {
            Some((b.from_idx, BranchEnd::From, mdot))
        } else if b.from_idx == node && mdot < 0.0 {
            Some((b.to_idx, BranchEnd::To, -mdot))
        } else {
            None
        };
        if let Some((up, end, m)) = inflow {
            let h_up = reader.enthalpy(up, path)?;
            let ke = reader.half_v2(j, end, mdot, state.node_rho[up]);
            bal += m * (h_up + ke);
            throughput += m * ((h_up - h_i).abs() + ke);
        } else if mdot != 0.0 {
            let end = if b.from_idx == node {
                BranchEnd::From
            } else {
                BranchEnd::To
            };
            let m = mdot.abs();
            let ke = reader.half_v2(j, end, mdot, rho_i);
            sum_out += m;
            bal -= m * (h_i + ke);
            throughput += m * ke;
        }
        if b.component.has_branch_heat() {
            let dn = if mdot >= 0.0 { b.to_idx } else { b.from_idx };
            if dn == node {
                let q = reader.branch_heat_into(node, j, path)?;
                bal += q;
                throughput += q.abs();
            }
        }
    }
    for &k in &ctx.convection_conductors[node] {
        let cond = &ctx.conductors[k];
        let ConductorKind::Convection { area, .. } = cond.kind else {
            continue;
        };
        let other: TempRef = if cond.from == ctx.nodes[node].id {
            cond.to_ref
        } else {
            cond.from_ref
        };
        let q = effective_h(ctx, Some(h_map), k) * area * (other.temperature(state) - t_i);
        bal += q;
        throughput += q.abs();
    }
    Ok(NodeClosure {
        bal,
        throughput,
        sum_out,
    })
}

/// Steady energy closure of `state` (see the module doc).  `h_map` is the
/// conductor h map the next energy update would use (the solver's own,
/// relaxed map — not a fresh one); `use_coupled_h` selects the coupled
/// h-system bookkeeping.
pub fn steady_energy_closure(
    ctx: &SolverContext,
    state: &StepState,
    h_map: &HMap,
    use_coupled_h: bool,
) -> SolverResult<EnergyClosure> {
    let reader = ClosureReader {
        ctx,
        state,
        mix: if ctx.has_species {
            ctx.mixture_fluid.as_ref()
        } else {
            None
        },
        use_coupled_h,
    };

    let exchangers = exchangers_at_state(ctx, state)?;
    let machine_work = if ctx.turbomachines.is_empty() && ctx.pumps.is_empty() {
        Vec::new()
    } else {
        work_by_outlet(ctx, state)?
    };
    let mut out = EnergyClosure::default();
    let mut scale = 0.0;
    let mut worst_abs = -1.0;
    for &node in &ctx.internal_nodes {
        if ctx
            .junctions
            .iter()
            .any(|jn| jn.node_idx == node && jn.thermochemistry().is_some())
        {
            out.nodes_excluded += 1;
            continue;
        }
        let NodeClosure {
            mut bal,
            mut throughput,
            sum_out,
        } = node_closure(ctx, &reader, h_map, node, reader.path_of(node))?;
        if !(sum_out > 1e-12) && ctx.convection_conductors[node].is_empty() {
            out.nodes_excluded += 1;
            continue;
        }
        let q = ctx.heat_input_of_node(node);
        bal += q;
        throughput += q.abs();
        if let Some(fuel) = ctx.fuel_source_of_node(node) {
            let q_fuel = fuel.enthalpy_rate();
            bal += q_fuel;
            throughput += q_fuel.abs();
        }
        if !exchangers.is_empty() {
            let q_hx = exchanger_heat_into(&exchangers, node);
            bal += q_hx;
            throughput += q_hx.abs();
        }
        for &(dn, w) in &machine_work {
            if dn == node {
                bal += w;
                throughput += w.abs();
            }
        }

        out.nodes_checked += 1;
        out.global_w += bal;
        scale += throughput;
        // NaN never compares greater: record it explicitly so a failed
        // property evaluation cannot hide behind a finite worst node.
        if bal.abs() > worst_abs || (bal.is_nan() && !out.worst_node_w.is_nan()) {
            worst_abs = if bal.is_nan() {
                f64::INFINITY
            } else {
                bal.abs()
            };
            out.worst_node = Some(node);
            out.worst_node_w = bal;
        }
    }
    // A stream reversed into a boundary takes its duty out of every row:
    // count it as unclosed (the solve itself fails on it, see
    // `check_exchanger_outlets`).
    if !exchangers.is_empty() {
        let lost = exchanger_heat_into_boundaries(ctx, &exchangers);
        if lost != 0.0 {
            out.global_w += lost;
            scale += lost.abs();
        }
    }
    out.scale_w = js_max(SCALE_FLOOR_W, scale);
    Ok(out)
}
