# Mixture pure-limit conformance

`crates/core/tests/mixture_pure_limit.rs` solves a minimal network around
every component kind three ways: on pure HEOS, and as a `realMixture` of the
same substance with helium at Y_He = 0, 1e-9 and 2e-9. At Y_He = 0 the
Dalton mixture is the pure substance, so every node state, branch flow and
component output must agree to 1e-9 relative (1e-12 absolute). Continuity at
Y_He → 0 compares the step from 0 to 1e-9 with the step from 1e-9 to 2e-9: a
smooth first-order effect passes, a jump at 0⁺ fails. The three kinds
validation refuses at a mixture node (pump, compressor, capillary channel)
run through the solver kernel without validation and compare node states and
flows only.

192 cases (kind × fluid × inlet), each steady and transient. 153 pass or do
not apply; 26 of them pass with the trace-gas report of a liquid (`J`). 39
fail. The passing cases run in the fast tier (5.6 s), except 26 two-phase
cases of 5 s or more, ignored as slow. The orifice and valve at x = 0.05
take about 5 minutes each, past the slow tier's 300 s timeout, and are
compiled with the `pure-limit` feature only: their mixture transients take
70–120 s where the pure fluid's take 2 s, in the HEM law's (P, s) flashes. The failing cases are
`#[ignore = "pure-limit: <cause>"]` tests compiled with the `pure-limit`
feature. Commands: [docs/testing-slow.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/testing-slow.md).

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
| Q | a quality that differs numerically (heatedPipe N₂O x = 0.5, 2.4e-8) |
| X*s* | numeric disagreement, worst relative size *s* |

| kind | fluid | liquid | x=0.05 | x=0.5 | x=0.95 | vapor | hot gas | supercritical |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| pipe | N2 | ok c:J | ok | ok | ok | ok | ok | N / ok |
| pipe | N2O | N / ok c:J | ok / X1e-9 | ok | ok |  |  |  |
| orifice | N2 | ok c:N / ok c:X3e-6 | ok | ok | ok | ok | ok | ok c:N / ok |
| orifice | N2O | n/a / ok c:X2e-5 | n/a / X1e-9 | n/a / ok | n/a / ok |  |  |  |
| cavitatingVenturi | N2 | ok c:J | n/a | n/a | n/a | ok | n/a | n/a |
| cavitatingVenturi | N2O | ok c:J | n/a | n/a | n/a |  |  |  |
| resistance | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| valve | N2 | ok c:N / ok c:X9e-1 | ok | ok | ok | ok | ok | ok |
| checkValve | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| dynamicCheckValve | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| reliefValve | N2 | ok c:J | ok / n/a | ok / n/a | ok | ok | ok | ok |
| pump | N2 | N / ok c:J | ok | ok | ok | X1e-9 / ok | X2e-9 / ok | n/a / ok |
| pump | N2O | N / ok c:J | N / ok | ok | ok c:N / ok |  |  |  |
| bend | N2 | ok c:J | ok | ok | ok | ok | ok | N / ok |
| areaChange | N2 | ok c:J | N / n/a | N / n/a | N / n/a | ok / n/a | ok / n/a | ok c:N / n/a |
| flowSource | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| regulator | N2 | ok c:J | N / ok | n/a / ok | n/a / ok | ok | ok | ok |
| heatedPipe | N2 | ok c:J | N / ok c:X5e-9 | ok c:N / ok | ok c:N / ok | X2e-9 / ok | ok | ok |
| heatedPipe | N2O | ok c:J | ok c:N / X1e-9 | Q,X1e-7 c:N / ok | ok |  |  |  |
| dpTable | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| customResistance | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| rectChannel | N2 | ok c:J | ok c:J / N | n/a | n/a | ok | ok | N / ok |
| capillaryChannel | N2 | n/a | n/a | n/a | n/a | n/a | n/a | n/a |
| injector | N2 | ok c:J | ok / X4e-7 | ok / X1e-9 | X1e-8 / ok | ok | ok | ok |
| injector | N2O | ok c:J | n/a / X5e-8 c:X5e-7 | X8e-9 / X4e-8 | X2e-9 / X1e-9 |  |  |  |
| nozzle | N2 | X3e-7 c:J | N / X3e-8 | ok | ok | ok | ok | ok |
| heatExchanger | N2 | ok c:J | ok | ok | ok | ok | ok | ok |
| turbine | N2 | ok c:J | ok | X5e-9 / ok | ok | ok | ok | ok |
| compressor | N2 | n/a | n/a / ok | n/a / ok | n/a / ok | n/a / ok | ok c:N / ok | ok c:N / ok |
| userComponent | N2 | ok c:J | ok | ok | ok | ok | ok | ok |

