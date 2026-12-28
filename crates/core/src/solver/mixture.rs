//! Solver support of `realMixture` nodes: the admissible set of the
//! mass-fraction unknowns and the flow direction a mixture may take.
//!
//! An internal mixture node of N components carries Y_1 … Y_{N−1} as Newton
//! unknowns (`dof_map`); Y_N = 1 − Σ Y_k is implied, so Σ Y = 1 holds by
//! construction.  A component the network cannot hold
//! ([`present_components`]) has no unknown and is 0 exactly; the others
//! take its place in that order.  The property layer (`fluids::real_mixture`) refuses a
//! negative fraction, so a Newton trial is projected back onto the simplex
//! before it is evaluated.

use indexmap::IndexMap;

use super::dof_map::DofMap;
use super::types::{SolverContext, SolverError, SolverResult, StepState};
use crate::fluids::{FluidPhase, MixtureState, PHState};

/// A mixture node's `(P, h, Y)` state as the rows and the published state
/// read it.
#[derive(Debug, Clone)]
pub struct MixturePh {
    pub st: MixtureState,
    /// Viscosity \[Pa·s\], 0 when a present component has none.
    pub mu: f64,
}

impl MixturePh {
    /// The state as a [`PHState`], reported as the composition adapter
    /// reports it: a two-phase state has its gas-phase mass fraction as its
    /// quality and no c_p ([`MixtureState::quality`],
    /// [`MixtureState::published_cp`]).
    pub fn ph_state(&self) -> PHState {
        PHState {
            t: self.st.t,
            rho: self.st.rho,
            quality: self.st.quality(),
            mu: self.mu,
            k: None,
            cp: self.st.published_cp(),
            phase: self.st.phase(),
        }
    }

    pub fn phase(&self) -> FluidPhase {
        self.st.phase()
    }
}

/// First relative rise of a clamped trial pressure above the components'
/// pressure floor ([`mixture_state_ph`]), and the largest: a factor of two
/// above the floor.
const CLAMP_FIRST_RISE: f64 = 1e-6;
const CLAMP_MAX_RISE: f64 = 1.0;

/// The `(P, h, Y)` state of mixture node `node` (entry `m` of
/// `ctx.mixtures`).  The flash is seeded from the node's (ρ, T) in `seed`,
/// the state the solve is iterating on: deterministic, and never a cache
/// shared between nodes.  The result agrees with an unseeded flash to the
/// flash tolerance, and an evaluation and the publication of the same
/// `(P, h, Y)` from the same state are bit-identical.  Viscosity by Wilke's
/// rule at the converged state (`DaltonMixture::transport`); a present
/// component without a viscosity model gives μ = 0, as a pure node of it
/// does.
pub fn mixture_state_ph(
    ctx: &SolverContext,
    seed: &StepState,
    node: usize,
    m: usize,
    p: f64,
    h: f64,
    y: &[f64],
) -> SolverResult<MixturePh> {
    let mix = &ctx.mixtures[m].mixture;
    let (rho0, t0) = (seed.node_rho[node], seed.node_t[node]);
    let guess =
        (rho0.is_finite() && rho0 > 0.0 && t0.is_finite() && t0 > 0.0).then_some((rho0, t0));
    // A Newton trial below the components' range is evaluated on its lower
    // pressure bound, as `safe_state_ph` clamps a pure real fluid's into its
    // validity box.  The other components' partial pressures can put the
    // condensable below its triple point there; the trial is then evaluated
    // at the lowest pressure above the bound, in steps that double from
    // 1e-6 of it, at which the state exists.
    let floor = mix.pressure_floor(y);
    let st = if p < floor {
        let mut st = mix.state_ph(floor, h, y, guess, false);
        let mut rise = CLAMP_FIRST_RISE;
        while st.is_err() && rise <= CLAMP_MAX_RISE {
            st = mix.state_ph(floor * (1.0 + rise), h, y, guess, false);
            rise *= 2.0;
        }
        st?
    } else {
        mix.state_ph(p, h, y, guess, false)?
    };
    let with_transport = mix.state_rho_t(st.rho, st.t, y, true)?;
    let mu = mix.transport(&with_transport).mu.unwrap_or(0.0);
    Ok(MixturePh { st, mu })
}

/// Whether mixture node `node` at its published `(ρ, T, Y)` in `state` is
/// two-phase ([`MixtureState::is_two_phase`]): the mixture counterpart of a
/// pure node's quality in (0, 1), read from the same published state.
/// False for a pure node and for a state that cannot be evaluated.
pub fn mixture_in_dome(ctx: &SolverContext, state: &StepState, node: usize) -> bool {
    let (Some(mix), Some(y)) = (ctx.mixture_of(node), ctx.mixture_y(state, node)) else {
        return false;
    };
    mix.mixture
        .state_rho_t(state.node_rho[node], state.node_t[node], &y, false)
        .is_ok_and(|st| st.is_two_phase())
}

