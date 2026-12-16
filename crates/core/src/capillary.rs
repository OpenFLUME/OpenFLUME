//! Capillary-network state (`capillary.ts`): node wetting, meniscus
//! integration and the discrete events of capillary-driven microfluidics.
//!
//! Every `CapillaryChannel`'s pressure drop is a pure function of its frozen
//! fill state.  This module is the ONLY place that state changes, once per
//! ACCEPTED transient step (driven from `transient::stateful_components`, with
//! snapshot/rollback for adaptive step-doubling candidates), plus once at
//! construction to settle the initial condition.
//!
//! Per accepted step of size dt ending at time t:
//!
//!  1. Each channel is updated against the node wetness at the START of the
//!     step (so the result does not depend on branch order):
//!     * `filling` — the meniscus ODE is integrated across the step (RK4
//!       sub-steps) against a Thevenin equivalent of the rest of the network
//!       seen from the channel's two nodes (driving-point conductance G_th of
//!       the network linearised at the solved state):
//!       `q(s) = [q0 (1 + G_th R(s0)) − G_th k (s − s0)] / (1 + G_th R(s))`,
//!       `R(s) = r_liq s + r_gas (L − s)`, `k = ρ g Δz / L`.  G_th → ∞
//!       recovers the pressure-driven Washburn law exactly; G_th → 0 (a
//!       syringe pump) gives q = q0.  s ≤ 0 → pinnedInlet; s ≥ L →
//!       pinnedOutlet when a stop valve guards the exit, else full + the exit
//!       node is wetted;
//!     * `pinnedInlet` reopens when P_wet − P_dry + P_cap > 0;
//!     * `pinnedOutlet` bursts when P_wet − P_dry − ρ g Δz ≥ P_burst (exit
//!       node wetted); recedes when P_wet − P_dry − ρ g Δz + P_cap < 0.
//!  2. Newly wetted nodes are committed; at each one, every incident capillary
//!     channel reacts (dry → filling / pinnedInlet / trapped; pinnedOutlet
//!     whose exit is this node → full ("triggered"); filling / pinnedInlet
//!     whose DRY end is this node → trapped).
//!
//! Front overshoot past a channel end within one step is clamped (O(dt)
//! timing error per event).
//!
//! # Port note
//!
//! The TypeScript network holds references to the channel components; here it
//! holds their branch indices and reaches them through the solver's branch
//! list (`as_any_mut` downcast).

// `!(x > 0.0)` is deliberate: unlike `x <= 0.0` it is also true for NaN,
// which is how the TypeScript guards reject failed property evaluations.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;

use crate::components::capillary_channel::{CAPILLARY_GRAVITY, FillSide};
use crate::components::{CapillaryChannel, DropContext};
use crate::dual::variable;
use crate::js_compat::{js_max, js_min};
use crate::schema::{
    Branch, BranchComponent, CapillaryBranchState, CapillaryChannelStatus, CapillaryEvent,
    CapillaryEventKind, CapillarySnapshot, ChannelEnd, FluidNode, NodeWetness,
};
use crate::schema::{BranchId, NodeId};
use crate::solver::pressure_drop::component_pressure_drop;
use crate::solver::types::{MomentumClosure, SolverBranch, SolverContext, StepState};

/// Initial wetness of every node touched by a capillary channel:
/// `initiallyWet` when given; otherwise a node is dry exactly when every
/// branch touching it is a capillaryChannel.  Nodes no capillary channel
/// touches are absent.  Ordered like `nodes` (the TS map insertion order).
pub fn initial_node_wetness(nodes: &[FluidNode], branches: &[Branch]) -> IndexMap<NodeId, bool> {
    let mut touches_ordinary: HashSet<&NodeId> = HashSet::new();
    let mut touches_capillary: HashSet<&NodeId> = HashSet::new();
    for b in branches {
        let set = if matches!(b.component, BranchComponent::CapillaryChannel { .. }) {
            &mut touches_capillary
        } else {
            &mut touches_ordinary
        };
        set.insert(&b.from);
        set.insert(&b.to);
    }
    let mut wet = IndexMap::new();
    for n in nodes {
        if !touches_capillary.contains(&n.id) {
            continue;
        }
        wet.insert(
            n.id.clone(),
            n.initially_wet
                .unwrap_or_else(|| touches_ordinary.contains(&n.id)),
        );
    }
    wet
}

#[derive(Debug, Clone)]
struct CapBranch {
    /// Index into the solver's branch arrays (StepState.mdots).
    j: usize,
    id: BranchId,
    from: NodeId,
    to: NodeId,
}

