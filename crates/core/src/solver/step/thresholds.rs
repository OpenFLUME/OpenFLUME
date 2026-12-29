//! Calibrated thresholds of the step solver.

/// Settle bar for the reacting-junction product-gas property lag: an outer
/// iterate may certify only when the largest relative change any junction's
/// lag update applied to its product fluid's (R, γ, μ, cp) this iteration is
/// below this.  The gas properties are weak functions of (Pc, O/F) — the
/// lag's loop gain is ≪ 1 — so this settles alongside (not after) the state
/// itself; the bar exists so a certified result is never reported against
/// properties that materially moved after its residual was measured.
pub(super) const JUNCTION_PARAM_SETTLE_REL: f64 = 1e-6;

// ──────────────────────────────────────────────────────────────────────────
// Calibrated thresholds of the step solver.
//
// These used to sit as bare literals at their use sites, which hid the two
// things that actually matter about them: which ones are the SAME quantity
// (the certifying row floors are reused by the Newton row scaling; the
// two-phase, real and analytic settling bars are one family separated by
// cp-magnitude) and which ones are independent knobs.  The measured
// calibration rationale stays at the use site — only the numbers and their
// relationships live here.
// ──────────────────────────────────────────────────────────────────────────

/// Row floors of the CERTIFYING scaled residual: mass rows in kg/s, every
/// other row (momentum in Pa, energy in W) on the coarse power floor.
pub(super) const CERTIFY_FLOOR_MASS: f64 = 0.1;
pub(super) const CERTIFY_FLOOR_POWER: f64 = 1e4;
/// Certifying scaled-norm bar for a transient step, as a multiple of `tol`.
/// Converged steps sit at ~1e-5…1e-4, stalled ones at ~0.1…10, so the bar
/// sits inside a ~1000× separation.
pub(super) const CERTIFY_SCALED_BAR_FACTOR: f64 = 1e3;
/// Relative resolution of a node's mass content over a step, below which
/// the mass-balance gate (`certification::mass_balance_mismatch`) sees no
/// imbalance.  A converged closed node at rest leaves its mass row at the
/// precision of its density: up to 3.8 ulps of ρV/dt single-phase (the
/// cryogenic vent-control tank behind its closed vent, both real-fluid
/// backends) and up to 6.5e-14 (290 ulps) for HEOS inside the dome (the
/// sealed K-Site LH₂ tank of the self-pressurization report).  1e-12 sits
/// 15 times above the dome measurement; the frozen steps of issue #91 sit
/// at 1.5e-3 of the content.
pub(super) const MASS_CONTENT_RESOLUTION: f64 = 1e-12;
/// Smallest tie heat \[W\] a fluid node's wall-tie mismatch is judged
/// against (`thermal::convection_mismatch`): the 1 W lower bound of the
/// Newton energy-row scale, so a tie carrying almost no heat is held to an
/// absolute mismatch of `tol`·CERTIFY_SCALED_BAR_FACTOR watts.
pub(super) const TIE_HEAT_GUARD: f64 = 1.0;
/// Outer state-settling bars, as multiples of `tol`: Δh \[J/kg\] with any
/// node in the dome, Δh in a real-fluid network, ΔT \[K\] in an analytic one.
pub(super) const SETTLE_FACTOR_TWO_PHASE: f64 = 1e6;
pub(super) const SETTLE_FACTOR_REAL: f64 = 1e7;
pub(super) const SETTLE_FACTOR_ANALYTIC: f64 = 1e3;
/// Flow-scaled mass rows.  `tol` bounds a residual vector that mixes mass
/// rows \[kg/s\] with momentum \[Pa\] and energy rows, so as an absolute bar it
/// judges a mass imbalance against ~1 kg/s.  In a network whose flows are
/// tiny (microfluidics: 1e-14…1e-8 kg/s) every mass imbalance is already
/// below it: a storage-driven transient (gas cushion, compliance) then
/// "converges" at the warm start with zero Newton iterations and freezes.
/// Below MASS_ROW_REF_FLOW the mass rows are therefore weighted by
/// MASS_ROW_REF_FLOW / F (F = largest |ṁ| of the warm start, weight capped at
/// MASS_ROW_WEIGHT_MAX) in both the stopping test and the line-search merit,
/// so a mass imbalance is judged relative to the flows actually present.  At
/// or above MASS_ROW_REF_FLOW the weight is exactly 1 and every code path is
/// the legacy one, bit for bit.
pub(super) const MASS_ROW_REF_FLOW: f64 = 1e-3;
pub(super) const MASS_ROW_WEIGHT_MAX: f64 = 1e9;
/// Floating-point guard for the weighted bar: once the RAW norm meets `tol`,
/// at most this many further iterations are spent trying to meet the
/// weighted bar before the step is accepted on the raw (legacy) criterion —
/// e.g. a network at rest whose mass rows sit at round-off of large storage
/// terms.  A laminar network meets the weighted bar in one iteration.
pub(super) const MASS_ROW_REFINE_ITERS: usize = 3;
/// cp-magnitude \[J·kg⁻¹·K⁻¹\] mapping a ΔT bar onto the Δh bar, which is
/// what lets one fluidTol judge both energy deltas of a mixed-EOS network.
pub(super) const T_TO_H_SCALE: f64 = 1e4;
/// "Still far from the bar" gate shared by the inner-loop bail-outs, as a
/// multiple of `tol`: a near-converged grind is left to finish.
pub(super) const INNER_BAIL_BAR_FACTOR: f64 = 100.0;
/// Inner-loop no-progress bail: this many consecutive iterations whose
/// relative improvement stayed below the bar.
pub(super) const INNER_REL_IMPROVE_BAR: f64 = 1e-4;
pub(super) const INNER_NO_PROGRESS_LIMIT: usize = 10;
/// Round-off floor exit (transient only; docs/solver-convergence.md §3.2):
/// after this many consecutive inner iterations without a relative
/// improvement of INNER_REL_IMPROVE_BAR, with the raw norm inside the
/// near-converged band [tol, tol·INNER_BAIL_BAR_FACTOR) and the CERTIFYING
/// scaled residual at the best iterate below tol itself (1000× under the
/// certification bar), the raw norm has reached its floating-point floor just
/// above tol.  Newton cannot improve it, the no-progress bail above is gated
/// off in this band, and without this exit the loop ran to maxIterations on
/// every outer iteration of every step (issue #54: Anzelius–Schumann at
/// N ≥ 60, tol 1e-10, 500 Jacobian builds per step) and then certified the
/// step on the scaled residual anyway.
pub(super) const INNER_FLOOR_STALL_ITERS: usize = 2;
/// Hopeless inner grind: from `HOPELESS_INNER_MIN_ITER` on, an improvement of
/// less than 10 % over the last `HOPELESS_INNER_WINDOW` iterations.
pub(super) const HOPELESS_INNER_WINDOW: usize = 20;
pub(super) const HOPELESS_INNER_MIN_ITER: usize = 35;
pub(super) const HOPELESS_INNER_IMPROVE_FACTOR: f64 = 0.9;
/// No-progress patience (outer iterations without a > 2 % improvement of the
/// best certifying scaled residual) before an above-bar extended-system step
/// is declared hopeless.  Measured calibration (docs/solver-convergence.md
/// §3): the subcooled-chilldown t = 90 s step descends to ~668 W, pauses
/// through a 12-outer +4 % regime-flip bump, then plunges 40× and certifies
/// (15.9 W) — so the patience must exceed 12; 14 gives ~20 % margin over
/// that measurement.  A limit cycle trips the SAME test ~14 outers after its
/// envelope minimum stops improving (a period-p cycle's minimum is visited
/// once and never improved afterwards — envelope stagnation IS the cycle
/// signature; a separate amplitude-based fast bail was prototyped and
/// rejected: it false-fired on the t = 120 s regime-flip bounce, 246 W →
/// 2.1 kW → converged 3 outers later).
pub(super) const OUTER_PROGRESS_PATIENCE: usize = 14;
/// Relative improvement of the certifying scaled residual that counts as
/// outer progress.
pub(super) const OUTER_PROGRESS_IMPROVE_FACTOR: f64 = 0.98;
/// Steady Newton: largest fractional DROP, per iteration, of the pressure of a
/// gas node on a compressible-orifice branch (the 20 % the compressible
/// kineticEnergy mode allows every pressure step).  A steady mass row has no
/// storage term, so nothing in the linear model bounds a pressure step, and
/// the orifice row's Newton target can lie far below zero: on its choked
/// branch it linearises as ṁ ∝ P_up (zero flow only at P_up = 0), and the
/// ṁ|ṁ| tangent of a flow guess that must reverse overshoots by
/// ṁ₀²/(2ρ(C_dA)²), ~1 MPa for a gas.  The 1 Pa positivity clamp then puts
/// the node where the orifice chokes INTO it and no residual depends on its
/// pressure.  Bounding the decrease keeps the pressure positive by damping
/// rather than by clamping (in a transient the storage term ∝ ∂ρ/∂P/dt does
/// so implicitly); increases are left free — they approach no boundary.
/// Pure damping: the root is unchanged.
pub(super) const STEADY_ORIFICE_MAX_P_DROP: f64 = 0.2;
/// Default cap on the outer (Picard) coupling iterations of one step
/// attempt; `settings.maxOuterIterations` overrides it in transient solves.
pub const MAX_OUTER_DEFAULT: usize = 1000;
/// Fraction of the latent heat h_g − h_f by which the dome-exit restart
/// places a node outside the dome: far enough that the first Jacobian is the
/// single-phase one (the FD columns of a node within a few J/kg of the edge
/// straddle the kink), close enough to stay in the basin of a solution just
/// past the edge.
pub(super) const DOME_EXIT_MARGIN: f64 = 0.05;
/// Nodes above this fraction of the critical pressure are left alone: the
/// dome closes there and the two edges are no longer distinct branches.
pub(super) const DOME_EXIT_MAX_P_RATIO: f64 = 0.95;

/// Sentinel for "no usable residual": larger than any real norm, so a
/// comparison `norm < NO_RESIDUAL` means "a residual was evaluated".
pub(super) const NO_RESIDUAL: f64 = 1e99;
/// Under-relaxation of the segregated real-fluid h update while any node sits
/// inside the two-phase dome of a transient solve: the Picard loop is
/// unstable there (spectral radius ≫ 1), so the update is heavily damped.
pub(super) const TWO_PHASE_H_RELAX_MAX: f64 = 0.1;
