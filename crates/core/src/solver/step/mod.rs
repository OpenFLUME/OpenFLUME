//! The step solver: converge ONE state — a steady state, or one implicit
//! (backward-Euler) transient step of size dt — by a nested iteration.  This
//! page is the map of the algorithm; every statement below is checked against
//! the code it names.  The calibration of the stopping rules is in
//! `docs/solver-convergence.md`.
//!
//! # Where things are
//!
//! | file | stage |
//! | ---- | ----- |
//! | `retry_cascade` | [`solve_state_step`]: the retry cascade (tiers of step control), and the property-failure guard around each attempt |
//! | `attempt_setup` | resolved settings (`AttemptConfig`), the warm-start vector of unknowns, the flow-scaled mass-row weights |
//! | `outer_loop` | one attempt: the outer Picard loop (`OuterLoop`), its exits (`OuterExit`) and the epilogue |
//! | `inner_newton` | the inner Newton iteration and its exits (`InnerExit`) |
//! | `newton_system` | the scaled linear system of one Newton iteration: merit norm, row/column scaling, PTC-shifted solve |
//! | `globalization` | what to do with the Newton step: trust-region dogleg, backtracking line search, pseudo-transient continuation |
//! | `outer_coupling` | after the inner solve: publish the solution, update everything solved segregatedly or lagged |
//! | `real_fluid_energy`, `legacy_energy`, `species` | the per-node energy updates and species/reaction sub-steps of that coupling |
//! | `node_properties` | publishing P, h, T, ρ, μ, quality, phase into the node state |
//! | `convergence` | certification, hopeless/stalled-step detection, soft convergence |
//! | `certification` | the dimensionless certifying residual norm |
//! | `limit_cycle` | exact limit-cycle short-circuit of the outer loop |
//! | `thresholds` | every calibrated threshold, with its rationale |
//! | `options` | [`SolveStepOptions`], [`SolveStepResult`], [`StepOutcome`], [`CancelToken`] |
//!
//! The residual R(x) and its Jacobians live in `solver::kernel`; this module
//! only drives them.
//!
//! # What is solved
//!
//! **Unknowns** x (`solver::dof_map`): internal-node pressures P \[Pa\], branch
//! mass flows ṁ \[kg/s\], and an optional packed block of per-node energy
//! unknowns h \[J/kg\].  **Residual rows** R(x) follow the same layout, one row
//! per unknown (`kernel::NewtonKernel::residual_generic`):
//!
//! | row, opposite … | equation | unit |
//! | --------------- | -------- | ---- |
//! | node pressure P | mass balance: Σṁ into the node − storage d(ρV)/dt (storage only in a transient; a gas-cushion node holds liquid in the volume the gas does not occupy) | kg/s |
//! | branch flow ṁ | momentum: P_from − P_to − ΔP(ṁ) − momentum-flux term − (L/A)·dṁ/dt (the last only for pipes with inertia and in a transient).  Flow sources and cavitating venturis replace it by `ṁ − ṁ_expected` \[kg/s\]; regulators and orifices with an isentropic exponent by their own closure residual (the orifice's in pressure units) | Pa (kg/s for flow sources and venturis) |
//! | node enthalpy h | energy: enthalpy flux in − out + heat (sources, convection, branch heat) − d(m·u)/dt; with `kineticEnergy` the fluxed quantity is the stagnation enthalpy h + v²/2.  A reacting-junction node instead carries its thermochemical closure.  In the steady coupled system the row is divided by the node's throughput | W (dimensionless in the steady coupled system and for junctions) |
//!
//! Which unknowns the Newton iteration owns depends on the mode
//! (`AttemptConfig`):
//!
//!   - **extended system** (real-fluid transient): [P, ṁ, h];
//!   - **coupled h-system** (`kineticEnergy`; steady for any EOS, transient for
//!     the analytic EOS classes; never with species): [P, ṁ, h] with
//!     stagnation-enthalpy energy rows;
//!   - **segregated real fluid** (real-fluid steady): [P, ṁ] in Newton; h is
//!     updated by the outer loop from the nodal energy balance (the update also
//!     has a transient branch, an implicit internal-energy balance, but mode
//!     selection never reaches it: a transient with any real-fluid node always
//!     uses the extended system);
//!   - **legacy** (ideal gas / incompressible / species mixtures): [P, ṁ] in
//!     Newton; T is updated by the outer loop from the nodal energy balance.
//!
//! # The nested iteration
//!
//! ```text
//! solve_state_step ── retry cascade (transient real-fluid steps only: up to 3
//! │                   tiers of step control + a dome-exit restart; the first
//! │                   converged attempt wins, else the best-residual one)
//! └─ attempt ──────── property-failure guard: a step during which the
//!    │                last-resort property tier fired is never certified
//!    └─ attempt_inner: AttemptConfig → warm start x → OuterLoop
//!
//!       for outer in 0..max_outer:                      (Picard iteration)
//!       │
//!       ├─ 1. inner Newton: solve R(x) = 0 for x = [P, ṁ (, h)] with the
//!       │     segregated node energies, species, h-map and wall
//!       │     response FROZEN
//!       │       for iter in 0..max_iterations:
//!       │         R(x) → merit norm ‖R‖₂ → stop tests
//!       │         Jacobian J (hybrid dual / finite difference)
//!       │         scale:  J̃ = J ∘ col_scale / row_scale,  R̃ = R / row_scale
//!       │         solve   J̃·dy = −R̃  (+ PTC shift on retries),  dx = col_scale ∘ dy
//!       │         globalize dx: trust-region dogleg or line search
//!       │         accept the trial point; stall / hopeless-grind tests
//!       ├─ 2. publish x; update node energies (h or T), species transport,
//!       │     reacting-junction product gas, node properties
//!       ├─ 3. refresh the convection h-map; solve the solid-wall subsystem;
//!       │     rebuild the wall response the next fluid balances read
//!       └─ 4. judge: certified? hopeless / stalled? soft-converged?
//!             limit cycle? aborted?  →  exit, else next outer iteration
//!
//!       epilogue: restore the best outer iterate if not converged; reaction
//!       sub-step; steady energy closure; pack the result
//! ```
//!
//! # Outer loop (Picard)
//!
//! One outer iteration (`OuterLoop::iterate`) runs the stages of the diagram in
//! this order.  What the outer loop updates between inner solves:
//!
//!   - node energies from their own balances with P and ṁ frozen at the Newton
//!     values: published directly from x (extended / coupled systems); the
//!     explicit enthalpy balance with under-relaxation `h_relax` (segregated
//!     real fluid, steady); or the T balance of the legacy path (with an
//!     adaptive T-Picard damping under `kineticEnergy`).  (In a real-fluid
//!     transient the dome test also sets `h_relax` = 0.1 inside the dome, but
//!     the extended system publishes h directly, so only the dome flag matters
//!     there: it selects the `fluid_tol` below and vetoes soft convergence.)
//!   - species mass fractions (upwind advection), and the reacting-junction
//!     product-gas properties (R, γ, μ, cp), lagged one outer iteration;
//!   - the correlation-based convection h-map and the solid-wall subsystem.
//!
//! **Convergence** (`convergence`).  An outer iterate is *certified* when all
//! four hold:
//!
//!   1. the state settled: `max_delta_t < fluid_tol`, where `max_delta_t` is the
//!      largest per-node change of the energy state this outer iteration —
//!      |Δh| \[J/kg\] for enthalpy-state fluids, |ΔT| \[K\] for analytic fluids,
//!      mapped onto the h scale by ×1e4 J/(kg·K) in a real-fluid network — and
//!      the largest solid-wall |ΔT| \[K\] (taken unscaled), and `fluid_tol` is
//!      `tol`×1e6 when any node is inside the two-phase dome (checked in real-fluid
//!      transients), `tol`×1e7 for any other real-fluid network and `tol`×1e3 for
//!      an analytic one;
//!   2. the inner residual meets the bar: transient — the row-floor-scaled
//!      norm of the inner best point is below `tol`×1e3; steady real fluid —
//!      the raw norm of the last inner solve that stopped on tolerance is below
//!      `tol`; steady legacy — the raw norm of THIS outer iteration is below
//!      `tol`;
//!   3. the reacting-junction property lag moved by less than 1e-6 (relative);
//!   4. the walls settled: the heat the fluid energy balances received
//!      through the wall response differs from the conductor heat at the
//!      just-solved walls by less than `tol`×1e3 on the 1e4 W energy-row
//!      floor, per fluid node (`thermal::WallResponse`).
//!
//! `tol` is `settings.tolerance`.  The raw norm ‖R‖₂ mixes kg/s, Pa and W and is
//! therefore only a *stopping* rule; the *certifying* norm divides every mass
//! row by 0.1 kg/s and every other row by 1e4 (Pa or W) before taking the
//! norm (`certification`), and is dimensionless.
//!
//! **Not converging** (checked after certification).  Extended system: the best
//! certifying scaled residual has not improved by more than 2 % for 14 outer
//! iterations while above the bar.  Other systems: the state settled but the
//! inner Newton did not meet tolerance, three outer iterations in a row.  Both
//! end the attempt with `converged = false`.  *Soft convergence*
//! (`convergence::OuterLoop::soft_converged`): for real fluids with a dome, from
//! outer iteration 5 on, no node in the dome, raw residual below 10·`tol` and
//! state change below 1e4·`fluid_tol`, the walls settled (condition 4); a
//! steady solve must also close its
//! energy balance (`solver::energy_closure`).  *Limit cycle*
//! (`limit_cycle`): when the end state of an outer iteration is bit-identical to
//! that of an earlier one and replaying the orbit provably cannot change the
//! outcome, the remaining iterations are accounted for arithmetically and the
//! loop stops.
//!
//! # Inner loop (Newton)
//!
//! Each inner iteration (`inner_newton`):
//!
//!   1. evaluates R(x) (reusing the residual the last accepted trial already
//!      computed) and the merit norm ‖R‖₂ — raw, except that when the flows
//!      are tiny (< 1e-3 kg/s) the mass rows carry a flow-relative weight
//!      (`attempt_setup::MassRowWeights`);
//!   2. builds the Jacobian J = ∂R/∂x (below);
//!   3. scales it (`newton_system`): column k by what it holds (P ≥ 1e5 Pa,
//!      ṁ ≥ 0.1 kg/s, h ≥ 1e6 J/kg, or |x|), row i by the conservation law it
//!      expresses (mass rows ≥ 0.1 kg/s, momentum rows ≥ 1e4 Pa, energy rows
//!      ≥ 1e4 W, or ≥ 1 for the already dimensionless coupled-system rows);
//!   4. solves the scaled system by dense Gaussian elimination with partial
//!      pivoting (`solver::linalg::solve_dense`; a pivot below 1e-14 is
//!      regularised), then globalizes the step (below);
//!   5. updates the best iterate and the stall tests.
//!
//! **Jacobian.**  `settings.jacobian` = `hybrid` (default): forward-mode dual
//! numbers pushed through the same generic residual give exact columns; the
//! entries that touch pieces without a dual counterpart (components without a
//! dual pressure drop, orifices with κ, cavitating venturis and regulators,
//! heated-pipe branch heat, junction rows) are marked while the residual is
//! evaluated and patched by finite differences column by column.  The whole
//! build falls back to finite differences when property derivatives are
//! unavailable or the configuration has no dual path (species, a gas cushion in a
//! transient on the P–h path, fluids without dual P–T).  `numerical`: finite differences for
//! every column, with dome-aware step heuristics.
//!
//! **Globalization** (`globalization`).  A real-fluid attempt uses a
//! *trust-region dogleg* in the scaled space (radius starts at 1, grows ×2 after
//! a good step that used ≥ 90 % of it, shrinks ×0.25 up to twice per iteration
//! when the actual/predicted reduction ratio is below 0.1); otherwise
//! (`globalization = lineSearch`, the cascade's second tier) a *backtracking
//! line search* halves the step up to 8 times and keeps the first that reduces
//! the merit norm; ideal-gas and incompressible networks take one step, limited
//! per unknown (and, with `kineticEnergy`, to 20 % pressure / 50 % ṁ / 20 %
//! temperature moves), and accept it if it could be evaluated.  Trial points are
//! always projected into a physical box (P ∈ \[1, 1e9\] Pa, |ṁ| ≤ 1e3 kg/s,
//! h inside the fluid's validity range) and, in the damped modes, step-size
//! limited per unknown kind.  Steady real-fluid solves wrap either strategy in
//! *pseudo-transient continuation* (unless `steadySolver = direct`): when the
//! plain step does not reduce the residual, 1/Δτ is added to the weak diagonals
//! of the scaled Jacobian (with the sign of physical storage on mass rows) and
//! the solve is retried with smaller Δτ; Δτ grows after every accepted step.
//!
//! # How the attempt exits, and what is returned
//!
//! | outer exit (`OuterExit`) | when | `converged` | state returned |
//! | ------------------------ | ---- | ----------- | -------------- |
//! | `Certified` | the three conditions above hold | true | the state of that outer iteration |
//! | `SoftConverged` | the soft rule above | true | likewise |
//! | `ResidualStagnated`, `StateStalled`, `LimitCycle`, `OuterCapReached` | see above; the last when `max_outer` (default [`MAX_OUTER_DEFAULT`], `settings.maxOuterIterations` in transients) iterations ran | false, except that a transient re-judges the best outer iterate against the `tol`×1e3 bar | the best outer iterate (smallest certifying residual) |
//! | `Aborted` | `should_abort` or the cancel token | false (`aborted = true`) | as it was |
//!
//! The result's `outcome` ([`StepOutcome`]: `Converged`, `NotConverged`,
//! `Aborted`; read as `converged()` / `aborted()`) is downgraded from
//! `Converged` to `NotConverged` when the reaction sub-step failed
//! (`chemistry_failed`) or when the last-resort property tier fired during the
//! attempt (`property_fallbacks`).  `SolveStepResult::residual` is the raw norm
//! of the reported outer iterate, `residual_scaled` the certifying norm;
//! `iterations` is the iteration index of the last inner solve that stopped on
//! tolerance, `newton_iterations` the Jacobian evaluations summed over the
//! attempt, `outer_iterations` the outer iterations run, `hit_outer_cap` whether
//! the cap was exhausted (a separate statistic: a converged result can carry
//! it).  A steady solve also reports the energy closure of the
//! returned state, and, with PTC, the final Δτ and the number of shrinks.
//!
//! # The retry cascade
//!
//! A transient real-fluid step can stall under one globalization yet converge
//! under another.  [`solve_state_step`] therefore runs up to three tiers —
//! as configured, undamped line search, trust region at the configured
//! relaxation (duplicates removed), the tier that last succeeded first — each
//! from the same entry state, the later ones with a small iteration budget.  If
//! none converges, one more attempt starts the nodes left inside the two-phase
//! dome just outside their nearer saturation edge (the dome-exit restart); the
//! best-residual attempt is returned.  Steady solves and the legacy paths make a
//! single attempt.

mod attempt_setup;
mod certification;
mod convergence;
mod globalization;
mod inner_newton;
mod legacy_energy;
mod limit_cycle;
mod newton_system;
mod node_properties;
mod options;
mod outer_coupling;
mod outer_loop;
mod real_fluid_energy;
mod retry_cascade;
mod species;
mod thresholds;

pub use options::{CancelToken, SolveStepOptions, SolveStepResult, StepOutcome, StepProgress};
pub use retry_cascade::solve_state_step;
pub use species::set_force_chemistry_failure;
pub use thresholds::MAX_OUTER_DEFAULT;