/// Target meniscus travel per RK4 sub-step, as a fraction of L.
const SUBSTEP_FRACTION: f64 = 0.005;
const MAX_SUBSTEPS: f64 = 2000.0;

/// Integrate ds/dt = v(s) from s0 over dt (RK4), stopping at the first exit
/// from [0, L].  Returns the end position (clamped) and, when an end was
/// reached, the time into the step at which it was reached.
fn integrate_meniscus(s0: f64, dt: f64, l: f64, v: &dyn Fn(f64) -> f64) -> (f64, Option<f64>) {
    let v0 = v(s0).abs();
    let n = js_min(
        MAX_SUBSTEPS,
        js_max(1.0, ((v0 * dt) / (SUBSTEP_FRACTION * l)).ceil()),
    );
    let h = dt / n;
    let mut s = s0;
    let mut i = 0.0;
    while i < n {
        let k1 = v(s);
        let k2 = v(s + 0.5 * h * k1);
        let k3 = v(s + 0.5 * h * k2);
        let k4 = v(s + h * k3);
        let prev = s;
        s += (h / 6.0) * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
        if s <= 0.0 || s >= l {
            let edge = if s <= 0.0 { 0.0 } else { l };
            let frac = if s == prev {
                1.0
            } else {
                (edge - prev) / (s - prev)
            };
            return (edge, Some((i + js_min(1.0, js_max(0.0, frac))) * h));
        }
        i += 1.0;
    }
    (s, None)
}

fn channel(branches: &[SolverBranch], j: usize) -> &CapillaryChannel {
    branches[j]
        .component
        .as_any()
        .downcast_ref::<CapillaryChannel>()
        .expect("capillary branch")
}

fn channel_mut(branches: &mut [SolverBranch], j: usize) -> &mut CapillaryChannel {
    branches[j]
        .component
        .as_any_mut()
        .downcast_mut::<CapillaryChannel>()
        .expect("capillary branch")
}

fn side_of(end_is_from: bool) -> FillSide {
    if end_is_from {
        FillSide::From
    } else {
        FillSide::To
    }
}

/// Rollback snapshot of the network state.
#[derive(Debug, Clone)]
pub struct CapillaryNetworkSnapshot {
    channels: Vec<(f64, FillSide, CapillaryChannelStatus)>,
    wet: Vec<(NodeId, bool)>,
    events: usize,
}

#[derive(Debug, Clone)]
pub struct CapillaryNetwork {
    channels: Vec<CapBranch>,
    /// Wetness of every node touched by a capillary channel.
    pub wet: IndexMap<NodeId, bool>,
    /// Event log (time-ordered).
    pub events: Vec<CapillaryEvent>,
    incident: HashMap<NodeId, Vec<usize>>,
}

struct WetRequest {
    node: NodeId,
    branch: BranchId,
    time: Option<f64>,
}

impl CapillaryNetwork {
    /// Build the network and settle the initial condition (resets every
    /// channel's fill state).
    pub fn new(config: &crate::schema::NetworkConfig, branches: &mut [SolverBranch]) -> Self {
        let mut channels = Vec::new();
        for (j, b) in branches.iter().enumerate() {
            if b.component.as_any().is::<CapillaryChannel>() {
                channels.push(CapBranch {
                    j,
                    id: b.id.clone(),
                    from: b.from.clone(),
                    to: b.to.clone(),
                });
            }
        }
        let mut incident: HashMap<NodeId, Vec<usize>> = HashMap::new();
        for (k, cb) in channels.iter().enumerate() {
            for n in [&cb.from, &cb.to] {
                incident.entry(n.clone()).or_default().push(k);
            }
        }
        let mut net = CapillaryNetwork {
            channels,
            wet: initial_node_wetness(&config.nodes, &config.branches),
            events: Vec::new(),
            incident,
        };
        net.initialize(branches);
        net
    }

