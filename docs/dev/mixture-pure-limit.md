# Mixture pure-limit conformance

`crates/core/tests/mixture_pure_limit.rs` (feature `pure-limit`) solves a
minimal network around every component kind three ways: on pure HEOS, and as a
`realMixture` of the same substance with helium at Y_He = 0, 1e-9 and 2e-9.
At Y_He = 0 the Dalton mixture is the pure substance, so every node state,
branch flow and component output must agree to 1e-9 relative (1e-12
absolute). Continuity at Y_He → 0 compares the step from 0 to 1e-9 with the
step from 1e-9 to 2e-9: a smooth first-order effect passes, a jump at 0⁺
fails. The six kinds validation refuses at a mixture node run through the
solver kernel without validation and compare node states and flows only.

Base: `release/0.5.3` at 3538463. 192 cases (kind × fluid × inlet), each steady
and transient; 46 pass or do not apply, 146 fail. Each failing case is an
`#[ignore = "pure-limit: <cause>"]` test.

## Matrix

A cell is `steady / transient` (one entry when both agree); `c:` gives the
continuity result when it differs from `ok`. `n/a`: the pure model itself
does not solve, or the kind has no real-fluid form (capillaryChannel needs an
incompressible fluid).

| Code | Meaning |
| --- | --- |
| ok | agrees |
| F | the mixture `(P, h)` flash does not converge (compressed liquid) |
| N | the mixture solve does not converge where the pure one does |
| Ecp | error: no c_p for a dome state read as vapor |
| Q | dome read as `vapor`, quality absent; conductivity, sound speed and Mach published where the pure two-phase state has none |
| L | gas above T_c below P_c labeled `supercritical` (pure: `vapor`) |
| M | a liquid labeled `vapor` once a trace gas is present |
| C | c_p in the dome: absent at Y_He = 0 (or about 1e35), about 1e11 J/(kg·K) at Y_He = 1e-9 |
| O | a component output of another shape (nozzle regime, thrust reported or not) |
| X*s* | numeric disagreement, worst relative size *s* |

| kind | fluid | liquid | x=0.05 | x=0.5 | x=0.95 | vapor | hot gas | supercritical |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| pipe | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | N / ok |
| pipe | N2O | ok c:M | Q c:N / Q,X1e-9 c:C | Q / Q c:C | Q / Q c:C |  |  |  |
| orifice | N2 | F | Q,X9e-3 c:X3e-4 / C,Q,X9e-3 c:C,X1e0 | Q,X1e-2 c:N / C,Q,X1e-2 c:C,X1e0 | Q,X2e-3 c:N / Q,X2e-3 c:C,X2e-3 | ok | L | ok |
| orifice | N2O | n/a / ok c:M | n/a / Q,X6e-4 c:C,X4e-5 | n/a / Q,X7e-4 c:C,X6e-4 | n/a / Q,X8e-5 c:C,X8e-5 |  |  |  |
| cavitatingVenturi | N2 | F | n/a | n/a | n/a | X1e0 | n/a | n/a |
| cavitatingVenturi | N2O | X1e0 c:M | n/a | n/a | n/a |  |  |  |
| resistance | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok |
| valve | N2 | F | Q,X4e-2 / Q,X4e-2 c:C | Q,X9e-2 / Q,X9e-2 c:C | Q,X1e-1 / Q,X1e-1 c:C | ok | L | ok |
| checkValve | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok c:N / ok |
| dynamicCheckValve | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok c:N / ok |
| reliefValve | N2 | F | Q / n/a | Q / n/a | Q / Q c:C | ok | L | ok |
| pump | N2 | F | Q | Q | Q | X1e-9 / ok | L,X2e-9 / L | n/a / ok |
| pump | N2O | N / ok c:M | N / Q | N / Q | Q c:N / Q |  |  |  |
| bend | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | N / ok |
| areaChange | N2 | F | N / n/a | N / n/a | F / n/a | ok / n/a | L / n/a | N / n/a |
| flowSource | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok |
| regulator | N2 | F | N / Q c:C | n/a / Q c:C | n/a / Q c:C | ok | L | ok |
| heatedPipe | N2 | F | Q,X4e-9 c:N / Q c:C | Q / Q c:C,X3e-8 | Q / Q c:C,X8e-8 | X2e-9 / ok | L | ok c:N / ok |
| heatedPipe | N2O | ok c:M | Q c:N / Q,X1e-9 c:C | N / Q c:C,X7e-9 | Q / Q c:C,X2e-8 |  |  |  |
| dpTable | N2 | F | N / Q c:C | N / Q c:C | Q / Q c:C | ok | L | ok |
| customResistance | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok |
| rectChannel | N2 | F | N | n/a | n/a | ok | L | N / ok |
| capillaryChannel | N2 | n/a | n/a | n/a | n/a | n/a | n/a | n/a |
| injector | N2 | F | Q,X1e-5 | Q,X9e-5 | Q,X2e-4 | X1e-2 / X2e-2 | L | ok |
| injector | N2O | ok c:M | n/a / Q,X6e-8 | Q,X3e-7 | Q,X6e-7 / Q,X1e-6 |  |  |  |
| nozzle | N2 | F | N / O,Q,X3e-8 c:C,O | O,Q c:O / O,Q c:C,O | O,Q c:O / O,Q c:C,O | O c:O | L c:O | O c:O |
| heatExchanger | N2 | F | N / C,L,Q c:X1e0 | N | Ecp / N | L | L | N / L |
| turbine | N2 | F | Q | Q | Q | ok | L | ok |
| compressor | N2 | n/a | n/a / Q | n/a / Q | n/a / Q | n/a / L | L c:N / L | ok c:N / ok |
| userComponent | N2 | F | Q / Q c:C | Q / Q c:C | Q / Q c:C | ok | L | ok |

