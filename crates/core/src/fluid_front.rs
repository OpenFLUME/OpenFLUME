//! fluid_front — transported cryogenic-front / liquid-availability state
//! (fluid-side), gating the TT-WF dry-side heat exchange.
//!
//! ```text
//!
//! ============================================================================
//! WHAT THIS IS (model semantics)
//! ============================================================================
//! The pre-cooling ablation evidence (docs/fluid-front-transport.md)
//! measured that the shared early downstream pre-cooling defect at NBS-9264
//! fig02 is carried by an ADVECTED cold single-phase-vapor enthalpy tail, and
//! that the only ablations repairing the trace morphology are gates keyed on a
//! CONSERVATION-SPEED transport signal (C2 plug-flow displacement bound:
//! run RMSE 83.65 → 41.15 K, knees matched), while local gates keyed on
//! equilibrium quality / χ_l (C4b) or the wall latch / fWet (C3, A1/A2a) fail
//! or are degenerate.  This module implements the smallest general model of
//! that finding: a transported scalar
//!
//!     a_i ∈ [0,1]   — cryogenic front fraction of fluid node i
//!
//! the fraction of the node's fluid inventory that is ADVECTED
//! cryogenic-inlet fluid (fluid that entered through a flagged cryogenic
//! inlet boundary since t = 0).  It is deliberately NOT:
//!   - the equilibrium quality x_e(h) or the TT-WF liquid availability
//!     χ_l(h) (those are functions of the local enthalpy — the enthalpy tail
//!     is exactly the wrong signal, C4b);
//!   - the wall wetted fraction fWet / rewet latch (wall-side markers driven
//!     by wall cooling — the C3 wrong-signal control);
//!   - a vapor temperature.
//! a carries only the information "displaced cryogenic inlet fluid has
//! arrived here", advanced by the ACCEPTED mass fluxes alone.
//!
//! ============================================================================
//! TRANSPORT EQUATION (conservative, upwind, backward Euler)
//! ============================================================================
//! Per internal node i with (mixture) mass m_i = ρ_i·V_i:
//!
//!     d(m_i a_i)/dt = Σ_in mdot·a_up − Σ_out mdot·a_i
//!
//! discretized fully implicitly (backward Euler) with donor-cell upwinding on
//! the ACCEPTED end-of-step state:
//!
//!     (m_i^{n+1} a_i^{n+1} − m_i^n a_i^n)/dt
//!       = Σ_j∈in(i)  mdot_j^{n+1}·a_up(j)^{n+1}      (a_up = upwind node's a,
//!       − Σ_j∈out(i) |mdot_j^{n+1}|·a_i^{n+1}          or the boundary value)
//!
//! The unknowns a^{n+1} satisfy a linear M-matrix system (assembly below) that
//! is solved directly (dense Gaussian elimination with partial pivoting).
//! Properties (proofs in docs/fluid-front-transport.md):
//!   - CONSERVATION: summing the nodal equations telescopes internal fluxes
//!     exactly, so total tracer mass changes only through boundary in/outflow
//!     — including under flow reversal (upwinding follows the mdot sign).
//!   - BOUNDEDNESS: 0 ≤ a^n, a_bnd ≤ 1 ⇒ 0 ≤ a^{n+1} ≤ 1 in exact arithmetic
//!     whenever the nodal mass balance Σ_in − Σ_out = (m^{n+1} − m^n)/dt
//!     holds — i.e. at a CONVERGED accepted step of the solver.  No
//!     calibration-speed or smoothing knob exists anywhere: the front moves
//!     at the mass-conservation speed of the accepted flow, and the only
//!     numerical diffusion is the donor-cell/upwind + backward-Euler
//!     truncation of the DISCRETIZATION (first-order Godunov-type smearing
//!     over one cell per step — a fixed, documented discretization choice,
//!     not a tunable parameter).
//!   - A post-solve guard clamps roundoff-class excursions (|δ| ≤ 1e−12) and
//!     COUNTS any larger correction (diagnostics: bounds_clamp_count) — a
//!     non-conservative event that must be 0 in every nominal run.
//!
//! ============================================================================
//! LIFECYCLE (mirrors the TT-WF fWet/latch discipline exactly)
//! ============================================================================
//! The state lives in `SolverContext::fluid_front` (NOT in StepState) and is
//! mutated ONLY by `update_fluid_front_states` (solver), which `transient`
//! calls together with `update_conductor_latches`:
//!   - dt omitted  ⇒ t = 0 initialization: a_i = 0 (warm-filled line), and
//!     the previous-accepted node masses m_i^n are seeded from the IC;
//!   - dt = accepted step size ⇒ ONE conservative commit at the accepted
//!     state (mdots, densities) per accepted step.
//! Newton/outer iterations, adaptive step-doubling trials, rejected steps,
//! and aborted runs never touch the state: trial solves only READ the frozen
//! accepted a (through the gate below), and their proposals die with the
//! discarded evaluation results.  Adaptive trials therefore need no cloning
//! of a — the commit point is after acceptance only.
//!
//! ============================================================================
//! THE HEAT-EXCHANGE GATE (TT-WF dry side only)
//! ============================================================================
//! For ttWf conductors with correlation.fluidFront: true, the DRY-side
//! film/SP flux of the area average is multiplied by the smooth gate
//!
//!     g(a) = smoothstep(a) = a²(3 − 2a)      (C1 on [0,1], g(0)=0, g(1)=1,
//!                                              zero slope at both ends)
//!
//!     q_bar' = (1 − fWet)·g(a)·q_Dry + fWet·q_Wet
//!
//! evaluated at the conductor's fluid node's ACCEPTED a (frozen mid-step).
//! The wet side (DB/NB/TB), the node's enthalpy/quality, and the TT-WF
//! front-evolution machinery are NOT touched: this is a closure for the
//! UNRESOLVED relation between the cold-vapor/front state and wall exchange
//! (the real gas column ahead of the front does not thermalize the wall —
//! see the diagnosis doc §1), not a change to the fluid's energy budget
//! structure: gating q changes WHAT energy is exchanged, and a carries the
//! arrival information.  A fully wetted conductor (fWet = 1) is unaffected.
//! A closed gate (g = 0 exactly, i.e. a = 0) returns h = 0 BEFORE the
//! fallback-h floor and under-relaxation — "closed" means zero heat
//! exchange, not ~5 W/m²K of floor leakage.  The gate has NO fitted
//! threshold: smoothstep's bounds are [0,1] by definition.
//!
//! Phase boundary: NO NBS fitting/tuning/evaluation is performed with this
//! state yet (docs/fluid-front-transport.md).
//! ```
use indexmap::IndexMap;

