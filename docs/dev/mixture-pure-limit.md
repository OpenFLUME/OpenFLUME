# Mixture pure-limit conformance

`crates/core/tests/mixture_pure_limit.rs` solves a minimal network around
every component kind three ways: on pure HEOS, and as a `realMixture` of the
same substance with helium at Y_He = 0, 1e-9 and 2e-9. At Y_He = 0 the
Dalton mixture is the pure substance, so every node state, branch flow and
component output must agree to the bar two converged solutions share (below).
Continuity at Y_He → 0 compares the step from 0 to 1e-9 with the step from
1e-9 to 2e-9: a smooth first-order effect passes, a jump at 0⁺ fails. The
two kinds validation refuses at a mixture node (compressor, capillary
channel) run through the solver kernel without validation and compare node
states, flows and the compressor's reported performance.

At Y_He = 0 no node holds helium and no node of pure helium joins the
network, so helium has no mass-fraction column and its Y is 0.0 exactly
(`solver::mixture::present_components`). The mixture run at Y_He = 0 is the
run of a `realMixture` of the substance alone, bit for bit: the Dalton flash
and transport of one component, on the mixture's coupled energy path.

192 cases (kind × fluid × inlet), each steady and transient. 176 pass or do
not apply; 25 of them pass with the trace-gas report of a liquid (`J`). 16
fail. The passing cases run in the fast tier (20 s), except 27 two-phase
cases of 5 s or more, ignored as slow. The orifice and valve at x = 0.05
take about 5 minutes each, past the slow tier's 300 s timeout, and are
compiled with the `pure-limit` feature only: their mixture transients take
70–120 s where the pure fluid's take 2 s, in the HEM law's (P, s) flashes.
The failing cases are `#[ignore = "pure-limit: <cause>"]` tests compiled with
the `pure-limit` feature. Commands:
[docs/testing-slow.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/testing-slow.md).

## The bar

Every case solves at `settings.tolerance` = `REAL_FLUID_MIN_TOLERANCE` =
1e-9, the smallest steady tolerance the real-fluid path can certify: its
momentum rows are in pascals, and one rounding step of a pressure at 1–5 MPa
is 1e-10 to 1e-9 Pa. The comparison bar of a solved quantity is the largest
relative difference two solutions certified at that tolerance can have under
the solver's convergence rule
([docs/solver-convergence.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/solver-convergence.md)).
Each solution meets the rule on its own, so the two differ by up to twice
one allowance.

- **Mass.** A steady real-fluid solve certifies the raw residual,
  ‖R‖₂ < tol, so every node mass row closes to tol kg/s, and a flow is
  fixed to a_m = tol/ṁ_ref relative, ṁ_ref the case's smallest branch flow.
  A transient step certifies each node's mass imbalance to 1e3·tol of the
  flow through it: a_m = 1e3·tol.
- **Energy.** The outer loop certifies when the per-outer change of every h
  is below `fluid_tol` = 1e7·tol J/kg (1e6·tol with a node in the dome); the
  segregated steady energy update of the pure fluid is held to that alone.
  A transient step certifies its energy rows to 1e4·1e3·tol W on the
  scaled residual's power floor, an enthalpy of that over ṁ_ref. a_h is the
  larger, over 1e5 J/kg.

The compared quantities are at most quadratic in the flow (a drop and a
dynamic pressure ∝ ṁ²) and first order in h, so the bar is
2·max(2·a_m, a_h). At ṁ_ref = 5 g/s it is 8e-7 steady and 4e-5 transient;
at 0.14 kg/s, 2e-7 and 4e-6. The fixed states of boundary nodes, the same
property evaluations at the same (P, T) on both sides, stay at 1e-9. Before,
every case solved at 1e-10, below the floor, and compared at 1e-9.

The transient bar is coarse because the scaled residual judges energy rows
against 1e4 W. Disagreements below it pass: the trace-gas HEM jump of the
orifice fed by liquid N₂, 3e-6 in the transient drop, does not show
(the case still fails steady).

## Matrix

A cell is `steady / transient` (one entry when both agree); `c:` gives the
continuity result when it differs from `ok`. `n/a`: the pure model itself
does not solve, or the kind has no real-fluid form (capillaryChannel needs an
incompressible fluid).

