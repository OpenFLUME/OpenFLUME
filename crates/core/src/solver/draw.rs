//! Phase-selective outflow (`Branch::draw`).
//!
//! A lumped two-phase node is a homogeneous mixture: by default every branch
//! that leaves it carries the node's own (P, h).  A tank whose liquid has
//! settled feeds its bottom outlet saturated liquid and its top vent
//! saturated vapor instead.  A drawing end carries the named saturated phase
//! at the node pressure, h_f(P) or h_g(P) with ρ, T and μ of that phase, and
//! the node's energy balance is charged with that stream's enthalpy, so
//! mass and energy close exactly at every iterate.  The node's own state
//! stays the equilibrium mixture: the equilibrium tank model of Zimmerman,
//! Waxman, Cantwell & Zilliac, "Review and Evaluation of Models for
//! Self-Pressurizing Propellant Tank Dynamics", AIAA 2013-4045,
//! doi:10.2514/6.2013-4045.
//!
//! # When the requested phase is absent
//!
//! SINDA/FLUINT's phase suction (User's Manual §4.7.8.1, path `STAT`) applies
//! only while the upstream lump is two-phase; otherwise the path extracts
//! whatever the lump holds.  The same rule here, in three parts.
//!
//! * **Near saturation line.**  Within a step the drawn enthalpy is
//!   min(h, h_f(P)) for a liquid draw and max(h, h_g(P)) for a vapor draw.
//!   A subcooled node feeds its liquid and a superheated node its vapor, and
//!   the drawn state is continuous where the node state and the saturated
//!   phase coincide (x = 0 for liquid, x = 1 for vapor).
//! * **Far saturation line.**  A liquid draw from a node at x → 1 takes h_f
//!   while liquid is left and the node state once it is gone, a jump from
//!   h_f to h_g.  A residual with that jump has no root in the step that
//!   empties the node: drawing liquid overdraws it and leaves superheated
//!   vapor, drawing the node state leaves liquid.  The true end state sits
//!   on x = 1 with a drawn stream in between, a sliding mode that a single
//!   valued closure cannot express.  The draw therefore takes the inventory
//!   of the requested phase at the start of the step, m_s = (1 − x)·m for
//!   liquid or x·m for vapor (all of m for a subcooled or superheated
//!   node), as the most it can deliver in the step.  When the drawing ends
//!   of a node would take more, Σ ṁ·dt > m_s, each delivers the fraction
//!   f = m_s/(Σ ṁ·dt) of its flow as the saturated phase and the rest as the
//!   node mixture.  Below the inventory (every step but the one that empties
//!   the node) f = 1 and the end carries the pure phase.  The rule conserves
//!   the phase inventory the step starts with and is continuous in ṁ, P and
//!   h; flashing or condensation within the step is not counted, so the
//!   phase the step creates is available from the next step on.
//! * **No inventory.**  A node that starts the step without the phase
//!   (vapor or supercritical for a liquid draw, liquid or supercritical for
//!   a vapor draw) feeds its own state.
//!
//! At and above the critical pressure there are no phases to separate and
//! the end carries the node state.  A steady solve stores nothing, so the
//! fluid that leaves a steady node is the fluid that enters it; draws apply
//! to transient steps only.
//!
//! Fluid entering a node through a drawing end carries the state of the
//! node it comes from: the draw names what the end takes from its own node.

use crate::fluids::{FluidModel, FluidModelExt, FluidPhase, FluidResult};
use crate::scalar::Scalar;
use crate::schema::{DrawEnd, DrawPhase};

use super::types::{SolverContext, StepState};

/// The draws of one transient step: the phase drawn at each end of every
/// branch, `[from, to]`, and the inventory of each phase in every node at
/// the start of the step.  Empty in a steady solve or when no branch draws
/// (every lookup is then `None`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ActiveDraws {
    ends: Vec<[Option<DrawPhase>; 2]>,
    /// Liquid and vapor mass of each node at the start of the step \[kg\].
    inventory: Vec<[f64; 2]>,
    /// Step length \[s\].
    dt: f64,
}

impl ActiveDraws {
    /// The draws of a step of length `dt` from `prev`, the state at its
    /// start.  A steady solve (`prev` absent) draws nothing.
    pub(crate) fn for_step(ctx: &SolverContext, prev: Option<&StepState>, dt: Option<f64>) -> Self {
        let (Some(prev), Some(dt)) = (prev, dt) else {
            return Self::default();
        };
        if ctx
            .branches
            .iter()
            .all(|b| b.draw.from.is_none() && b.draw.to.is_none())
        {
            return Self::default();
        }
        let inventory: Vec<[f64; 2]> = (0..ctx.nodes.len())
            .map(|node| phase_inventory(ctx, prev, node))
            .collect();
        let ends = ctx
            .branches
            .iter()
            .map(|b| {
                let at = |end: DrawEnd, node: usize| {
                    b.draw
                        .at(end)
                        .filter(|&phase| inventory[node][slot(phase)] > 0.0)
                };
                [at(DrawEnd::From, b.from_idx), at(DrawEnd::To, b.to_idx)]
            })
            .collect();
        Self {
            ends,
            inventory,
            dt,
        }
    }

    /// The phase branch `j` draws from the node it leaves, for flow running
    /// from → to (`forward`) or to → from.
    pub(crate) fn leaving(&self, j: usize, forward: bool) -> Option<DrawPhase> {
        let ends = self.ends.get(j)?;
        if forward { ends[0] } else { ends[1] }
    }