/// The implied last fraction Y_N = 1 − Σ Y_k of the free fractions,
/// subtracted in column order: the operation order of the kernel's
/// composition (`kernel::NewtonKernel::mixture_compositions`), so a
/// published and an evaluated composition are the same doubles.
pub fn implied_last(free: &[f64]) -> f64 {
    let mut last = 1.0;
    for v in free {
        last -= *v;
    }
    last
}

/// Euclidean projection of `y` onto the probability simplex
/// {y : y_k ≥ 0, Σ y_k = 1}, in place: y_k ← max(y_k − θ, 0) with the θ
/// that restores the sum, found from the sorted values (Held, Wolfe &
/// Crowder, Math. Programming 6:62–88, 1974; the sort form is Duchi et al.,
/// ICML 2008, Fig. 1).  The projection is the nearest admissible
/// composition to the trial, so a step that leaves the simplex in one
/// component keeps its direction in the others; for N = 2 it is the clamp
/// of Y_1 to \[0, 1\].
pub fn project_to_simplex(y: &mut [f64]) {
    let mut u: Vec<f64> = y.to_vec();
    u.sort_by(|a, b| b.total_cmp(a));
    let mut cum = 0.0;
    let mut theta = 0.0;
    for (j, &v) in u.iter().enumerate() {
        cum += v;
        let t = (cum - 1.0) / (j + 1) as f64;
        if v - t > 0.0 {
            theta = t;
        }
    }
    for v in y.iter_mut() {
        let shifted = *v - theta;
        *v = if shifted > 0.0 { shifted } else { 0.0 };
    }
}

/// Project the free mass fractions `free` = Y_1 … Y_{N−1} of one node onto
/// the simplex when the trial left it (a fraction below 0 or the implied
/// Y_N below 0), and leave an admissible trial untouched.  Y_N is implied
/// ([`implied_last`]), so the rounding of the projected sum is guarded: a
/// negative remainder is taken from the largest free fraction, lowered
/// further by single ulps until Y_N is not negative.
///
/// A free fraction below the unit round-off of ΣY = 1 ([`f64::EPSILON`]) is
/// set to 0: the species rows do not resolve it, and a linear solve leaves
/// such residue (1e-24 to 1e-18) at a node no stream of a present component
/// reaches.  A component the network cannot hold has no column at all
/// ([`present_components`]), since its residue can exceed the guard.  A
/// present component is a phase of its own to the property layer, so the
/// residue would read a pure liquid as a trace-gas two-phase state.
pub fn project_free_fractions(free: &mut [f64]) {
    for v in free.iter_mut() {
        if *v > 0.0 && *v < f64::EPSILON {
            *v = 0.0;
        }
    }
    let last = implied_last(free);
    if free.iter().all(|&v| v >= 0.0) && last >= 0.0 {
        return;
    }
    let mut full: Vec<f64> = free.to_vec();
    full.push(last);
    project_to_simplex(&mut full);
    free.copy_from_slice(&full[..free.len()]);
    let rem = implied_last(free);
    if rem < 0.0
        && let Some(k) = (0..free.len()).max_by(|&a, &b| free[a].total_cmp(&free[b]))
    {
        free[k] += rem;
        // The subtraction can leave Y_N one rounding below 0.
        while implied_last(free) < 0.0 && free[k] > 0.0 {
            free[k] = free[k].next_down();
        }
    }
}

/// The components of mixture `m` that the network can hold, in component
/// order.  A component is present when a node of the mixture holds it in
/// its initial composition (boundary or internal), a node of the pure
/// component fluid shares a branch with a node of the mixture, or the
/// mixture is the ullage of a tank whose surface exchanges it (the vapor
/// and the gas).  The species rows have no other source: a branch carries
/// its upstream node's fraction, and storage the node's previous one.  An
/// absent component's row is therefore solved by Y = 0 at every node and
/// every step, exactly, so it carries no column and no row (`DofMap`).
/// The solved Y of such a component would hold the linear solve's rounding
/// instead, and the property layer reads any positive fraction as a phase
/// of its own.  A mixture whose nodes hold nothing keeps every component.
pub fn present_components(ctx: &SolverContext, m: usize) -> Vec<usize> {
    let n = ctx.mixtures[m].components.len();
    let mut held = vec![false; n];
    for (node, y0) in ctx.mixture_y0.iter().enumerate() {
        if ctx.node_mixture[node] != Some(m) {
            continue;
        }
        for (k, &v) in y0.iter().flatten().enumerate() {
            held[k] |= v != 0.0;
        }
    }
    for b in &ctx.branches {
        for (end, other) in [(b.from_idx, b.to_idx), (b.to_idx, b.from_idx)] {
            if ctx.node_mixture[end] == Some(m)
                && let Some(c) = ctx.component_in(m, other)
            {
                held[c] = true;
            }
        }
    }
    for gas in ctx.tanks.iter().filter_map(|t| t.gas.as_ref()) {
        if gas.mixture == m {
            held[gas.vapor] = true;
            held[gas.gas] = true;
        }
    }
    let present: Vec<usize> = (0..n).filter(|&k| held[k]).collect();
    if present.is_empty() {
        (0..n).collect()
    } else {
        present
    }
}