use crate::js_compat::{js_max, js_min, js_number_to_string};

// ---------------------------------------------------------------------------
// Gate
// ---------------------------------------------------------------------------

/// Roundoff guard for the post-solve bounds check (see module header).
pub const FLUID_FRONT_BOUNDS_TOL: f64 = 1e-12;

/// The dry-side gate g(a) = a²(3 − 2a) — the C1 smoothstep on \[0,1\]:
/// g(0) = 0 (no cryogenic inventory ⇒ no dry-side wall exchange), g(1) = 1
/// (full D-H dry-side map), zero slope at both ends (no kink into the h-map
/// as the front opens/closes the gate). The input is clamped defensively;
/// the state itself is bounded by construction (module header).
pub fn fluid_front_gate(a: f64) -> f64 {
    let x = js_min(1.0, js_max(0.0, a));
    x * x * (3.0 - 2.0 * x)
}

// ---------------------------------------------------------------------------
// Shared accepted-step state (owned by SolverContext; see module header)
// ---------------------------------------------------------------------------

/// Accepted-step fluid-front state. `a` and `prev_mass` are mutated ONLY by
/// `update_fluid_front_states` at step boundaries; everything else is
/// immutable per solve (config geometry).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FluidFrontSharedState {
    /// Accepted cryogenic front fraction a_i ∈ \[0,1\] per internal node id.
    pub a: IndexMap<String, f64>,
    /// Boundary input value a_bnd ∈ \[0,1\] per boundary node id (from the
    /// node's `fluidFrontInlet` config field; absent ⇒ 0). Used ONLY as the
    /// upwind value of flow ENTERING the domain — an outflow through the
    /// boundary carries the internal node's a (pure upwind, reversal-safe).
    pub boundary: IndexMap<String, f64>,
    /// Ordered internal node ids (the transport unknowns).
    pub node_ids: Vec<String>,
    /// Node fluid mass m_i = ρ_i·V_i \[kg\] at the PREVIOUS accepted state
    /// (the a^n storage partner of the BE update). Seeded from the IC at
    /// t = 0 and re-recorded at every accepted-step commit.
    pub prev_mass: IndexMap<String, f64>,
}