    /// The fraction of the drawn flow node `node` can deliver as `phase`
    /// in this step at the branch flows `mdots` \[kg/s\]: 1 while the drawing
    /// ends together take no more than the step-start inventory, m_s/(Σṁ·dt)
    /// beyond it.  `None` when the inventory covers the draw.
    pub(crate) fn shortfall<S: Scalar>(
        &self,
        ctx: &SolverContext,
        node: usize,
        phase: DrawPhase,
        mdot: impl Fn(usize) -> S,
    ) -> Option<S> {
        let mut demand = S::constant(0.0);
        for &k in &ctx.incident_branches[node] {
            let b = &ctx.branches[k];
            let m = mdot(k);
            let leaving = if b.from_idx == node && m.value() > 0.0 {
                Some(m)
            } else if b.to_idx == node && m.value() < 0.0 {
                Some(-m)
            } else {
                None
            };
            if let Some(out) = leaving
                && self.leaving(k, m.value() > 0.0) == Some(phase)
            {
                demand += out;
            }
        }
        let inventory = self.inventory[node][slot(phase)];
        let drawn = demand * self.dt;
        (drawn.value() > inventory).then(|| drawn.rdiv(inventory))
    }
}

fn slot(phase: DrawPhase) -> usize {
    match phase {
        DrawPhase::Liquid => 0,
        DrawPhase::Vapor => 1,
    }
}

/// Liquid and vapor mass of `node` in `state` \[kg\]: the node mass split by
/// its quality, all of it in the phase a single-phase node holds, none in a
/// supercritical node.
fn phase_inventory(ctx: &SolverContext, state: &StepState, node: usize) -> [f64; 2] {
    let n = &ctx.nodes[node];
    let volume = match (&ctx.volume_laws[node], n.gas_cushion) {
        (Some(law), _) => law.volume_of_state(state, node),
        (None, Some((vg0, poly))) => {
            let p0 = n.pressure.unwrap_or(state.node_p[node]);
            let c = p0 * crate::js_compat::js_pow(vg0, poly);
            n.volume - crate::js_compat::js_pow(c / state.node_p[node], 1.0 / poly)
        }
        (None, None) => n.volume,
    };
    let m = state.node_rho[node] * volume;
    match state.phase(node) {
        Some(FluidPhase::Liquid) => [m, 0.0],
        Some(FluidPhase::Vapor) => [0.0, m],
        Some(FluidPhase::TwoPhase) => {
            let x = state.quality(node).unwrap_or(f64::NAN);
            [(1.0 - x) * m, x * m]
        }
        Some(FluidPhase::Supercritical) | None => [0.0, 0.0],
    }
}

/// The stream a drawing end carries.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DrawnState<S> {
    /// Specific enthalpy \[J/kg\].
    pub h: S,
    /// Density \[kg/m³\].
    pub rho: S,
    /// Temperature \[K\].
    pub t: S,
    /// Dynamic viscosity \[Pa·s\], frozen on the dual path as in
    /// [`FluidModel::state_ph_dual`].
    pub mu: S,
    /// The fraction of the stream that is the saturated phase, 1 unless the
    /// step-start inventory runs short.
    pub fraction: f64,
    /// The saturated phase's quality: 0 for liquid, 1 for vapor.
    pub phase_quality: f64,
}

impl<S: Scalar> DrawnState<S> {
    /// The stream when only the fraction `f` of it is the saturated phase
    /// and the rest is the node state `node`: mass-weighted enthalpy and
    /// viscosity, volume-weighted density.
    pub(crate) fn limited(self, f: S, node: DrawnState<S>) -> Self {
        DrawnState {
            h: node.h + (self.h - node.h) * f,
            rho: (f / self.rho + f.rsub(1.0) / node.rho).recip(),
            t: node.t + (self.t - node.t) * f,
            mu: node.mu + (self.mu - node.mu) * f,
            fraction: f.value(),
            phase_quality: self.phase_quality,
        }
    }
}

/// The saturated `phase` at pressure `p`, when it differs from the node
/// state `(p, h)`: `None` when the node itself is subcooled (liquid draw) or
/// superheated (vapor draw), or at and above the critical pressure, where
/// the end carries the node state.  On the dual path the values carry the
/// saturation-curve slopes along `p`.
pub(crate) fn saturated_draw<S: Scalar>(
    fluid: &dyn FluidModel,
    phase: DrawPhase,
    p: S,
    h: S,
) -> FluidResult<Option<DrawnState<S>>> {
    let pv = p.value();
    if !(pv < fluid.critical_pressure()) {
        return Ok(None);
    }
    let sat = fluid.saturation(pv)?;
    let (h_s, rho_s, mu_s, phase_quality) = match phase {
        DrawPhase::Liquid => (sat.hf, sat.rhof, sat.muf, 0.0),
        DrawPhase::Vapor => (sat.hg, sat.rhog, sat.mug, 1.0),
    };
    let saturated = match phase {
        DrawPhase::Liquid => h.value() > h_s,
        DrawPhase::Vapor => h.value() < h_s,
    };
    if !saturated {
        return Ok(None);
    }
    if !S::HAS_DERIVATIVE {
        return Ok(Some(DrawnState {
            h: S::constant(h_s),
            rho: S::constant(rho_s),
            t: S::constant(sat.tsat),
            mu: S::constant(mu_s),
            fraction: 1.0,
            phase_quality,
        }));
    }
    let d = fluid.saturation_derivatives(pv)?;
    let (dh, drho) = match phase {
        DrawPhase::Liquid => (d.dhf, d.drhof),
        DrawPhase::Vapor => (d.dhg, d.drhog),
    };
    let dp = p - pv;
    Ok(Some(DrawnState {
        h: S::constant(h_s) + dp * dh,
        rho: S::constant(rho_s) + dp * drho,
        t: S::constant(sat.tsat) + dp * d.dtsat,
        mu: S::constant(mu_s),
        fraction: 1.0,
        phase_quality,
    }))
}