    fn initialize(&mut self, branches: &mut [SolverBranch]) {
        let mut to_wet = Vec::new();
        for cb in &self.channels {
            let c = channel_mut(branches, cb.j);
            c.fill = 0.0;
            c.side = FillSide::None;
            c.status = CapillaryChannelStatus::Dry;
            if c.initial_fill <= 0.0 {
                continue;
            }
            c.side = side_of(c.initial_fill_from == ChannelEnd::From);
            c.fill = js_min(1.0, c.initial_fill) * c.length;
            if c.fill < c.length {
                c.status = CapillaryChannelStatus::Filling;
                continue;
            }
            let exit = if c.side == FillSide::From {
                &cb.to
            } else {
                &cb.from
            };
            let exit_end = if c.side == FillSide::From {
                ChannelEnd::To
            } else {
                ChannelEnd::From
            };
            if self.wet.get(exit).copied().unwrap_or(false) {
                c.status = CapillaryChannelStatus::Full;
            } else if c.burst_pressure_at(exit_end).is_some() {
                c.status = CapillaryChannelStatus::PinnedOutlet;
            } else {
                c.status = CapillaryChannelStatus::Full;
                to_wet.push(WetRequest {
                    node: exit.clone(),
                    branch: cb.id.clone(),
                    time: None,
                });
            }
        }
        // Dry channels starting at an initially wet node.
        let wet_nodes: Vec<NodeId> = self
            .wet
            .iter()
            .filter(|(_, w)| **w)
            .map(|(n, _)| n.clone())
            .collect();
        for node in wet_nodes {
            self.on_node_wetted(branches, &node, 0.0);
        }
        self.commit(branches, to_wet, 0.0);
    }

