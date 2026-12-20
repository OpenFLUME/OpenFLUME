# Solver convergence

How the solver decides that a real-fluid step has converged, where that
decision can fail, and the exits that bound the cost of a stalled step.

## 1. False convergence from delayed updates

The transient step alternates an inner Newton solve (coupling frozen) with
outer segregated-Picard updates of the heat-transfer-coefficient map and
the wall re-solve. Judging convergence on the **pre-coupling** (inner
Newton) metric can certify states whose residuals become kW-scale once the
coupling update is applied.

The opt-in `settings.certifyAfterCoupling` (default off) re-measures the row-floor-scaled residual at the **post-coupling** state after each outer iteration. It uses it as the certifying metric: bar = `tol*1e3` scaled, i.e. 100 W/row on the 1e4 W-floored energy rows at tol=1e-5. Steps that meet tolerance sit at the FD-Newton noise floor (scaled ~1e-5–1e-4, ~1 W energy imbalance). Non-converged steps sit at scaled ~0.1–10 (kW scale). The separation is about 1000×, so the exact placement of the bar does not matter. On a failing step the run restores the most-converged outer iterate and marches on with `converged: false`. A failed step still returns a physical (best-effort compromise) state, though such compromise steps can carry ~13–22 % per-step energy non-closure.

## 2. Phase changes

During transient phase changes, the solver can enter a nonsmooth fixed point and flicker across the saturated-liquid dome edge. The film-boiling h-map and wall re-solve kick kW-scale energy back into that node's energy row each outer iteration, and the segregated Picard iteration orbits in a stable limit cycle (measured period-6 and period-8 cycles whose minima sit more than 20× above the certification bar). No single Newton linearization, exact or FD, can fix this; it needs a semismooth / active-set treatment of the coupled system (phase regime as a discrete set), or a coupled Newton over (fluid state, wall T, h-map) with the kink handled explicitly. These steps must keep failing, as a detector that "converges" them is too permissive.

Away from the saturation boundary the solver converges without trouble. Near phase changes the solver variables can move less than the tolerance per iteration while the residual is still large or still falling fast. The stopping test therefore judges the residual, and ignores how far the variables moved.

## 3. Stopping stalled steps

Extended-system (transient real-fluid) steps are judged by one residual-trend detector at the bottom of the outer loop:

> Stop with `converged = false` iff the best certifying scaled
> residual has not improved by > 2 % for `OUTER_PROGRESS_PATIENCE = 14`
> outer iterations while still above the `tol*1e3` bar.

These factors explain why the envelope distinguishes descent from stalling:

- A geometric descent improves the envelope > 2 % every outer, so the clock never advances. The iteration continues as long as it converges, however slowly. Anything slower than ~2 % per 14 outers cannot reach the bar from a kW-scale residual within the maxOuter = 1000 cap.
- A limit cycle visits its envelope minimum once and never improves it afterwards, so it trips the detector ~14 outers after the minimum is first reached. Envelope stagnation is the cycle signature, so no period detection is needed. Transient regime-flip bounces can span >3× in amplitude before plunging, so only patience separates them from true cycles.
- A flat no-root grind (emergent-venturi class) trips it after 14 outers, a bounded cost.

Scope: extended system only. Non-extended paths (incompressible, ideal-gas, steady) use the state-motion 3-strike stall test. The iteration caps are maxOuter = 1000 unless `settings.maxOuterIterations` is set, and 200 inner.

### 3.1 Inner-loop hopeless-grind window

The inner Newton loop has its own bail for the same no-root class: from iteration 35 on, an above-bar iterate whose best residual norm has improved by less than 10 % over the **preceding 20 iterations** stops the inner loop and hands control back to the outer Picard (and, in turn, to the retry cascade).

The reference norm is read from a per-iteration history of the best norm, so the 20-iteration window slides. An early descent cannot excuse a long flat grind afterwards.

Scope: extended system only. It is a stopping rule and never an accept path: the outer loop restores the best-known iterate before continuing.

### 3.2 Inner-loop round-off floor (transient, every system)