/// Fail when a published state sends a mixture into an internal node of a
/// pure component fluid ([`SolverError::MixtureIntoPureNode`]): that node
/// has no composition unknowns, so the species the mixture carries in would
/// leave every balance.  Any flow in that direction counts.  A boundary of
/// the component absorbs the flow as a sink and is allowed.
///
/// A tank with a gas in its ullage whose liquid rests on its lower fill
/// limit and ingests ullage gas fails the same way
/// ([`SolverError::TankIngestsMixture`]).
pub fn check_mixture_outflows(ctx: &SolverContext, state: &StepState) -> SolverResult<()> {
    if ctx.mixtures.is_empty() {
        return Ok(());
    }
    for (k, tank) in ctx.tanks.iter().enumerate() {
        // Off the limit the ingestion row holds the flow at zero to within
        // the step's tolerance, which leaves rounding-level flows of either
        // sign.
        let ingested = state.tank_flows[k][2];
        let on_limit = tank.contact(&ctx.interfaces[tank.iface], state.iface_x[tank.iface])
            == super::interfaces::StopContact::Min;
        if let Some(gas) = &tank.gas
            && on_limit
            && ingested > 0.0
        {
            return Err(SolverError::TankIngestsMixture {
                tank: tank.id.clone(),
                gas: ctx.mixtures[gas.mixture].components[gas.gas].clone(),
                mdot: ingested,
            });
        }
    }
    for (j, b) in ctx.branches.iter().enumerate() {
        let mdot = state.mdots[j];
        let (src, dst) = if mdot > 0.0 {
            (b.from_idx, b.to_idx)
        } else if mdot < 0.0 {
            (b.to_idx, b.from_idx)
        } else {
            continue;
        };
        if ctx.node_mixture[src].is_some()
            && ctx.node_mixture[dst].is_none()
            && ctx.nodes[dst].internal.is_some()
        {
            let key = &ctx.node_fluid_key[dst];
            return Err(SolverError::MixtureIntoPureNode {
                branch: b.id.clone(),
                from: ctx.nodes[src].id.clone(),
                node: ctx.nodes[dst].id.clone(),
                fluid: if key.is_empty() {
                    "default".to_string()
                } else {
                    key.clone()
                },
                mdot: mdot.abs(),
            });
        }
    }
    Ok(())
}

/// Warm start: the mass-fraction entries of the unknown vector from the
/// compositions of `state`, the free fractions of the present components
/// ([`super::types::SolverMixture::present`]).
pub fn fill_mass_fractions(ctx: &SolverContext, state: &StepState, dof: &DofMap, x: &mut [f64]) {
    for &node in &dof.mixture_nodes {
        let (c0, n) = dof.y_cols(node).expect("mixture node");
        let (Some(mix), Some(y)) = (ctx.mixture_of(node), ctx.mixture_y(state, node)) else {
            continue;
        };
        for (k, &c) in mix.present[..n].iter().enumerate() {
            x[c0 + k] = y[c];
        }
    }
}

/// Publish the mass fractions of the unknown vector `x` into `state`: the
/// free fractions as solved, the implied last present component
/// 1 − Σ Y_k ([`implied_last`]) and 0 for an absent one
/// ([`super::types::SolverMixture::compose`]).
pub fn publish_mass_fractions(ctx: &SolverContext, state: &mut StepState, dof: &DofMap, x: &[f64]) {
    for &node in &dof.mixture_nodes {
        let (c0, n) = dof.y_cols(node).expect("mixture node");
        let m = ctx.node_mixture[node].expect("mixture node");
        let y = ctx.mixtures[m].compose(&x[c0..c0 + n]);
        state.node_y[node] = Some(ctx.mixture_record(m, &y));
    }
}

/// The composition results of one mixture node, by component key.
#[derive(Debug, Clone, PartialEq)]
pub struct CompositionReport {
    pub mass_fractions: IndexMap<String, f64>,
    pub mole_fractions: IndexMap<String, f64>,
    /// \[Pa\]
    pub partial_pressures: IndexMap<String, f64>,
    pub condensate_fractions: IndexMap<String, f64>,
}