// ---------------------------------------------------------------------------
// Conservative upwind backward-Euler advection (pure kernel)
// ---------------------------------------------------------------------------

/// Endpoint ids of a network branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FluidFrontBranch<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

#[derive(Debug, Clone)]
pub struct FluidFrontAdvectionInput<'a> {
    /// Internal node ids, defining the unknown ordering.
    pub node_ids: &'a [String],
    /// Network branches (endpoint ids only).
    pub branches: &'a [FluidFrontBranch<'a>],
    /// ACCEPTED end-of-step branch mass flow rates \[kg/s\] (sign: from → to).
    pub mdots: &'a [f64],
    /// Node fluid mass m_i^{n+1} = ρ_i·V_i \[kg\] at the accepted state (0 ⇒
    /// a zero-storage node: the BE equation degenerates to the algebraic
    /// well-mixed pass-through Σ_in mdot·a_up = Σ_out mdot·a_i).
    pub mass: &'a IndexMap<String, f64>,
    /// Node fluid mass m_i^n \[kg\] at the previous accepted state.
    pub prev_mass: &'a IndexMap<String, f64>,
    /// Accepted previous fractions a_i^n.
    pub a_prev: &'a IndexMap<String, f64>,
    /// Boundary input values a_bnd (missing boundary ⇒ 0).
    pub boundary: &'a IndexMap<String, f64>,
    /// Accepted step size dt > 0 \[s\].
    pub dt: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FluidFrontAdvectionResult {
    /// Next accepted fractions a_i^{n+1} ∈ \[0,1\] per internal node id.
    pub a_next: IndexMap<String, f64>,
    /// Number of nodes whose solved value lay outside \[0,1\] by MORE than the
    /// roundoff guard [`FLUID_FRONT_BOUNDS_TOL`] and was clamped — a
    /// NON-conservative correction (must be 0 in every nominal run; counted
    /// in diagnostics by the caller).
    pub bounds_clamp_corrections: u32,
}

/// Non-finite or out-of-domain advection input (never silently repaired: the
/// solver wrapper catches, keeps the previous accepted state, and counts an
/// invalidInput event — same robustness pattern as the TT-WF commit).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FluidFrontError {
    #[error("fluidFront advection: dt must be finite > 0 (got {})", js_number_to_string(*.0))]
    InvalidDt(f64),
    #[error("fluidFront advection: aPrev[{id}] must be in [0,1] (got {})", js_number_to_string(*.value))]
    InvalidAPrev { id: String, value: f64 },
    #[error("fluidFront advection: mass[{id}] must be finite >= 0 (got {})", js_number_to_string(*.value))]
    InvalidMass { id: String, value: f64 },
    #[error("fluidFront advection: prevMass[{id}] must be finite >= 0 (got {})", js_number_to_string(*.value))]
    InvalidPrevMass { id: String, value: f64 },
    /// `value` is `None` when `mdots` is shorter than `branches` (JS: `undefined`).
    #[error("fluidFront advection: mdots[{index}] must be finite (got {})", .value.map_or_else(|| "undefined".to_string(), js_number_to_string))]
    InvalidMdot { index: usize, value: Option<f64> },
    #[error("fluidFront advection: boundary[{id}] must be in [0,1] (got {})", js_number_to_string(*.value))]
    InvalidBoundary { id: String, value: f64 },
}