| Code | Meaning |
| --- | --- |
| ok | agrees |
| J | continuity holds but for the report of a liquid that a trace gas makes two-phase: `twoPhase`, quality Y_He, no conductivity, sound speed or Mach number (designed, #92) |
| N | the mixture solve does not converge where the pure one does |
| X*s* | numeric disagreement above the bar, worst relative size *s* |

| kind | fluid | liquid | x=0.05 | x=0.5 | x=0.95 | vapor | hot gas | supercritical |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| pipe | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| pipe | N2O | ok c:J | ok | ok | ok |  |  |  |
| orifice | N2 | ok c:N / ok c:J | ok | ok | ok | ok | ok | ok |
| orifice | N2O | ok c:N / ok c:X2e-5 | ok | ok | ok |  |  |  |
| cavitatingVenturi | N2 | ok c:J | n/a | n/a | n/a | ok | n/a | n/a |
| cavitatingVenturi | N2O | ok c:J | n/a | n/a | n/a |  |  |  |
| resistance | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| valve | N2 | ok c:N / ok c:X9e-1 | ok | ok | ok | ok | ok | ok |
| checkValve | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| dynamicCheckValve | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| reliefValve | N2 | ok c:J | ok / n/a | ok / n/a | ok | ok | ok | ok |
| pump | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| pump | N2O | ok c:J | ok | ok | ok |  |  |  |
| bend | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| areaChange | N2 | ok c:J | N / n/a | N / n/a | N / n/a | ok / n/a | ok / n/a | ok / n/a |
| flowSource | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| regulator | N2 | ok c:J | ok c:N / ok | n/a / ok | n/a / ok | ok | ok | ok |
| heatedPipe | N2 | ok c:J | ok c:N / ok | ok c:N / ok | ok c:N / ok | ok | ok | ok |
| heatedPipe | N2O | ok c:J | ok | ok | ok |  |  |  |
| dpTable | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| customResistance | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| rectChannel | N2 | ok c:J | ok c:J / ok c:N | n/a | ok / n/a | ok | ok | ok |
| capillaryChannel | N2 | n/a | n/a | n/a | n/a | n/a | n/a | n/a |
| injector | N2 | ok c:J | N / ok | ok | ok | ok | ok | ok |
| injector | N2O | ok c:J | ok | ok | ok |  |  |  |
| nozzle | N2 | X3e-7 c:J / ok c:J | N / ok | ok | ok | ok | ok | ok |
| heatExchanger | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| turbine | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| compressor | N2 | ok c:J / n/a | n/a / ok | n/a / ok | n/a / ok | ok | ok c:N / ok | ok c:N / ok |
| userComponent | N2 | ok c:J | ok | ok | ok | ok | ok | ok |

## Causes of the 16 failing cases

| Cause | Cases |
| --- | --- |
| Steady mixture solve does not converge in the dome (#92) | 7 |
| A trace-gas liquid takes the HEM law, which jumps at Y_He = 0⁺ (#92) | 3 |
| Steady run at Y_He = 1e-9 stops just above the 1e-9 tolerance (#97) | 3 |
| Compressor at Y_He = 1e-9 above T_c, steady, does not converge | 1 |
| Transient mixture step does not converge in the dome (#92) | 1 |
| Choked at the bubble point, where G* is resolved to the search width | 1 |

**Dome (8).** At Y_He = 0 the steady mixture solve of areaChange
(x = 0.05, 0.5, 0.95), the injector and the nozzle at x = 0.05 stops with a
residual of 1e-2 to 2e5. The regulator and the heated pipe at x = 0.05
converge at Y_He = 0 and stop at Y_He = 1e-9 with 3.8e5 and 2.7e5, and the
rectChannel transient at x = 0.05 fails a step at Y_He = 1e-9. The pure
solve converges on its decoupled path; the mixture's energy is always
coupled to its species rows (`SolverContext::coupled_energy`), and at
Y_He = 0 the mixture solve is that of the substance alone on that path.

**Trace-gas HEM (3).** A liquid with Y_He = 1e-9 is two-phase, so an orifice
or valve it feeds takes the homogeneous-equilibrium law instead of the
liquid row. Transient, the drop jumps by 2.1e-5 (N₂O) and 0.93 in the
valve's first step, above the bar; the N₂ orifice's 3e-6 is below it.
Steady, the HEM law at a small drop cancels h₀ − h(P, s) over 1e5 J/kg for
100 J/kg, and its row stops at 2.6e-8, 1.7e-8 and 6.7e-9 against 1e-9.

**Stall at the tolerance (3).** The steady runs at Y_He = 1e-9 of the heated
pipe at x = 0.5 and 0.95 and the compressor at 5 MPa stop at 1.3e-9, 1.6e-9
and 1.9e-9. Y_He = 0 converges.

**Compressor above T_c (1).** At 1 MPa and 200 K the steady run at
Y_He = 1e-9 stops at a residual of 3.5; Y_He = 0 and the transient agree.

**Bubble-point choke (1).** The nozzle fed by liquid N₂ chokes where its
isentrope enters the dome. G has a kink there, and the golden search finds
it to 1e-9 in p; pure and mixture land 2.8e-7 apart in specific impulse
against a steady bar of 2.0e-7. The isentrope states agree to 1e-14.

## The refused kinds

- **compressor**: two of its steady runs at Y_He = 1e-9 above T_c do not
  converge (above). Refused. Its node states, flows and reported performance
  agree at Y_He = 0 in every other case.
- **capillaryChannel**: no real-fluid form.

The pump is supported at a mixture node: every case passes. The turbine,
compressor and pump read the inlet at the iterate's composition
(`tests/mixture_turbomachines.rs`).

## Before

At aa3d274 helium kept its mass-fraction column at Y_He = 0, and 16 cases
failed. The steady rectChannel solve fed by liquid N₂ left 5.9e-15 of
helium at its outlet node, above the f64::EPSILON guard of
`project_free_fractions`, and the property layer read the liquid as a
trace-gas two-phase state (`M, O`). Absent helium has no column, and the
case passes (16 fail after, with the injector below). Three other cells
moved:

- The regulator and the heated pipe at x = 0.05 stopped at Y_He = 0 with
  3.8e5 and 2.7e5, and the rectChannel transient at x = 0.05 failed a step
  there; all three converge at Y_He = 0 and fail at Y_He = 1e-9.
- The steady injector at x = 0.05 converged in 45 Newton iterations and
  stops at 2.9. Its helium column held Y_He = 0 at every iterate and was
  evaluated off 0 only at its finite-difference steps of 1e-6, so the
  difference is the Newton path of the system with the column. A
  `realMixture` of nitrogen alone stops at the same 2.9 at aa3d274 too.
- The residuals of the areaChange cases at Y_He = 0 are 4.4, 8.1 and 1.9e5
  (3.5e5, 3.4e5 and 11 with the column).

At the merge base (7ccaf99), solving at 1e-10 and comparing at 1e-9, 39
cases failed: 16 stalled at the 1e-10 tolerance (#97), 16 differed at the
solve tolerance, 7 did not converge in the dome, 3 took the trace-gas HEM
law, 1 choked at the bubble point. The pump was refused for its stalls. At
3809c30, before the mixture conformance work, 146 failed.