/// The liquid share of a component's mass: 1 − q inside its dome, 1 for a
/// component that is liquid at its partial density, 0 for a vapor or
/// supercritical one and for an absent one.
fn condensate_fraction(c: &Option<crate::fluids::ComponentState>) -> f64 {
    match c {
        Some(c) => match (c.quality, c.phase) {
            (Some(q), _) => 1.0 - q,
            (None, FluidPhase::Liquid) => 1.0,
            (None, _) => 0.0,
        },
        None => 0.0,
    }
}

/// The composition results of mixture node `node` at its published state
/// (ρ, T, Y); `None` for a node of a pure fluid.  When the state cannot be
/// evaluated the mole fractions, partial pressures and condensate fractions
/// are NaN, as other failed reporting properties are.
pub fn composition_report(
    ctx: &SolverContext,
    state: &StepState,
    node: usize,
) -> Option<CompositionReport> {
    let mix = ctx.mixture_of(node)?;
    let y = ctx.mixture_y(state, node)?;
    let st = mix
        .mixture
        .state_rho_t(state.node_rho[node], state.node_t[node], &y, false)
        .ok();
    let keyed = |vals: Vec<f64>| -> IndexMap<String, f64> {
        mix.components.iter().cloned().zip(vals).collect()
    };
    let n = y.len();
    let nan = || vec![f64::NAN; n];
    Some(CompositionReport {
        mass_fractions: keyed(y),
        mole_fractions: keyed(st.as_ref().map_or_else(nan, |s| s.mole_fractions.clone())),
        partial_pressures: keyed(
            st.as_ref()
                .map_or_else(nan, MixtureState::partial_pressures),
        ),
        condensate_fractions: keyed(st.as_ref().map_or_else(nan, |s| {
            s.components.iter().map(condensate_fraction).collect()
        })),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(y: &[f64]) -> f64 {
        y.iter().sum()
    }

    #[test]
    fn the_simplex_projection_is_the_nearest_admissible_composition() {
        // Reference: the projection of (0.6, 0.6, −0.4) onto the simplex is
        // (0.5, 0.5, 0) (θ = 0.1 from Held, Wolfe & Crowder's rule), exact in
        // binary to 1 ulp.
        let mut y = [0.6, 0.6, -0.4];
        project_to_simplex(&mut y);
        assert!(
            (y[0] - 0.5).abs() <= 1e-16 && (y[1] - 0.5).abs() <= 1e-16,
            "{y:?}"
        );
        assert_eq!(y[2], 0.0);
        // An admissible point is its own projection (to rounding of θ = 0).
        let mut z = [0.2, 0.3, 0.5];
        project_to_simplex(&mut z);
        assert_eq!(z, [0.2, 0.3, 0.5]);
        // N = 2 is the clamp of Y_1 to [0, 1].
        let mut w = [1.2, -0.2];
        project_to_simplex(&mut w);
        assert_eq!(w, [1.0, 0.0]);
    }

    #[test]
    fn projected_free_fractions_leave_the_implied_last_fraction_admissible() {
        // A trial just below 0 (the case the property layer refuses).
        let mut free = [-1e-18];
        project_free_fractions(&mut free);
        assert_eq!(free, [0.0]);
        assert_eq!(implied_last(&free), 1.0);
        // The implied Y_N below 0: Σ free > 1.
        let mut free = [0.7, 0.4];
        project_free_fractions(&mut free);
        assert!(free.iter().all(|&v| v >= 0.0), "{free:?}");
        assert!(implied_last(&free) >= 0.0, "{free:?}");
        assert!((sum(&free) - 1.0).abs() <= 2.0 * f64::EPSILON, "{free:?}");
        // Reference: the projection of (0.7, 0.4, −0.1) is (0.65, 0.35, 0).
        assert!((free[0] - 0.65).abs() <= 1e-15 && (free[1] - 0.35).abs() <= 1e-15);
        // Many fractions whose rounded sum overshoots 1.
        let mut free = [0.1; 10];
        free[3] = 0.1 + 1e-12;
        project_free_fractions(&mut free);
        assert!(
            free.iter().all(|&v| v >= 0.0) && implied_last(&free) >= 0.0,
            "{free:?}"
        );
        // Residue below the round-off of the sum is no component.
        let mut free = [3e-20, 0.5];
        project_free_fractions(&mut free);
        assert_eq!(free, [0.0, 0.5]);
        // An admissible trial is untouched, bit for bit.
        let mut free = [0.25, 0.5];
        project_free_fractions(&mut free);
        assert_eq!(free, [0.25, 0.5]);
    }
}