/// Dense Gaussian elimination with partial pivoting (the M-matrix system is
/// small — one unknown per internal node — and column diagonally dominant).
fn solve_dense_system(a: &[Vec<f64>], b: &[f64]) -> Vec<f64> {
    let n = b.len();
    let mut m: Vec<Vec<f64>> = a
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let mut r = row.clone();
            r.push(b[i]);
            r
        })
        .collect();
    for i in 0..n {
        let mut max_row = i;
        let mut max_val = m[i][i].abs();
        for k in (i + 1)..n {
            let v = m[k][i].abs();
            if v > max_val {
                max_val = v;
                max_row = k;
            }
        }
        if max_val < 1e-300 {
            // Singular row guard: unreachable by construction (the assembly floors
            // the diagonal at 1 for isolated/zero-storage nodes); defensive only.
            m[i][i] = 1e-300;
        } else {
            m.swap(i, max_row);
        }
        for k in (i + 1)..n {
            let factor = m[k][i] / m[i][i];
            for j in i..=n {
                let delta = factor * m[i][j];
                m[k][j] -= delta;
            }
        }
    }
    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = m[i][n];
        for j in (i + 1)..n {
            sum -= m[i][j] * x[j];
        }
        x[i] = sum / m[i][i];
    }
    x
}

/// One ACCEPTED-step conservative advection of the front fraction:
/// solves the backward-Euler upwind system of the module header for
/// a^{n+1}. PURE: maps in, new map out, no globals, no counters.
///
/// Fails on non-finite or out-of-domain input (never silently repairs).
pub fn advect_fluid_front_upwind_be(
    input: &FluidFrontAdvectionInput<'_>,
) -> Result<FluidFrontAdvectionResult, FluidFrontError> {
    let FluidFrontAdvectionInput {
        node_ids,
        branches,
        mdots,
        mass,
        prev_mass,
        a_prev,
        boundary,
        dt,
    } = input;
    let dt = *dt;
    let n = node_ids.len();
    if !dt.is_finite() || dt <= 0.0 {
        return Err(FluidFrontError::InvalidDt(dt));
    }
    // Map.set semantics: a duplicate id keeps the LAST index (the earlier
    // unknown then has no incident branches).
    let mut index: IndexMap<&str, usize> = IndexMap::new();
    for (i, id) in node_ids.iter().enumerate() {
        index.insert(id.as_str(), i);
    }
    let mut a0 = vec![0.0; n];
    let mut m_new = vec![0.0; n];
    let mut m_old = vec![0.0; n];
    for i in 0..n {
        let id = &node_ids[i];
        let ap = a_prev.get(id).copied().unwrap_or(0.0);
        let mn = mass.get(id).copied().unwrap_or(0.0);
        let mo = prev_mass.get(id).copied().unwrap_or(0.0);
        if !ap.is_finite() || ap < -FLUID_FRONT_BOUNDS_TOL || ap > 1.0 + FLUID_FRONT_BOUNDS_TOL {
            return Err(FluidFrontError::InvalidAPrev {
                id: id.clone(),
                value: ap,
            });
        }
        if !mn.is_finite() || mn < 0.0 {
            return Err(FluidFrontError::InvalidMass {
                id: id.clone(),
                value: mn,
            });
        }
        if !mo.is_finite() || mo < 0.0 {
            return Err(FluidFrontError::InvalidPrevMass {
                id: id.clone(),
                value: mo,
            });
        }
        a0[i] = ap;
        m_new[i] = mn;
        m_old[i] = mo;
    }
    for j in 0..branches.len() {
        match mdots.get(j) {
            Some(v) if v.is_finite() => {}
            other => {
                return Err(FluidFrontError::InvalidMdot {
                    index: j,
                    value: other.copied(),
                });
            }
        }
    }
    for (id, ab) in boundary.iter() {
        if !ab.is_finite() || *ab < -FLUID_FRONT_BOUNDS_TOL || *ab > 1.0 + FLUID_FRONT_BOUNDS_TOL {
            return Err(FluidFrontError::InvalidBoundary {
                id: id.clone(),
                value: *ab,
            });
        }
    }

    // M-matrix assembly:
    //   A_ii = m_i/dt + Σ_out |mdot|            (> 0 whenever storage or outflow)
    //   A_ij = −(inflow rate from internal neighbor j)
    //   b_i  = (m_i^n/dt)·a_i^n + Σ_{boundary inflows} mdot·a_bnd
    let mut a_mat: Vec<Vec<f64>> = vec![vec![0.0; n]; n];
    let mut b = vec![0.0; n];
    for i in 0..n {
        a_mat[i][i] = m_new[i] / dt;
        b[i] = (m_old[i] / dt) * a0[i];
    }
    for j in 0..branches.len() {
        let mdot = mdots[j];
        if mdot == 0.0 {
            continue;
        }
        let FluidFrontBranch { from, to } = branches[j];
        // Upwind decomposition: mdot > 0 carries `from`'s a to `to`;
        // mdot < 0 carries `to`'s a to `from` (reversal via upwinding).
        let (up, dn) = if mdot > 0.0 { (from, to) } else { (to, from) };
        let rate = mdot.abs();
        // The link is an OUTFLOW from the upwind node and an INFLOW to the
        // downstream node.
        let i_up = index.get(up).copied();
        if let Some(iu) = i_up {
            a_mat[iu][iu] += rate; // outflow diagonal: −|mdot|·a_up
        }
        let Some(i_dn) = index.get(dn).copied() else {
            continue; // boundary → boundary branch: no unknown
        };
        match i_up {
            Some(iu) => a_mat[i_dn][iu] -= rate, // inflow from an internal upwind neighbor
            None => b[i_dn] += rate * boundary.get(up).copied().unwrap_or(0.0), // inflow from a boundary
        }
    }
    // Degenerate-row guard: a node with no storage and no through-flow
    // (isolated, or a zero-volume node at zero flow) keeps its accepted value.
    for i in 0..n {
        if a_mat[i][i] <= 0.0 {
            for j in 0..n {
                a_mat[i][j] = 0.0;
            }
            a_mat[i][i] = 1.0;
            b[i] = a0[i];
        }
    }

    let x = solve_dense_system(&a_mat, &b);

    // Bounds: by construction a^{n+1} ∈ [0,1] in exact arithmetic (module
    // header). Guard only against roundoff; a larger excursion is a real
    // (counted, non-conservative) correction.
    let mut bounds_clamp_corrections = 0;
    let mut a_next: IndexMap<String, f64> = IndexMap::new();
    for i in 0..n {
        let mut v = x[i];
        if v < 0.0 || v > 1.0 {
            let clamped = js_min(1.0, js_max(0.0, v));
            if (clamped - v).abs() > FLUID_FRONT_BOUNDS_TOL {
                bounds_clamp_corrections += 1;
            }
            v = clamped;
        }
        a_next.insert(node_ids[i].clone(), v);
    }
    Ok(FluidFrontAdvectionResult {
        a_next,
        bounds_clamp_corrections,
    })
}