## Root causes

**Dome report (Q, 73 cases).** `MixtureState::phase`
(`fluids/real_mixture.rs:634`) reports `Vapor` for a single component in
its dome, `MixtureAtComposition::state_ph` sets `quality: None` (:1432),
and the adapter declares `two_phase: false`, `saturation: false` (:1309,
:1311). The pure state publishes no conductivity or sound speed in the dome;
the adapter publishes both (:1476). Every kind with a two-phase inlet shows
it. Alone it moves no state value: the node P, T, ρ, h and ṁ agree.

**Phase label above T_c (L, 26 cases).** `pc_phase` maps
`Phase::SupercriticalGas` to `Supercritical` (`real_mixture.rs:506`); the
pure fluid maps it to `Vapor` (`fluids/real_fluid/mod.rs:185`). A one-line
inconsistency. No component reads it at these states.

**Mixed-phase label (M, 6 cases).** With a trace gas a liquid reports `Vapor`
(`real_mixture.rs:634`, the phases of the present components differ). The
steady orifice pressure-drop bound reads it
(`solver/step/globalization.rs:255`) and limits a liquid node as a gas.

**c_p in the dome (C, 53; Ecp, 2).** `MixtureState::cp` is `None` where
(∂p/∂ρ)_T = 0 and finite (1e11 J/(kg·K) and up) once a second component makes
it non-zero; at Y_He = 0 round-off sometimes leaves it near 1e35.
`state_cp` (`solver/kernel.rs:219`) returns +∞ for a missing c_p only when
the phase is `TwoPhase`, so a dome state read as vapor falls through to
`cp(P, T)`, which fails (heatExchanger x = 0.95 steady, and its transient
non-convergence). The heated pipe chooses its dome closure on the same two
signals (`components/heated_pipe.rs:178`), so its result kinks at Y_He = 0⁺
(3e-8 to 8e-8).

**Restriction flow law (orifice, valve: X 2e-3 to 1.3e-1).**
`two_phase_restriction_inlet` (`solver/kernel.rs:125`) needs
`capabilities().two_phase` and a quality in (0, 1), so a mixture node never
takes the HEM law (orifice `kernel.rs:2101`, valve `kernel.rs:2118`). The
compressible row then takes κ from `orifice_kappa`, which reads a sound speed
at (P, T) (`components/orifice.rs:96`, `kernel.rs:2302`): a PT state inside
the dome is degenerate, so the result also jumps at Y_He = 0⁺ (up to 100 % in
the reported c_p, 2.5e-4 in ΔP).

**No vapor pressure (cavitatingVenturi, injector: X up to 1.0).** The venturi
returns ṁ = 0 without `capabilities().saturation`
(`components/cavitating_venturi.rs:54`, `kernel.rs:2352`). The injector's
Dyer model needs P_v = P_sat(T₁) (`components/injector.rs:109-112`); the
adapter has no saturation curve and reports T_c = ∞ (`real_mixture.rs:1360`),
so Dyer falls back to SPI (:82): 1e-2 in ṁ for N₂ vapor, 1e-5 to 2e-4 for N₂
two-phase.

**Sound speed in the dome (nozzle: O).** The normal-shock test uses the exit
sound speed (`components/nozzle.rs:363`). A pure two-phase exit has none and
the nozzle reports `overExpanded`; the mixture publishes one and reports
`shockInNozzle`, which withholds thrust. This happens from vapor and
supercritical chambers too, since the expansion ends in the dome. The
critical-flow search also switches from the golden search to the sonic root
(`components/isentrope.rs:146`), 3e-8 apart. At Y_He = 1e-9 the `(P, s)`
flash fails at the search floor and the nozzle record drops out of the result
(`solver/derived_properties.rs:394` discards the error).

**Mixture solve fails in the dome (N in a two-phase column, 19 cases).** The
solver's dome machinery keys on the same flags and labels:
`any_two_phase_node` (`solver/step/outer_loop.rs:395`), `any_dome_fluid`
(`solver/step/attempt_setup.rs:132`), the dome-exit restart
(`solver/step/retry_cascade.rs:282`), the two-phase finite-difference step
(`kernel.rs:3687`). The mixture Newton leaves the dome and stalls with a
residual of 1e5 to 1e7. Not traced further.

**Stall at the bar (N in a single-phase column, 11 cases; X at 1e-9, 7
cases).** The mixture state agrees with the pure one to 1e-11, and the
residual stops at 1.2e-10 to 1.9e-10 against the 1e-10 bar, where the pure
solve reaches 4e-11 to 9e-11 (pipe, bend, rectChannel, heatExchanger
supercritical). A few ṁ agree only to 1e-9 to 4e-9 relative, at the solve
tolerance. Not a phase question.

**Compressed-liquid flash (F, 23 cases).** `DaltonMixture::state_ph` does not
converge from its default seed at N₂ 1 MPa, 80 K. It hides every N₂ liquid
case; N₂O liquid at 5 MPa, 270 K stands in and passes the pure limit for pipe,
orifice, heated pipe and injector.

## The refused kinds

- **cavitatingVenturi**: ṁ = 0 at every applicable inlet. Needs a vapor
  pressure.
- **injector**: Dyer degrades to SPI. Needs a vapor pressure and T_c.
- **pump, turbine, compressor**: node states and flows agree in every
  single-phase inlet up to L and the solve tolerance; two-phase inlets show
  only Q. Their power and map outputs were not compared (kernel path). The
  N₂O pump steady does not converge as a mixture.
- **capillaryChannel**: no real-fluid form.
