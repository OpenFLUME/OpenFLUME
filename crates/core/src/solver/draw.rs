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
//! Self-Pressurizing Propellant Tank Dynamics", AIAA 2013-4045, §II.A.
//!
//! The requested phase may be absent.  SINDA/FLUINT's phase suction (User's
//! Manual §4.7.8.1, path `STAT`) applies only while the upstream lump is
//! two-phase; otherwise the path extracts whatever phase the lump holds.
//! The same rule here, in two parts:
//!
//! * Within a step, the drawn enthalpy is min(h, h_f(P)) for a liquid draw
//!   and max(h, h_g(P)) for a vapor draw.  A subcooled node feeds its liquid
//!   and a superheated node its vapor, and the drawn state is continuous at
//!   the saturation line of the requested phase (x = 0 for liquid, x = 1 for
//!   vapor), where the node state and the saturated phase coincide.
//! * At the far saturation line the drawn state jumps: a liquid draw from a
//!   node at x → 1 takes h_f until the last liquid is gone, then h_g.  A
//!   residual with that jump has no root in the step that crosses it (the
//!   end state is drained liquid with vapor outflow, or vapor with liquid
//!   outflow).  The availability of the requested phase is therefore read
//!   from the node's phase at the start of the step and held for the step,
//!   as a lumped integrator does with any state-switched closure: the step
//!   that empties the tank of liquid still draws liquid, ends superheated,
//!   and the next step draws the vapor.  Mass and energy stay exactly
//!   conserved; the lag is one step, the first-order error of backward
//!   Euler itself.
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

/// The phase drawn at each end of every branch for one step, `[from, to]`;
/// empty when no branch draws (every lookup is then `None`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ActiveDraws(Vec<[Option<DrawPhase>; 2]>);

impl ActiveDraws {
    /// The draws of a step from `prev_state` (the state at the start of the
    /// step).  A steady solve (`prev_state` absent) draws nothing.
    pub(crate) fn for_step(ctx: &SolverContext, prev_state: Option<&StepState>) -> Self {
        let Some(prev) = prev_state else {
            return Self::default();
        };
        if ctx
            .branches
            .iter()
            .all(|b| b.draw.from.is_none() && b.draw.to.is_none())
        {
            return Self::default();
        }
        Self(
            (0..ctx.n_branch)
                .map(|j| [step_draw(ctx, prev, j, true), step_draw(ctx, prev, j, false)])
                .collect(),
        )
    }

    /// The phase branch `j` draws from the node it leaves, for flow running
    /// from → to (`forward`) or to → from.
    pub(crate) fn leaving(&self, j: usize, forward: bool) -> Option<DrawPhase> {
        let ends = self.0.get(j)?;
        if forward { ends[0] } else { ends[1] }
    }
}

/// The phase branch `j` draws in a step that starts from `prev`, for flow
/// leaving its from node (`forward`) or its to node.
pub(crate) fn step_draw(
    ctx: &SolverContext,
    prev: &StepState,
    j: usize,
    forward: bool,
) -> Option<DrawPhase> {
    let b = &ctx.branches[j];
    let (end, node) = if forward {
        (DrawEnd::From, b.from_idx)
    } else {
        (DrawEnd::To, b.to_idx)
    };
    b.draw
        .at(end)
        .filter(|&phase| available(phase, prev.phase(node)))
}

/// Whether a node in phase `phase` (at the start of the step) holds the
/// requested phase.
fn available(requested: DrawPhase, phase: Option<FluidPhase>) -> bool {
    match (requested, phase) {
        (DrawPhase::Liquid, Some(FluidPhase::Liquid | FluidPhase::TwoPhase)) => true,
        (DrawPhase::Vapor, Some(FluidPhase::Vapor | FluidPhase::TwoPhase)) => true,
        (_, Some(FluidPhase::Liquid | FluidPhase::Vapor | FluidPhase::Supercritical) | None) => {
            false
        }
    }
}

/// The saturated stream a drawing end carries.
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
    /// Quality of the stream: 0 for saturated liquid, 1 for saturated vapor.
    pub quality: f64,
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
    let (h_s, rho_s, mu_s, quality) = match phase {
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
            quality,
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
        quality,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phase_is_available_only_where_the_node_holds_it() {
        use DrawPhase::{Liquid, Vapor};
        use FluidPhase::{Supercritical, TwoPhase};
        assert!(available(Liquid, Some(FluidPhase::Liquid)));
        assert!(available(Liquid, Some(TwoPhase)));
        assert!(!available(Liquid, Some(FluidPhase::Vapor)));
        assert!(!available(Liquid, Some(Supercritical)));
        assert!(available(Vapor, Some(FluidPhase::Vapor)));
        assert!(available(Vapor, Some(TwoPhase)));
        assert!(!available(Vapor, Some(FluidPhase::Liquid)));
        assert!(!available(Vapor, None));
    }
}