// ---------------------------------------------------------------------------
// Tracer-budget helpers (test/audit support — pure functions of the same
// conventions; the conservation tests integrate these over recorded series)
// ---------------------------------------------------------------------------

/// Net tracer influx into the internal domain at one accepted state [kg/s of
/// tracer]: Σ over boundary-touching branches of ±mdot·a_up with the upwind
/// convention (inflow carries the boundary value, outflow carries the
/// internal node's a). The per-step tracer conservation identity is
///
///   Σ_i (m_i a_i)^{n+1} − Σ_i (m_i a_i)^n = dt · boundaryTracerInflux^{n+1}
///
/// exactly (internal fluxes telescope), so a right-rectangle integral of this
/// over a recorded run must equal the recorded tracer-inventory change.
pub fn fluid_front_boundary_influx(
    branches: &[FluidFrontBranch<'_>],
    mdots: &[f64],
    a: &IndexMap<String, f64>,
    boundary: &IndexMap<String, f64>,
    internal_ids: &std::collections::HashSet<String>,
) -> f64 {
    let mut net = 0.0;
    for (j, br) in branches.iter().enumerate() {
        let mdot = mdots[j];
        if mdot == 0.0 {
            continue;
        }
        let (up, dn) = if mdot > 0.0 {
            (br.from, br.to)
        } else {
            (br.to, br.from)
        };
        let dn_internal = internal_ids.contains(dn);
        let up_internal = internal_ids.contains(up);
        if dn_internal && !up_internal {
            net += mdot.abs() * boundary.get(up).copied().unwrap_or(0.0); // boundary → internal
        } else if !dn_internal && up_internal {
            net -= mdot.abs() * a.get(up).copied().unwrap_or(0.0); // internal → boundary
        }
    }
    net
}