The bails above are gated to iterates still more than 100 × `tol` from the bar, so a near-converged iterate is left to finish. That leaves the band `tol ≤ ‖R‖₂ < 100 tol` without an exit. If the raw norm settles on a floating-point floor inside that band, Newton cannot improve it. Without an exit the loop would run to `maxIterations` on every outer iteration and then certify the step on the scaled residual (test C) anyway (#54). The Anzelius–Schumann network at N = 60 and `tol` = 1e-10 settles at 1.1e-10 raw and 1.1e-14 scaled, which would cost 500 Jacobian evaluations per step.

In a transient step the inner loop stops when all of the following hold:

- two consecutive iterations improved the best norm by less than 1e-4 relative (the no-progress counter above);
- the best norm is inside the band;
- the certifying scaled residual at the best iterate is below `tol` itself, 1000 times under the certification bar. Here the mass rows are judged against 0.1 kg/s divided by the low-flow mass-row weight, so that a microfluidic network cannot pass on an absolute mass floor.

The norm at which the loop stopped is remembered for the rest of the step. A later outer iteration that starts no higher than that norm, with the same scaled test met, is accepted without iterating. The iterate does not move while the loop grinds, so stopping early returns the same state. The Schumann trajectories at N = 20 to 80 are bit-identical with and without the exit. Steady solves are not affected. The per-step cost is reported in `TransientResult.stepNewtonIterations` (fixed stepping).

### 3.3 Feedback of h through the fluid iterate (`closureFluidState`)

The outer loop re-evaluates each correlation h from the current iterate and under-relaxes it by 0.5. When h depends steeply but continuously on the iterate's own fluid state, this fixed-point map can be expanding: a custom chilldown expression with a dry-out taper `smoothstep(0.95, 1, quality)` drops h by orders of magnitude over 5 % of quality, the wall heat flux moves the node quality across the taper, and the iteration swings between a wet and a dry iterate. Neither the settle test nor the residual-trend detector fires (the inner Newtons certify), so the step runs to the outer cap and returns its lowest-residual iterate, which then depends on where the orbit happened to be. The exact-orbit short-circuit (`crates/core/src/solver/outer_cycle.rs`) covers only orbits that repeat bit for bit.

`settings.closureFluidState: "lagged"` evaluates every convection correlation with the fluid inputs of the start-of-step state (`prev_state`: P, h and everything derived from them, branch flows and G) and the current wall temperature. Within the step h is then a function of T_w alone, which removes the feedback through the fluid state (feedback through T_w alone, such as a boiling curve, remains implicit and can in principle still fail to settle). The heat rate is still h·A·(T_w − T_f) at the current iterate in the fluid energy rows and in the wall solve, so only the h argument lags, by one step: an O(dt) splitting error. Named models are lagged as well as custom expressions; their quality, density and G dependence is the same feedback path, and a mode that lagged only some conductors would mix two time discretizations in one network. Retry tiers, the dome-exit restart and adaptive half steps all lag to the start of their own (sub)step, which is the state their storage terms use. Steady solves ignore the setting.

Measured on a 7 m LN₂ line with N = 10 at dt = 0.25 s, from 0 to 40 s: the default mode ran 18 steps to the cap (median 7 outers per step); lagged, no step exceeded 32 outers (median 3). The lagged wall temperatures differ from the default mode by 0.53 K RMS averaged over the wall nodes at dt = 0.25 s and by 0.27 K at 0.125 s, i.e. first order in dt; halving dt in the default mode moves them by only 0.09 K, so on this case the lag is the dominant time-step error.

`settings.maxOuterIterations` (default 1000) exposes the cap. Per-step outer counts are reported in `TransientResult.stepOuterIterations` (fixed stepping, summed over retry attempts, outers skipped by the exact-orbit short-circuit counted as run) and the number of steps that ran an attempt with the full budget to the cap in `TransientResult.outerCapSteps`.

### 3.4 Steady soft-convergence exit and energy closure

In a steady solve the settle test counts the solids' total temperature change over the outer's wall solve, not the last Newton step of that solve, which is below 100·tol whenever the wall solve converges. The fluid energy update of an outer runs before its wall solve and reads the old wall temperatures. With the last-step test alone, a solid heat input into fluid that starts at the solid's temperature certified at outer 0 with no wall heat in the fluid: the **Phase-change battery buffer** and **Thermoelectric detector cooler** examples run steady closed to 1.0 of their throughput, and close to 3e-6 and 5e-6 with the total change.

The steady outer loop has a second, looser exit: in a network with a fluid that has a two-phase dome, with no node in the dome, from outer 5 on, an iterate is accepted when the inner residual is below 10·tol and the largest per-outer change of h is below 10⁴·fluid_tol (10⁵ J/kg at tol = 1e-6), instead of the strict fluid_tol. It exists for the limit cycles of strong P–T–h coupling. A small per-outer change does not bound the remaining error of the segregated energy sweep, though: the sweep converges geometrically, with ratio ρ per outer, so the remaining error is about Δh/(1 − ρ), and in a closed loop ρ approaches 1. A pumped water loop (the shipped glycol loop with HEOS water: 5 kW in through a cold plate, out through a UA = 400 W/K radiator) passes that exit at outer 13 with 43.8 W unaccounted for at the pump suction: 0.9 % of the duty, and loop temperatures 0.12 K below the fully settled state.

A steady iterate takes the soft exit only when it also closes its energy balance (`crates/core/src/solver/energy_closure.rs`). For each internal node the closure is the node's steady energy row at the candidate state, with the solver's own bookkeeping: Σ ṁ(h + V²/2) in − Σ ṁ(h + V²/2) out + heat input + convection + branch heat [W], with the same upwinding, kinetic-energy terms, conductor h map and branch-heat closure as the energy update that owns the node. It is judged against the network's energy throughput S, the sum over nodes of ṁ|h_up − h_node| on every inflow plus the magnitude of every heat rate (floor 1 W). An enthalpy would be the wrong scale, because its reference offset is arbitrary. The global closure |Σ R| and the worst node max |R| must both be at most 1e-4·S. A refused iterate keeps iterating to the strict bar or the outer cap, with the usual non-convergence reporting. Transient steps take the soft exit without the closure test.

The bound comes from measurement. On the shipped examples and the steady golden builders, every state certified by the strict bar closes to at most 2.0e-6 of S (the water–water heat exchanger; most close to 1e-7 or better), and the one example that takes the soft exit (the ammonia radiator loop, outer 6) closes to 8.0e-7, so it is accepted unchanged. The water loop needs 33 outers instead of 13 to reach 8.8e-5 (1.76 W, loop temperatures within 5 mK of the settled state); the strict bar would take 70 outers and close to 2.3e-7. So 1e-4 sits 50 times above the worst strict-bar closure and 25 times below the defect it catches.

Every steady result reports the closure in `SteadyResult.energyClosure` (absolute W and relative to S, global and worst node). A converged result that closes worse than the bound by any exit gets a `warnings` entry. One example is a stagnant real-fluid node with a convection conductor: the segregated update holds its h because it has no outflow, so a heat load into it cannot be balanced at steady state.

### 3.5 Fluid–solid convection ties

The solid nodes are solved in their own Newton iteration after the fluid update of each outer (`crates/core/src/solver/thermal.rs`). A fluid energy balance that read the solids at their last solved temperatures would make the outer loop a block Gauss–Seidel iteration. For one tie of conductance G between capacity rates C_f and C_s its contraction factor per outer is G²/((G + C_f)(G + C_s)), which tends to 1 as G grows: 0.72 for a 67 L helium tank at 10 MPa tied to a 5 kg, 800 J/(kg·K) wall at hA = 1e5 W/K and dt = 0.2 s, 0.97 at 1e6 W/K. The settle bar would stop the loop while the wall still moves, and the heat the fluid received would differ from the conductor heat by G times the last wall change: 32 % of the conductor heat in that helium blowdown, at 1e5 W/K and tol = 1e-6 (#89). The transient settle test counts only the last Newton step of the wall solve (§3.4 gives the steady rule), so alone it would also certify first steps in which the fluid never sees the wall heat: 6.3 K on the first step of the **Cryogenic line cooldown**.

Each fluid balance therefore reads a tied solid through the solid's linear response to the fluid temperatures, T_s = T_base + S·(T_f − T_f0) with S = −J_ss⁻¹·J_sf from the wall rows and T_base one Newton step of those rows (`WallResponse`). This is the Schur complement of the linearized coupled system (static condensation; Felippa, Park and Farhat, *Comput. Methods Appl. Mech. Engrg.* 190 (2001) 3247–3270). It is rebuilt after every wall solve with the h map. For walls that are linear in T it is exact, so the next wall solve returns the temperatures the fluid used. Radiation, heat pipes, phase change and correlation h make it a linearization, and the outer loop converges it. An outer iterate certifies, and takes the soft exit, only when the mismatch Σ G·(T_s − T_s,read) of every fluid node is below `tol`·1e3 in watts on the 1e4 W energy-row floor of the certifying norm and, in a transient step, also below `tol`·1e3 as a fraction of that node's tie heat Σ|G·(T_s − T_f)| (at least 1 W). At tol = 1e-5 that is at most 100 W and 1 % of the tie heat. The fraction decides on small walls: the Darr–Hartwig LH₂ line carries about 1 kW per node, and its station chilldown times at tol = 1e-5 sit 9 ms from the converged ones, against 98 ms with the watt bar alone. The watts decide on large ones: a 90 kW TT-WF step would pass the fraction with 800 W outside its fluid balance. A steady solve keeps the watt bar alone. At the tolerances steady models use, the inner residual of a large network sits at its round-off floor above `tol`, so the step can only take the soft exit, and the fraction asks for a settling the inner Newton does not hold: on an MRS radiator panel at 16 segments and tol = 3e-10 the fraction halves per outer down to 1e-6 while the inner residual rises from 1.2e-9 to 1.4e-7, and no panel certifies. A non-converged exit restores the outer iterate with the smallest scaled residual and reports it as converged only when that iterate passes the same two bars.

The gate judges the walls at the h map the fluid balances used. It does not also require that map to have settled. With that requirement as well, step 1 of `chilldown2p-n2-l6-ttwf-fluidfront`, which has more than one self-consistent state, lands on another state 7.9 K away. A correlation h that has no fixed point in the outer iteration (§3.3) still fails the gate: on the dry-out taper of `tests/closure_fluid_state.rs` under `closureFluidState: "current"` the outer iteration cycles with period 9, node f1's h alternating between 20 100 and 5 W/(m²·K), and every dry-out step runs to the cap and reports non-converged. `"lagged"` certifies every step of the same line.

At the saturated-liquid dome edge (§2) some steps have no reachable fixed point: the outer iteration either repeats an exact limit cycle or contracts until the inner Newton loses convergence, at every tolerance from 1e-5 to 1e-12 and relaxation from 0.3 to 0.9. Their best iterates leave 7 W to 230 kW of wall heat outside the fluid balances, and they report non-converged. Measured on the subcooled-LN₂ and subcooled-LH₂ rows of the NBS chilldown report (`docs/validation/chilldown-report.md`) and on the subcooled 76 K and NBS 61.74 and 74.97 psia builders (`crates/core/tests/examples_golden.rs`). On the six models of #89 the solid ties close to below 1e-6 of the conductor heat for `realFluid` helium and incompressible water at hA = 1e5 and 1e6 W/K. The ideal-gas tie closes to 4e-5, the closure of the same model tied to an ambient, set by the settle bar of the segregated temperature update.

## 4. Limitations

- The check is opt-in and off by default. The default path retains the pre-coupling certification-lag artifact (§1).
- Dome-edge steps without a reachable fixed point (§3.5) report non-converged; a run that contains one reports `converged: false`. The result does not say which steps failed. `stepResidualsScaled` flags only the stalled ones (above 0.01).
- Failing steps march on with best-residual compromise states. Their per-step energy non-closure (up to ~13–22 % worst-step) contaminates any energy budget while `certifyAfterCoupling` is on. Certifiable steps close to ~0.1 % per step.
- Momentum-row d/dh Jacobian entries use a frozen-μ convention (`mu.d ≡ 0` in the dual state path). At subcooled-liquid states the dropped μ term can dominate the true entry through a near-cancellation of the turbulent-friction ∂ρ/∂h and ∂μ/∂h terms. This is harmless where the momentum rows sit at the noise floor (Newton tolerates inexact Jacobians) but unbounded in general. Revisit a scoped FD treatment of μ if laminar-dominated or cancellation-prone regimes become important.
- The envelope-patience rule trades up to 14 extra outers on flat no-root grinds for correctness on slow descent. The tradeoff is bounded by the maxOuter cap.
- Reported convection `h` and `heatRate` are recomputed after the solve, so they do not exactly match the converged state. `solve_steady` builds its result conductors from a fresh `compute_conductor_h_map(ctx, res.state)` with no previous h map. This skips the `H_RELAX` under-relaxation the outer Picard loop applied, so `conductors[id].heatTransferCoeff` and the `heatRate` derived from it can sit a few percent above the values the solution was actually built on (measured ~2.3 % on a Dittus–Boelter conjugate model). Solid temperatures, node states and branch flows are consistent with the converged coupling. Only the convection conductor _report_ is refreshed. The reconstructed `h` is therefore `heatRate_of_the_series_conduction_path / (area · ΔT_solved)`, not the reported coefficient. Fixing this means plumbing the converged h-map out of the stepper into the result assembly.