## Causes of the 39 failing cases

| Cause | Cases |
| --- | --- |
| Mixture solve stalls at the 1e-10 bar, at the rounding of its Pa rows (#97) | 16 |
| Differs at the solve tolerance | 16 |
| Steady mixture solve does not converge in the dome | 6 |
| A trace-gas liquid takes the HEM law, which jumps at Y_He = 0⁺ (#92) | 3 |
| Transient mixture step does not converge in the dome | 1 |
| Choked at the bubble point, where G* is resolved to the search width | 1 |

A case can have two causes; each counts once per cause.

**Stall at the bar (16).** The residual stops at 1.0e-10 to 6.7e-9 against
the 1e-10 bar. One ulp of a pressure is 1.2e-10 Pa at 1 MPa and 9.3e-10 Pa at
5 MPa, the level of the supercritical and two-phase reservoirs, so the bar is
below the rounding of the Pa rows; the pure solve meets it on its decoupled
path, the mixture's coupled (P, h, Y) Newton does not.
`validate::solver_settings::REAL_FLUID_MIN_TOLERANCE` is 1e-9 for this
reason. Pump, compressor and the supercritical columns.

**Solve tolerance (16).** Pressure drops and flows differ by 1e-9 to 4e-7
relative where the node pressures agree to 1e-10: a drop is a difference of
two pressures, each to the solve tolerance (injector at 92 Pa, 3e-5 Pa
apart). The heated pipe with N₂O at x = 0.5 moves its dome node pressure by
7.6e-8 relative within the energy rows' tolerance.

**Dome (7).** The steady mixture solve of areaChange (x = 0.05, 0.5, 0.95),
the regulator, the heated pipe and the nozzle at x = 0.05 stops with a
residual of 1e-2 to 4e5. The pure solve converges on its decoupled path; the
mixture's energy is always coupled to its species rows
(`SolverContext::coupled_energy`). The pure areaChange at x = 0.5 with
`kineticEnergy`, which also couples it, does not converge either. The
rectChannel transient at x = 0.05 fails a step. Not traced further.

**Trace-gas HEM (3).** A liquid with Y_He = 1e-9 is two-phase, so an orifice
or valve it feeds takes the homogeneous-equilibrium law instead of the
liquid row: a jump of 3e-6 (N₂) and 2e-5 (N₂O) in ΔP, 0.93 in the valve's
first-step ΔP. Steady, the HEM law at a small drop cancels h₀ − h(P, s) over
1e5 J/kg for 100 J/kg, and its row resolves to 3e-8 Pa, above the bar.

**Bubble-point choke (1).** The nozzle fed by liquid N₂ chokes where its
isentrope enters the dome. G has a kink there, and the golden search finds
it to 1e-9 in p; pure and mixture land 1e-8 apart in p*, 1.3e-7 in G*. The
isentrope states agree to 1e-14.

## The refused kinds

- **pump**: stalls at the bar at every liquid and N₂O dome inlet, 1e-9 at
  the vapor inlets. Refused.
- **compressor**: the continuity runs stall at the bar above T_c. Refused.
- **capillaryChannel**: no real-fluid form.

The cavitating venturi, the injector and the turbine are supported at a
mixture node. The venturi and the turbine pass but for the turbine's 5e-9 in
ΔP at x = 0.5; the injector differs at the solve tolerance in the dome.

## Before

At the merge base (3809c30) 146 of the 192 cases failed: dome read as vapor
without quality (Q, 74), c_p in the dome (C, 52), a liquid labeled vapor
with a trace gas (M, 29), stalls and dome failures (N, 28), gas above T_c
labeled supercritical (L, 27), numeric (X, 24), component output shape (O,
7), the compressed-liquid flash (F, 1) and a missing c_p (Ecp, 1). Six kinds
were refused, the venturi gave ṁ = 0 and the injector fell back to SPI.