    /// Advance every channel by one ACCEPTED step of size `dt` ending at `t`.
    pub fn advance(&mut self, ctx: &mut SolverContext, state: &StepState, dt: f64, t: f64) {
        let first_event = self.events.len();
        let g_th = self.thevenin_conductances(ctx, state, dt, t);
        let branches = &mut ctx.branches;
        let node_index = &ctx.node_index;
        let mut to_wet = Vec::new();
        let mut log: Vec<CapillaryEvent> = Vec::new();
        for cb in &self.channels {
            let c = channel_mut(branches, cb.j);
            if c.side == FillSide::None {
                continue; // dry, full-of-gas channels: nothing moves
            }
            let dir = c.side.sign();
            let (wet_end, dry_end) = if dir == 1.0 {
                (&cb.from, &cb.to)
            } else {
                (&cb.to, &cb.from)
            };
            let exit_end = if dir == 1.0 {
                ChannelEnd::To
            } else {
                ChannelEnd::From
            };
            let wi = node_index[wet_end];
            let p_from = state.node_p[node_index[&cb.from]];
            let p_to = state.node_p[node_index[&cb.to]];
            let rho = state.node_rho[wi];
            let dp_wet = dir * (p_from - p_to);
            let ev = |time: f64, kind, node: &NodeId| CapillaryEvent {
                time,
                kind,
                branch: cb.id.clone(),
                node: node.clone(),
            };
            match c.status {
                CapillaryChannelStatus::Filling => {
                    let mu = state.node_mu[wi];
                    let r_liq = c.liquid_resistance(mu) / c.length;
                    let r_gas = c.gas_resistance() / c.length;
                    let len = c.length;
                    let r_of = move |s: f64| r_gas * len + (r_liq - r_gas) * s;
                    let k = (rho * CAPILLARY_GRAVITY * dir * c.elevation_change) / c.length;
                    let s0 = c.fill;
                    let q0 = (dir * state.mdots[cb.j]) / rho;
                    let g = g_th.get(&cb.id).copied().unwrap_or(f64::INFINITY);
                    let d = dp_wet + c.capillary_pressure;
                    let area = c.area;
                    let v: Box<dyn Fn(f64) -> f64> = if g.is_finite() {
                        Box::new(move |s| {
                            (q0 * (1.0 + g * r_of(s0)) - g * k * (s - s0))
                                / (area * (1.0 + g * r_of(s)))
                        })
                    } else {
                        Box::new(move |s| (d - k * s) / (area * r_of(s)))
                    };
                    let (s, t_hit) = integrate_meniscus(s0, dt, c.length, &*v);
                    // Events are stamped at the interpolated arrival time.
                    let t_event = t_hit.map_or(t, |th| t - dt + th);
                    if s <= 0.0 {
                        c.fill = 0.0;
                        c.status = CapillaryChannelStatus::PinnedInlet;
                        log.push(ev(t_event, CapillaryEventKind::Pinned, wet_end));
                    } else if s >= c.length {
                        c.fill = c.length;
                        if c.burst_pressure_at(exit_end).is_some() {
                            c.status = CapillaryChannelStatus::PinnedOutlet;
                            log.push(ev(t_event, CapillaryEventKind::Pinned, dry_end));
                        } else {
                            c.status = CapillaryChannelStatus::Full;
                            to_wet.push(WetRequest {
                                node: dry_end.clone(),
                                branch: cb.id.clone(),
                                time: Some(t_event),
                            });
                        }
                    } else {
                        c.fill = s;
                    }
                }
                CapillaryChannelStatus::PinnedInlet => {
                    if dp_wet + c.capillary_pressure > 0.0 {
                        c.status = CapillaryChannelStatus::Filling;
                        log.push(ev(t, CapillaryEventKind::Released, wet_end));
                        // Liquid FORCED through the closed entrance during
                        // this step did enter the channel.
                        let q0 = (dir * state.mdots[cb.j]) / rho;
                        if q0 > 0.0 {
                            c.fill = js_min(c.length, (q0 * dt) / c.area);
                        }
                    }
                }
                CapillaryChannelStatus::PinnedOutlet => {
                    let head = rho * CAPILLARY_GRAVITY * dir * c.elevation_change;
                    let drive = dp_wet - head;
                    let burst = c.burst_pressure_at(exit_end).unwrap_or(f64::NAN);
                    if drive >= burst {
                        c.status = CapillaryChannelStatus::Full;
                        log.push(ev(t, CapillaryEventKind::Burst, dry_end));
                        to_wet.push(WetRequest {
                            node: dry_end.clone(),
                            branch: cb.id.clone(),
                            time: None,
                        });
                    } else if drive + c.capillary_pressure < 0.0 {
                        c.status = CapillaryChannelStatus::Filling;
                        log.push(ev(t, CapillaryEventKind::Released, dry_end));
                    }
                }
                _ => {} // full / trapped: no motion
            }
        }
        self.events.extend(log);
        self.commit(branches, to_wet, t);
        // Keep the log time-ordered (stable sort of this step's events).
        let mut tail = self.events.split_off(first_event);
        tail.sort_by(|x, y| {
            x.time
                .partial_cmp(&y.time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        self.events.extend(tail);
    }

    /// Driving-point conductance \[m³/(s·Pa)\] of the network seen by each
    /// FILLING channel, excluding the channel itself — from the nodal
    /// Laplacian of the network linearised at the solved state:
    /// z = eᵀ G⁻¹ e is the driving-point resistance WITH the channel, so
    /// G_th = 1/z − g_channel.  Boundary nodes are grounded; flow sources are
    /// open circuits; a floating node is tied to ground by a 1e-12-relative
    /// conductance.  Absent (∞) when both channel nodes are boundaries.
    fn thevenin_conductances(
        &self,
        ctx: &SolverContext,
        state: &StepState,
        dt: f64,
        t: f64,
    ) -> HashMap<BranchId, f64> {
        let mut out = HashMap::new();
        let filling: Vec<&CapBranch> = self
            .channels
            .iter()
            .filter(|cb| channel(&ctx.branches, cb.j).status == CapillaryChannelStatus::Filling)
            .collect();
        if filling.is_empty() {
            return out;
        }
        let n = ctx.n_int;
        let idx = |id: &NodeId| ctx.internal_index(id);
        if filling
            .iter()
            .all(|cb| idx(&cb.from).is_none() && idx(&cb.to).is_none())
        {
            return out;
        }
        let mut g = vec![vec![0.0; n]; n];
        let mut g_branch = vec![0.0; ctx.n_branch];
        for j in 0..ctx.n_branch {
            let b = &ctx.branches[j];
            if b.closure == MomentumClosure::FlowSource {
                continue;
            }
            let gj = branch_conductance(ctx, state, j, dt, t);
            g_branch[j] = gj;
            if !(gj > 0.0) {
                continue;
            }
            let a = ctx.nodes[b.from_idx].internal;
            let c = ctx.nodes[b.to_idx].internal;
            if let Some(a) = a {
                g[a][a] += gj;
            }
            if let Some(c) = c {
                g[c][c] += gj;
            }
            if let (Some(a), Some(c)) = (a, c) {
                g[a][c] -= gj;
                g[c][a] -= gj;
            }
        }
        let mut max_diag: f64 = 0.0;
        for (i, row) in g.iter().enumerate() {
            max_diag = js_max(max_diag, row[i]);
        }
        if !(max_diag > 0.0) {
            return out;
        }
        for (i, row) in g.iter_mut().enumerate() {
            row[i] += 1e-12 * max_diag;
        }
        let lu = lu_factor(&g);
        for cb in filling {
            let a = idx(&cb.from);
            let c = idx(&cb.to);
            if a.is_none() && c.is_none() {
                continue;
            }
            let mut e = vec![0.0; n];
            if let Some(a) = a {
                e[a] += 1.0;
            }
            if let Some(c) = c {
                e[c] -= 1.0;
            }
            let xs = lu_solve(&lu, &e);
            let mut z = 0.0;
            for i in 0..n {
                z += e[i] * xs[i];
            }
            out.insert(
                cb.id.clone(),
                if z > 0.0 {
                    js_max(0.0, 1.0 / z - g_branch[cb.j])
                } else {
                    f64::INFINITY
                },
            );
        }
        out
    }

    /// Wet the queued nodes (deduplicated) and react every incident channel.
    fn commit(&mut self, branches: &mut [SolverBranch], mut queue: Vec<WetRequest>, t: f64) {
        // Earliest arrival wins when several fronts reach one node in a step.
        queue.sort_by(|x, y| {
            x.time
                .unwrap_or(t)
                .partial_cmp(&y.time.unwrap_or(t))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        for WetRequest { node, branch, time } in queue {
            if self.wet.get(&node).copied().unwrap_or(false) {
                continue;
            }
            let te = time.unwrap_or(t);
            self.wet.insert(node.clone(), true);
            self.log(te, CapillaryEventKind::NodeWetted, &branch, &node);
            self.on_node_wetted(branches, &node, te);
        }
    }

    fn on_node_wetted(&mut self, branches: &mut [SolverBranch], node: &NodeId, t: f64) {
        let list = self.incident.get(node).cloned().unwrap_or_default();
        for k in list {
            let cb = self.channels[k].clone();
            let here_from = cb.from == *node;
            let here = side_of(here_from);
            let other = if here_from { &cb.to } else { &cb.from };
            let other_wet = self.wet.get(other).copied().unwrap_or(false);
            let c = channel_mut(branches, cb.j);
            let mut event = None;
            match c.status {
                CapillaryChannelStatus::Dry => {
                    if other_wet {
                        c.status = CapillaryChannelStatus::Trapped;
                        event = Some(CapillaryEventKind::AirTrapped);
                    } else {
                        c.side = here;
                        c.fill = 0.0;
                        if c.capillary_pressure > 0.0 {
                            c.status = CapillaryChannelStatus::Filling;
                        } else {
                            c.status = CapillaryChannelStatus::PinnedInlet;
                            event = Some(CapillaryEventKind::Pinned);
                        }
                    }
                }
                // Liquid arrived at this valve's exit from elsewhere: the
                // valve opens (trigger valve).
                CapillaryChannelStatus::PinnedOutlet if c.side != here => {
                    c.status = CapillaryChannelStatus::Full;
                    event = Some(CapillaryEventKind::Triggered);
                }
                CapillaryChannelStatus::Filling | CapillaryChannelStatus::PinnedInlet
                    if c.side != here =>
                {
                    if c.fill >= c.length {
                        c.status = CapillaryChannelStatus::Full;
                    } else {
                        c.status = CapillaryChannelStatus::Trapped;
                        event = Some(CapillaryEventKind::AirTrapped);
                    }
                }
                _ => {}
            }
            if let Some(kind) = event {
                self.log(t, kind, &cb.id, node);
            }
        }
    }

    fn log(&mut self, time: f64, kind: CapillaryEventKind, branch: &BranchId, node: &NodeId) {
        self.events.push(CapillaryEvent {
            time,
            kind,
            branch: branch.clone(),
            node: node.clone(),
        });
    }

    pub fn snapshot(&self, branches: &[SolverBranch]) -> CapillaryNetworkSnapshot {
        CapillaryNetworkSnapshot {
            channels: self
                .channels
                .iter()
                .map(|cb| {
                    let c = channel(branches, cb.j);
                    (c.fill, c.side, c.status)
                })
                .collect(),
            wet: self.wet.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            events: self.events.len(),
        }
    }

    pub fn restore(&mut self, branches: &mut [SolverBranch], s: &CapillaryNetworkSnapshot) {
        for (k, cb) in self.channels.iter().enumerate() {
            let c = channel_mut(branches, cb.j);
            (c.fill, c.side, c.status) = s.channels[k];
        }
        for (id, w) in &s.wet {
            self.wet.insert(id.clone(), *w);
        }
        self.events.truncate(s.events);
    }

    /// Fill fractions, O(1), for the adaptive error norm.
    pub fn dynamic_state(&self, branches: &[SolverBranch]) -> Vec<f64> {
        self.channels
            .iter()
            .map(|cb| channel(branches, cb.j).fill_fraction())
            .collect()
    }

    /// Current per-channel and per-node state, for result recording.
    pub fn report(&self, branches: &[SolverBranch]) -> CapillarySnapshot {
        let mut out_b = IndexMap::new();
        for cb in &self.channels {
            let c = channel(branches, cb.j);
            out_b.insert(
                cb.id.clone(),
                CapillaryBranchState {
                    fill: c.fill_fraction(),
                    status: c.status,
                    fill_end: match c.side {
                        FillSide::From => Some(ChannelEnd::From),
                        FillSide::To => Some(ChannelEnd::To),
                        FillSide::None => None,
                    },
                },
            );
        }
        let mut nodes = IndexMap::new();
        for (id, w) in &self.wet {
            nodes.insert(id.clone(), NodeWetness { wet: *w });
        }
        CapillarySnapshot {
            branches: out_b,
            nodes,
            events: self.events.clone(),
        }
    }
}

/// Linearised volumetric conductance dQ/dΔP \[m³/(s·Pa)\] of branch j at the
/// solved state: the inverse slope of the same pressure-drop closure the
/// residual uses (dual-number derivative where the component has one, a
/// central difference otherwise), plus the backward-Euler fluid-inertia term
/// of inertial pipes.  Non-positive slopes give 0 — an open circuit.
fn branch_conductance(ctx: &SolverContext, state: &StepState, j: usize, dt: f64, t: f64) -> f64 {
    let b = &ctx.branches[j];
    let mdot = state.mdots[j];
    let up = if mdot >= 0.0 { b.from_idx } else { b.to_idx };
    let rho = state.node_rho[up];
    let mu = state.node_mu[up];
    let dctx = DropContext {
        t: Some(t),
        temperature: Some(state.node_t[up]),
        fluid: Some(&ctx.branch_fluid[j]),
        p_from: Some(state.node_p[b.from_idx]),
        p_to: Some(state.node_p[b.to_idx]),
    };
    let comp = b.component.as_ref();
    let mut slope = if comp.supports_dual() {
        component_pressure_drop(variable(mdot), rho.into(), mu.into(), comp, &dctx)
            .map(|d| d.d)
            .unwrap_or(f64::NAN)
    } else {
        let h = js_max(1e-15, 1e-6 * mdot.abs());
        let f = |m: f64| component_pressure_drop(m, rho, mu, comp, &dctx).unwrap_or(f64::NAN);
        (f(mdot + h) - f(mdot - h)) / (2.0 * h)
    };
    if b.inertia == Some(true)
        && let Some(p) = comp.as_pipe()
        && dt > 0.0
    {
        slope += p.length / (p.area * dt);
    }
    if slope.is_finite() && slope > 0.0 {
        1.0 / (rho * slope)
    } else {
        0.0
    }
}

struct Lu {
    a: Vec<Vec<f64>>,
    piv: Vec<usize>,
}

/// LU with partial pivoting.  No absolute pivot floor: the conductances here
/// are ~1e-18…1e-9 m³/(s·Pa), far below `solve_dense`'s regularisation.
fn lu_factor(m: &[Vec<f64>]) -> Lu {
    let n = m.len();
    let mut a: Vec<Vec<f64>> = m.to_vec();
    let mut piv: Vec<usize> = (0..n).collect();
    for k in 0..n {
        let mut p = k;
        for i in k + 1..n {
            if a[i][k].abs() > a[p][k].abs() {
                p = i;
            }
        }
        if p != k {
            a.swap(k, p);
            piv.swap(k, p);
        }
        let d = a[k][k];
        if d == 0.0 {
            continue;
        }
        for i in k + 1..n {
            a[i][k] /= d;
            let f = a[i][k];
            if f == 0.0 {
                continue;
            }
            for c in k + 1..n {
                a[i][c] -= f * a[k][c];
            }
        }
    }
    Lu { a, piv }
}

fn lu_solve(lu: &Lu, b: &[f64]) -> Vec<f64> {
    let n = lu.a.len();
    let a = &lu.a;
    let mut y: Vec<f64> = lu.piv.iter().map(|&p| b[p]).collect();
    for i in 0..n {
        for c in 0..i {
            y[i] -= a[i][c] * y[c];
        }
    }
    for i in (0..n).rev() {
        for c in i + 1..n {
            y[i] -= a[i][c] * y[c];
        }
        y[i] = if a[i][i] == 0.0 { 0.0 } else { y[i] / a[i][i] };
    }
    y
}
