# Verification record: 0.5.0 against 0.4.1

0.4.1 is the last TypeScript release. Its last commit, `cfe6a47`, carries the
tag `last-typescript`. The Rust implementation keeps the algorithms,
constants, tolerances, iteration order and fallback chains of that tree. This
record lists what the Rust code is compared against, at what bar, where its
results differ from 0.4.1 and why. Every comparison runs from the repository;
the commands are in [section 6](#6-reproduce).

## 1. Verification tiers

| tier | compared | where | bar | measured |
|---|---|---|---|---|
| TS → HEOS solver parity | Rust solver on HEOS against the TypeScript solver on `coolprop-wasm`, every shipped example and golden builder, steady and transient, every result field and the iteration counts | `crates/core/tests/examples_golden.rs`, goldens in `crates/core/tests/golden/` | analytic 5e-11 relative; real fluid about 2× the measured deviation per case, never below 2e-11 | 27 of 36 analytic cases bit-identical, worst 1.75e-11; real-fluid worst 6.6e-8 |
| HEOS → CoolProp | `openflume-heos` against CoolProp reference tables, cell by cell, with the phase flag and error behavior | `crates/heos/tests/reference*` | 1e-9 single-phase and Helmholtz derivatives; 1e-8 saturation, flashes and transport | 985,790 of 1,046,093 cells compared numerically, worst regular cell 9.31e-9 |
| tabular → HEOS | every real-fluid example and builder solved on both backends, every result field | `crates/core/tests/tabular_vs_heos.rs` | about 2× the measured deviation per case | worst 7.7e-5 (ParaHydrogen conductivity near 23.47 K) |
| Dalton mixture → closed forms and pure HEOS | `fluids::real_mixture` against the pure component on HEOS, the ideal-gas limit, Dalton's partial pressures, and finite differences of the same model (He with N₂, N₂O, O₂, p-H₂; single phase and with a fogged component) | `crates/core/tests/real_mixture.rs` | pure limit at (ρ, T) bit-identical, (P, h) flash 1e-9 against `RealFluid`; ideal gas 1e-5; partial pressures 1e-10; (ρ, T, Y) partials 1e-7 and flash partials 1e-6 of their scale | partials worst 1.2e-9 (c_p against FD of the (P, T) state); flash partials worst 1.1e-9 |
| Dalton mixture → GERG-2008 (cross-term envelope) | `DaltonMixture` (ρ, h) at (P, T, Y) against GERG-2008 (Kunz & Wagner 2012) on CoolProp 7.2.0's HEOS mixture backend over the same pure-fluid equations, binary parameters Kunz-JCED-2012 with no departure function (He–N₂ β_T 1.4433, γ_T 1.4718, β_v 1.0315, γ_v 0.9326; He–O₂ and He–H₂ all 1); He–H₂ is normal hydrogen, CoolProp has no helium–parahydrogen pair. Grid `tools/gerg-mixture-reference.py`: ullage over LN₂ (80–100 K, 1.5–10 bar), LOX (90–100 K, 3–5 bar), LH₂ (20–40 K, 1.5–3.5 bar) and a warm class (250–350 K, 1–200 bar), 4 helium fractions; 54 states two-phase (tangent-plane test) or liquid are not compared | `crates/core/tests/gerg_envelope.rs` | a recorded finding, not a pass bar: the maxima are pinned to 2 significant digits. Anchors: pure limit 1e-8 relative in ρ and h; 1 Pa 1e-6 relative | max \|Δρ/ρ\| ≤ 50 bar / > 50 bar (at 200 bar, 250 K): He–N₂ 2.8 % / 12 %, He–O₂ 3.0 % / 14 %, He–H₂ 1.6 % / 5.9 %; cryogenic ullage boxes He–N₂ 2.8 %, He–O₂ 1.3 %, He–H₂ 1.6 %. Max \|Δh\| ≤ 50 bar / > 50 bar: He–N₂ 3.7 / 18 kJ/kg, He–O₂ 4.1 / 19 kJ/kg, He–H₂ 12 / 50 kJ/kg; cryogenic boxes 3.2, 1.3, 2.3 kJ/kg. Anchors: pure limit 9.6e-14 (ρ), 2.3e-15 (h); 1 Pa 6.2e-8 |
| Dalton mixture in the network solvers | `realMixture` nodes in steady and transient solves: per-step species balances of a closed He-into-N₂ fill and of He pressurizing a draining N₂O tank, a Y = (0, 1) mixture tank against the pure HEOS N₂ blowdown, a steady He + Ar mixing node against Y = ṁ-weighted and Σṁh closure on the pure HEOS inlet enthalpies, a He–Ar–N₂ mixture whose argon nothing supplies against the He–N₂ mixture (steady and transient, argon listed between and last), and the hybrid Jacobian against finite differences | `crates/core/tests/real_mixture_network.rs` | species 1e-10 (N₂) and 1e-9 (N₂O) of the step's throughput; pure limit 1e-9 relative in P, T, ρ, ṁ; Y 1e-9 absolute, h 1e-9 relative; Jacobian 1e-4 relative on every column; an absent component bit-identical, its Y 0 exactly | species worst 5.2e-12 (N₂) and 2.0e-11 (N₂O); pure limit worst 6.9e-14; absent argon bit-identical in every result and in the Jacobian; Y and h exact; ideal-gas mixing temperature 0.017 K from the closed form against a 0.32 K real-gas departure bound |
| Dalton mixture at the dome edge of a component | the (ρ, T, Y) partials of an N₂O-bearing mixture 2.4e-5 outside N₂O's saturated-vapor and 1.2e-4 inside its saturated-liquid density at 293 K, against the in-dome limit; the hybrid Jacobian of the He-into-N₂O tank at both edges against central finite differences at small steps (1 Pa, 1e-7 kg/s, 0.1 J/kg, 1e-8) that keep each component's phase | `crates/core/tests/real_mixture.rs`, `crates/core/tests/real_mixture_network.rs` | partials 1e-7 of their natural scale; Jacobian 1e-5 relative on the mass, energy and species rows; production FD 5e-3 (h columns) and 1e-3 (Y columns) of the small-step reference | partials worst 1.1e-8; Jacobian h columns 2.5e-3, Y columns 2.0e-4 |
| Dalton mixture through heated pipes, heat exchangers and nozzles | a heated pipe, a lumped and a segmented exchanger, and a nozzle fed from a mixture node: Y = (0, 1) against the same network on pure HEOS N₂; the mixture's own c_p and counterflow effectiveness; both balances of the segmented exchanger; the nozzle at the chamber's current composition; a heated pipe fed inside nitrogen's dome against UA·(T_w − T_sat), the steady energy balance and pure HEOS N₂, and its heat as helium vanishes from the fog; the hybrid Jacobian against finite differences, at a dome inlet against central differences on the dome h columns | `crates/core/tests/real_mixture_components.rs` | pure limit 1e-9 relative in P, T, ρ and 2e-10 kg/s in ṁ (twice the steady bar); dome limit 1e-12 relative of Q at the component, 1e-9 in the network; fog within 5·Y_He relative of the limit (first-order Clausius–Clapeyron estimate 3.9·Y_He); Jacobian 1e-4 relative, 5e-2 on pure-node h columns, plus 1.5× the frozen-viscosity bound of `analytic_jacobian.rs` | all within their bars |
| Dalton mixture through restrictions fed inside a dome | an `orifice` and a `valve` fed by a mixture node with nitrogen inside its dome: the homogeneous-equilibrium flux (Dyer et al., AIAA 2007-5702, eq. 29) of the Dalton adapter at Y = (0, 1) against pure HEOS N₂ at 2.2 bar, quality 0.2 and 0.5, into 1 bar (choked) and 2 bar; the steady network at Y_He = 0 against pure HEOS N₂; a transient He–N₂ fog tank (Y_He 3e-3 and 1e-3, 2.2 bar, 84 K) against the law at each published (P, h, Y); the flux as helium vanishes from the fog; the hybrid Jacobian against finite differences, central on the dome h and Y columns | `crates/core/tests/real_mixture_components.rs` | law pure limit 1e-9 relative; network pure limit 1e-9 relative in P, T, ρ, 2e-10 kg/s in ṁ, and ṁ against the pure law 1e-9; fog tank 1e-9 relative; |G/G₀ − 1| < 10 Y_He with the gap shrinking by more than 100 over three decades; Jacobian as the row above | law pure limit worst 1.2e-13; slope of the gap 4.4 (1 bar) and 4.9 (2 bar) per unit Y_He, constant to 1 % from Y_He 1e-3 to 1e-6 |
| Dalton mixture flashes in compressed liquid | (P, h), (P, s) and (P, u) flashes from the default seed of subcooled N₂ (2.1 bar at 84 K and 70 K, 1.2 bar at 65 K) and N₂O (2 bar at 190 K, 1 bar at 183 K) with Y_He 0, 1e-6, 1e-3, against the (P, T) state and, at Y_He = 0, pure HEOS's (P, h) flash; a repeated flash after others bit-identical | `crates/core/tests/real_mixture.rs` | round trip 1e-10 relative in T and ρ, P to the flash bar 1e-13 · max(1, ρ (∂p/∂ρ)_T/P); pure limit 1e-9 relative in T and ρ | round trip worst 7.7e-14 (T), 6.1e-14 (ρ); pure limit worst 1.2e-14 (T), 4.0e-15 (ρ) |
| Heated pipe through the saturation dome | `heatedPipe` heat along a path that starts in, enters or crosses the dome of HEOS N₂ at 2 bar: the closed form per region written out in the test and an RK4 march of ṁ dh/dx = (UA/L)(T_w − T(h)) at 2e5 steps; continuity at h_f and h_g ± 1e-3 J/kg, boiling and condensing; continuity in ṁ where the outlet reaches h_g; ṁ → 0 from a dome inlet against ṁ (h_∞ − h_in); single-phase paths against the effectiveness-NTU law; forward-mode derivatives of `path_heat` against central differences at 1e-6 relative steps, 1e-3 from each region change; a drying pipe network on pure N₂ and on a Y = (0, 1) He–N₂ mixture | `crates/core/tests/heated_pipe_dome.rs` | closed form 1e-13 relative (1e-14 in the dome); RK4 1e-7; edges 1e-7; ṁ → 0 1e-12; single-phase bit for bit; derivatives 1e-6 relative; network ṁΔh = Q and energy closure 1e-9; pure limit 1e-9 relative in P, T, ρ, h, 2e-10 kg/s in ṁ | all within their bars; the 120 example runs (both modes, both backends) are bit-identical to 3538463 |
| Dalton mixture ullage behind a diaphragm | He into a He–N₂ ullage that expels a liquid across a massless diaphragm, against RK4 of the lumped ODE on the same Dalton model (mixture-tank report) | `crates/validation/tests/mixture_tank.rs` | 1e-3 relative on P, T, V and outflow at dt = 0.01 s; error ratio 2 ± 0.1 between dt = 0.02 and 0.01 s; Y_He 1e-10 | 1.44e-4 (P); ratio 2.00; Y_He 9e-14 |
| Two-zone tank → equilibrium and adiabatic limits | a saturated N₂O tank drained of liquid against a lumped node with a liquid `draw` and RK4 of the equilibrium tank ODE on HEOS; a heated tank at h = 1e5–1e8 W/(m²·K) against the lumped tank; an adiabatic ullage compressed by liquid inflow against its HEOS isentrope | `crates/core/tests/tanks.rs` | lumped node 1e-8 relative in P; equilibrium ODE first order in Δt; heated gap ratio within 2 % of 10 per decade of h from 1e6; isentrope 2e-4 at Δt = 0.025 s and error ratio 2 ± 5 % | lumped node within the solve tolerance (1e-9); heated gap 1.5e-7 at h = 1e8, ratios 8.99, 9.89, 9.99 |
| Two-zone tank closures, stops and Jacobian | per-step tank mass and energy with surface exchange, gas ingestion at the lower fill limit and the upper stop; wall films with the wall energy; band conductances at the wetted fraction; analytic Jacobian of the tank columns, the blended outlet and the liquid head against finite differences; geometry levels against closed-form volumes | `crates/core/tests/tanks.rs` | mass and energy 1e-9 of ṁ and ṁ·h_fg; films 1e-12 (mass) and 1e-8 of the film heat (energy); bands 1e-9; Jacobian 1e-5 relative with a floor of 1e-8 of the row; geometry 1e-12 | film energy 1.1e-9 |
| Two-zone tank with a non-condensable gas | helium–N₂O `realMixture` ullage: Y_He = 0 and 1e-12 against the tank of one fluid; per-step helium, N₂O and energy closure through rain-out and flashing; the reported surface against T_sat(P_s), the surface heat balance and the stagnant-film law recomputed from the helium and N₂O fluids; the analytic Jacobian with the surface gas-pressure column against finite differences; the ingestion stop | `crates/core/tests/tank_gas.rs` | pure limit 1e-9 relative in P, T, fill, T_s and 1e-9 of ṁ in the exchange flows, the ullage density after its initial offset; closures 1e-9 of ṁ and ṁ·h_fg; T_s and heat balance 1e-12, film law 1e-9; Jacobian 1e-5 relative (1e-4 on the ullage h and Y columns) with a floor of 1e-8 of the row | pure limit P 1.3e-12, T_U 2.9e-10; film law 1e-12; the Dalton mixture of N₂O alone and the N₂O fluid differ by 1.1e-9 in density at the initial (P, T), a property of the mixture model recorded here |
| Two-zone tank: natural convection at the surface | horizontal-plate correlations (Lienhard, *A Heat Transfer Textbook* 6th ed. v6.00, §8.4, eqs. 8.35, 8.37a/b, 8.39) against their closed forms and one hand-worked state; branch selection by the sign of β·ΔT and at the crossing Ra_x(Pr) of the two unstable forms; Ra_x solved to rounding; h continuous across it and the dual derivatives in ΔT, k, ν, α and β against one-sided central differences on both sides of it, at 11 Prandtl numbers from 0.024 to 2000 either side of 17.6 and 447; Pr outside 0.024–2000 refused on the unstable side; the flux through ΔT = 0; the reported surface heat of an N₂O tank and of the helium–N₂O tank against the correlation recomputed from the fluids and the Dalton mixture at the film temperature; the analytic Jacobian of both tanks against central differences of the residual; the constant law against the 7ccaf99 command line; ρD₁₂ = ρ_U·D₁₂ at the initial state against the 7ccaf99 D₁₂ input | `crates/core/tests/tank_surface_convection.rs` | closed forms 1e-14 relative, hand value 1e-4; Ra_x: the forms agree to 1e-14 there and the larger one changes within 1e-12 of Ra; h across Ra_x 1e-8 relative at a step of 1e-9 in ΔT; derivatives 1e-7 relative at a step of 1e-7; surface heat 1e-9 relative; Jacobian 1e-5 relative with a floor of 1e-8 of the row; constant law and ρD₁₂ to the bit | the kernel's FD builder steps a single-phase h by 1 %, whose truncation is 4 % of the gas tank's diffusion-row h_L entry under the law, so the Jacobian is checked against central differences at a 1e-6 step (agreement 1e-9). Departure from Lienhard §8.4, deliberate: eq. 8.37b applies at every Nu on the laminar side (adds at most 0.7 to Nu), and the unstable side switches at Ra_x instead of at Lienhard's stated limits (eq. 8.35 "with Ra_L ⩾ 10⁷", eqs. 8.37 "for 1 < Ra_L* < 10⁷"), so h is continuous. Ra_x = 1e7 only at Pr = 17.6 and 447; eq. 8.35 is used below its 10⁷ by 830× at Pr = 0.024, 6.4× at 0.88, 2.8× at 2.2, 1.04× at 2000; eq. 8.37 above its 10⁷ by up to 13 % (Ra_x = 1.13e7 at Pr ≈ 50). The helium example never reaches the laminar side (unstable Ra ⩾ 5e7) and is unchanged to the bit |
| Two-zone tank: Sample F, native tank | `lh2-tank-no-vent-fill-two-zone-tank` at 15 min against the deck's user-file table and against the logic emulation `lh2-tank-no-vent-fill` (two-zone tank report) | `crates/validation/tests/two_zone_tank.rs`, `crates/core/tests/lh2_two_zone_tank.rs` | 2 % of the deck, 1 % of the emulation | fill −1.80 %, P −0.54 %, T_L +1.93 %, TVS −1.87 % against the deck; vapor temperature +2.08 % against the deck and +1.23 % against the emulation, a recorded disagreement (the native tank has no C_pb pool-boiling law) |
| Two-zone tank: equilibrium and zero-exchange limits | K-Site (TM-103804) at h = 1e5 against the analytic homogeneous rise rate; Van Dresar & Haberbusch (TM-106476) Eqs. 3–5 at h = 1e5 and Eq. 1 at h = 0 in pressurant mass; Eq. 1 with one mixed adiabatic ullage (derived) at h = 0 | `crates/validation/tests/two_zone_tank.rs` | 1e-3 relative (rise rate); 0.5 % (pressurant mass, F1 = 0.99 for Eq. 1); 1e-4 (mixed ullage) | 1.4e-4; Eqs. 3–5 −0.245 %; Eq. 1 −0.41 % at F1 = 0.99 and −2.91 % at F1 = 0.95, a recorded disagreement explained by the mixed ullage (agreement 1.2e-5) |
| reports on both backends | the 13 reports regenerated on HEOS against the committed tabular reports | `openflume-report check --backend heos --against-default` | gates, verdicts, marks and flags equal; numbers within one printed digit or 1e-5 relative | one printed digit differs (MRS, TP1A panel 5, 144.43 against 144.44 F) |

### TS → HEOS solver parity

The goldens are results of the 0.4.1 solver, dumped before the TypeScript tree
was deleted ([golden README](../../crates/core/tests/golden/README.md)). The
non-finite classes NaN, ±∞ and `null` must match.

The documented exceptions sit next to their assertions:

- The five `chilldown-*` analytic-correlation cases use 5e-9. A one-ulp
  difference of `Math.pow` grows over hundreds of steps; three of the five are
  bit-identical, the worst is 2.0e-9.
- 25 cases with fluid–solid convection ties are held to their temperatures
  instead (issue #89, section 2): the goldens carry the outer-iteration
  error of the 0.4.1 ties.
- `chilldown2p-n3-lh2-darr-hartwig…`: the inlet sits at quality 0 exactly.
  `enthalpy_pq(P, 0)` lands 1 ulp above CoolProp, so the state reports as
  liquid and publishes cp, k, sound speed and Mach, which the TypeScript omits
  1 ulp inside the dome. Every solved value agrees to 3.5e-8.
- `lh2-tank-no-vent-fill`: the heat rate of `wallCond2`, a difference of two
  20 K temperatures, carries a constant 7.4e-15 W offset. Its two fields use a
  series floor of 1e-4 of the peak; every other field holds 2e-7.
- `extension-cryo-tank-vent-control-transient`: 6 per-step Newton counts
  differ by ±1 near the relief valve's switching point. The case is compared
  on the 0.4.1 closed-valve leak (section 2, issue #88).

Model-level utilities have their own goldens. Validation messages, their order
and their paths are byte-identical on about 950 cases
(`tests/validate_golden.rs`). The core `RealFluid` adapter agrees with the
TypeScript one to about 1e-12 relative (`tests/real_fluid_golden.rs`). The
generated CEA tables are bit-identical on all 6600 numbers.

Every TypeScript test file became a Rust test target with the same cases and
tolerances. Where a tolerance changed, the reason is next to the assertion.
Over the `last-typescript` tree: 2832 test call sites (2952 cases) in 203 unit
test files; every site of `src/core`, `src/substrate` and `src/validation` is
ported or checked by hand. Cases the typed schema cannot represent (an unknown
component `type`) are decode errors.

### HEOS → CoolProp

`openflume-heos` follows CoolProp `a3c74302` (7.2.1dev) term by term and
embeds that revision's fluid data ([data README](../../crates/heos/data/README.md)).
The reference tables come from `coolprop-wasm` 6.6.0, the build 0.4.1 used.
MethylOleate, which that build cannot tabulate, and the near-critical band
(p/pc and T/Tc in 0.99–1.01, 14 fluids) are checked against native CoolProp
with the same comparison code: 16,329 near-critical cells, 0 failures, worst
4.5e-10. Both CoolProp and `openflume-heos` refuse the same 20 of those 919
states. Accepted deviations and their evidence are in
`crates/heos/tests/common/mod.rs`. The incompressible backend agrees with
native CoolProp 7.2.0 to 1e-12 relative or better. CoolProp has no nitrous
oxide transport models, so the 982 N₂O viscosity and conductivity cells of
the coolprop-wasm tables and the 132 of the near-critical tables are not
compared; the port's values there must be finite and positive, and
`crates/heos/tests/n2o_transport.rs` checks them (section 2).

### Tabular → HEOS

The [tabular backend](tabular-backend.md) interpolates bicubic tables in
(P, h) over HEOS. Its interpolation error is at most 1e-7 relative in T and ρ
and 1e-6 in cp, μ and k away from the critical band. Steady solves pass it
through about 1:1; transients integrate it; dome crossings amplify it. Three
subcooled-LN₂ builders split onto another branch at a dome-crossing step, the
mechanism of finding 1, and are compared up to the split. A tank surface
heat q = hA·(T_zone − T_s) on the natural-convection law is held per sample to
hA·δT + the relative bar·|q|, δT being the largest relative temperature error
of the tables times T_zone (5.0e-9 for NitrousOxide).

### Reports

`openflume-report check` regenerates a report and compares it with the
committed one: text identical, numbers within 1e-6 relative or one unit of the
last printed digit. The committed reports are on the default (tabular)
backend. References, data QC and experiment-derived solve inputs run on HEOS
whatever the backend (`crates/validation/src/real_fluid.rs`).

Each report generator carries the TypeScript generator's prose as a template.
Against a fresh TypeScript run on the same machine, twelve of the thirteen
reports are byte-identical except for residuals at the round-off floor
(`4.7e-14 %` against `5.9e-14 %`) and wall-clock statements. No gate changes
and no number leaves its stated tolerance. The chilldown report is in
[section 4](#4-chilldown-report-against-v041).

### Deterministic math

Every transcendental call in `openflume-heos`, `openflume-core` and
`openflume-validation` goes through `openflume_heos::math`, and `clippy.toml`
bans the `std` methods. Platform libm functions are not correctly rounded, so
each OS rounds a different set of arguments one ulp apart, and the Newton
solves amplify that. HEOS uses ports of the musl `exp`, `log` and `pow` that
`coolprop-wasm` ran. The solver uses ports of V8's `Math.*`, bit-identical to
Node 26 on 3·10⁶ arguments per function. `Math.pow` calls the platform `pow`
inside V8 and cannot be reproduced portably: `js::pow` is musl `pow` plus V8's
`y = 2` and `y = 0.5` cases, 0.17 % one-ulp mismatches. Results are
bit-identical on macOS, Linux, Windows and wasm32. The `libm` crate is pinned
(`Cargo.toml`).

## 2. Deliberate deviations from 0.4.1

- **Steady soft-convergence exit.** 0.4.1 accepted a real-fluid iterate with
  no node in the dome after 5 outer iterations once the inner residual was
  below 10·tol and the per-outer enthalpy change below 10⁴·fluid_tol. That
  bounds the last change, not the remaining error of a slowly converging
  energy sweep. 0.5.0 also requires the steady energy rows to close within
  1e-4 of the network's throughput, globally and at every node
  (`crates/core/src/solver/energy_closure.rs`,
  [solver convergence §3.4](../solver-convergence.md)). On a glycol loop with
  HEOS water the 0.4.1 rule stopped at 2.2e-3 (43.8 W); 0.5.0 iterates on to
  8.8e-5, and the loop temperature moves 0.114 K. Every strict-bar steady
  solve in the core suite closes to 2.0e-6 or better, and no golden changes.
  Transient steps keep the 0.4.1 rule.
- **Pump work in the energy balance** (issue #83). 0.4.1 to 0.5.1 gave a
  pump its pressure rise and none of its shaft power, so real-fluid and
  `incompCoolant` pump outlets were isenthalpic. 0.5.2 takes the shaft
  power P = H/η for H = Q·ΔP_rise ≥ 0 and P = 0 for H < 0 (reverse flow
  against the rise, forward flow beyond free delivery: the dissipation and
  braking regions, whose torque a single-quadrant curve does not give; the
  braking torque is not modeled). The fluid takes P at the node the flow
  discharges into where the model's h carries the flow work, and the
  dissipation P − H (H(1/η − 1), or |H| for H < 0) on the caloric analytic
  liquids (`FluidModel::enthalpy_includes_flow_work`). Caloric pumps with
  η = 1 are bit-identical while H ≥ 0. No golden and no validation report
  moves. Four shipped examples move: `glycol-coolant-loop` (loop +0.030 to
  +0.036 K, ṁ +1.1e-4 relative),
  `coolant-distribution-unit-plate-heat-exchanger` (+0.020 to +0.036 K,
  exchanger duty 20 000 → 20 084 W), `cold-gas-turbopump-startup` (water
  discharge +0.93 K at η = 0.5; steady speed and flows unchanged; the
  transient spin-up speed moves by up to 0.77 %, at 0.04 s, and ends
  0.02 rpm lower, because at low speed the tank-driven flow runs the pump
  beyond free delivery, where the shaft takes no torque instead of |H|/η of
  drive) and `electric-pump-feed-speed-ramp` (at 3000 rpm the tank drives
  the flow beyond free delivery; steady +5.3 mK, transient at most +1 mK,
  hydraulics unchanged). Two hand-calculation tests take the pump work into
  their reference: `incomp_coolant_network.rs` (radiator rejects Q + W) and
  `examples.rs` (CDU duty = rack load + W).
- **Regulator lockup** (issue #86). 0.4.1 to 0.5.2 had no closed state:
  an outlet held above the set point by the downstream side had no
  consistent solution. 0.5.3 adds the lockup complementarity
  0 ≤ ṁ ⟂ P_out − P_set ≥ 0 to the row (`components/regulator.rs`). The
  regulating and wide-open rows are bit-identical to 0.5.2
  (`valve_closures.rs`). No golden and no validation report moves. One
  shipped result moves: the MESSENGER example in steady mode, a degenerate
  zero-flow state in which a regulated line may sit anywhere at or above the
  set point; its regulated lines rise 0.011 and 0.089 Pa and its
  zero-flow orifice drops move by ~1e-9 Pa. With `--backend heos` that
  steady solve did not converge in 0.5.2 and converges in 0.5.3.
- **Check-valve switch** (issue #87). 0.4.1 to 0.5.2 blended the reverse
  blocking resistance into forward flow through a tanh of fixed width
  1e-3 kg/s, so forward flows below a few g/s met most of R₀ = 1e11
  Pa/(kg/s). 0.5.3 switches on the sign of ṁ: forward is the orifice law,
  reverse adds R₀ṁ (`components/check_valve.rs`). No golden or report uses
  a check valve.
- **MESSENGER example on the 0.5.3 closures** (issues #86–#88). The
  example runs from LVA ignition at the pre-MOI pressures of AIAA
  2012-4333 Table 10 instead of from 200 s at 298.15 K, with `checkValve`
  pressurant lines, both regulators locked up at the start, and the twelve
  closed MR-111C valves as `valve` branches at position 0 instead of
  zero-flow sources. No golden or report holds it. Its moved results
  against 0.5.2 (manual §7.28, `examples.rs`): bottle at cutoff 1008.7 →
  948.7 psia and 269.9 → 263.6 K; regulator dropout 823 → 750 s and the
  cutoff sag 0.3 → 2.1 psi, from the 92 psia more helium the bottle starts
  with being spent over 200 s more of cooling; fuel tank swings after 220 s
  272.6–279.0 → 273.1–278.4 psi; mixture ratio 0.834–0.852 → 0.802 at
  ignition and 0.835–0.848 after 150 s; LVA oxidizer 83.716 → 83.80 kg
  (83.727 kg flight); end loads FT1 25.1 → 24.9, FT2 23.4 → 23.2, OT 7.68 →
  7.60 kg; adiabatic dropout 456 → 566 s. The tabular-vs-HEOS case falls
  from 93 % HEOS fallback to 0.00 %: the 0.5.2 model run with check valves
  in place of its four pressurant orifices falls back 0.00 %, so the
  `invalidCell` lookups were the orifices' compressible helium closure.
- **MESSENGER regulator capacity.** Each regulator `maxCdA` passes
  Stanford Mu's lowest published rating for its 300 psi-class helium
  regulators, 0–1.36 g/s GHe over a 5000–400 psig inlet range (manual
  §7.28 [73]), from 400 psig and 298.15 K to the set point: 3.501e-8 →
  4.743e-7 m² (FREG) and 2.063e-8 → 4.727e-7 m² (OREG). The earlier values
  passed the burn helium flow at the 1000 psia minimum operating pressure, a
  lower bound. The rating is generic to the product class; the capacity of
  the flight P/N 0111000-501 is not published. Moved results against the
  lower-bound sizing at the same 0.5.3 closures: both regulated lines hold
  their set points to cutoff instead of losing authority at 750 s (sag at
  cutoff 2.1 psi → 0); bottle at cutoff 948.7 → 944.8 psia and 263.6 →
  263.4 K; fuel tank swings after 220 s 273.1–278.4 → 273.6–278.4 psi, OT
  274.1–275.6 → 274.8–275.6 psi; LVA oxidizer over the run 83.810 → 83.816 kg
  (83.727 kg flight, +0.099 → +0.106 %; the `examples.rs` bound moves from
  0.1 to 0.15 % with an exemption at its assertion; the bound is a
  flight-agreement check, not a solver tolerance); end loads FT1 24.9, FT2 23.2, OT 7.60 → 7.59 kg; LVA
  thrust at ignition and at 120 s unchanged, 710.3 and 682.8 N (709 and
  683.5 N planning model). Adiabatic bound: the regulators hold to cutoff
  instead of losing authority at 566 s, and the bottle ends the burn at
  702.2 psia and 207.3 K instead of 767.3 psia and 214.7 K. No golden or
  report holds the example; it is the only example that moves.
- **Fluid–solid convection ties** (issue #89). 0.4.1 to 0.5.2 read a tied
  solid wall at its last solved temperature in the fluid energy balances, so
  the outer iteration between fluid and walls was block Gauss–Seidel; its
  settle test judged the wall's last Newton step, which is ~0 for a linear
  wall, and certified steps whose fluid had not received the wall heat.
  0.5.3 reads the walls through their linearized response (static
  condensation) and certifies a step only when each fluid node's balance
  agrees with the conductor heat at the solved walls, on the energy-row bar
  (`tol`·1e7 W) and, in a transient step, to `tol`·1e3 of the node's tie
  heat; the best-iterate rescue of a non-converged exit uses the same
  condition. With the fraction in steady solves as well, no 16-segment MRS
  panel certifies at tol = 1e-10 to 1e-9 (docs/solver-convergence.md §3.5).
  With the energy-row bar alone the Darr–Hartwig LH₂ line (`Darr__t31`, ~1 kW per
  node) certifies at tol = 1e-5 with station chilldown times 98 ms from
  its converged solution; with the relative bar, 9 ms. Under
  `closureFluidState: "current"` the dry-out taper of
  `tests/closure_fluid_state.rs` has no h fixed point (period-9 cycle,
  node f1's h between 20 100 and 5 W/(m²·K)), and its dry-out steps run to
  the outer cap and report non-converged (7 of 64 at a cap of 150 outers);
  `"lagged"` certifies every step. The gate does not also require the h map
  to have settled between outers: with that requirement Darr t31 comes to
  4 ms, but step 1 of `chilldown2p-n2-l6-ttwf-fluidfront`, which has more
  than one self-consistent state, moves 7.9 K from its golden onto another
  one.
  26 goldens move; each is held to its largest temperature deviation, about
  twice the measured move, with the evidence next to its assertion
  (`examples_golden.rs`, `GoldenMove`):
  - Group A, convergence error of the golden (18 cases:
    `chilldown-default`, `-n10-adaptive`, `-n10-fixed`, `-n15-dt1`,
    `-n15-p3e6`, `chilldown2p-default`, `cryogenic-line-chilldown-two-phase`,
    `chilldown2p-n2-l6-ttwf`, `-nbs-satLN2-P86.73` with and without inertia,
    `-n3-lh2-darr-hartwig`, `gfssp-ex5`, `gfssp-n2-n2-counterflow-hx`, and the
    examples heated pipe, water–water HX, LOX/RP-1 combustor, LOX/RP-1
    thruster transient startup, spacecraft radiator and cryogenic line
    cooldown). At 1e-12 the 0.5.2 solver and
    0.5.3 agree to 2.5e-8 K or better (6.0 mK for the Darr–Hartwig LH₂ case,
    0.12 mK for `ttwf`; 0.55 mK at 1e-10 for the radiator, which the 0.5.2
    solver does not converge at 1e-12; neither converges the combustor below
    the golden's tolerance). The largest wall heat a fluid balance missed at a
    step's final outer iteration falls from 0.2 mW–7.9 kW to 3e-12 W–92 W.
    Moves: 1e-7 K to 13 K.
  - `gfssp-ex13-conduction-rod`: the golden's step 1 certifies before
    `air_mid` receives its 0.2348 W of wall heat; the 0.233 mK error does not
    change between 1e-12 and 1e-14. 0.5.3 closes that step to 7.3e-7
    (asserted).
  - `chilldown2p-n2-l6-ttwf-fluidfront`: both solvers settle the ties of
    step 1 and land 420 mK apart from 1e-12 to 1e-14. Held to its 0.55 K
    move over its three samples.
  - Group C, a step with two self-consistent states
    (`chilldown2p-n3-l60.96…`, t = 110→120 s, 517 mK;
    `chilldown2p-n4-l60.96…`, t = 120→135 s, 699 mK; both from 1e-12 to
    1e-14). Before it the two solvers agree to 2.5e-8 K at 1e-12; compared
    up to that step.
  - Group D, steps without a reachable fixed point
    (`chilldown2p-n3-subcooled-76K…` from t = 40→50 s,
    `chilldown2p-nbs-subLN2-P61.74…` from 35→40 s,
    `chilldown2p-nbs-subLN2-P74.97…` from 30→35 s). Before them the two
    solvers agree to 3.6e-8 K at 1e-12. At those steps no attempt closes the
    wall-tie energy balance at any tolerance from 1e-5 to 1e-12 or
    relaxation from 0.3 to 0.9; the subcooled 76 K line's t = 90→100 s step
    is an exact limit cycle of the outer iteration in both solvers. 0.5.2
    rescued them as converged with 0.1–20 kW of wall heat outside the fluid
    balances; 0.5.3 reports them non-converged. Compared up to the first
    such step; after it the trajectory must keep P, T and ρ finite and
    positive, keep 0 ≤ x ≤ 1 and close mass per step to 1e-8 of the boundary
    flow. Four validation tests assert that outcome
    (`chilldown_flow_model.rs`, `chilldown_two_phase_validation.rs`).
  One test changes its claim: the hand-built NTU 120 exchanger with wall
  nodes converges (`heat_exchanger.rs`, closure 2.3e-5). The Miropolskii
  transient of `dar_hartwig.rs` is held to its pre-change digits at 1e-5
  relative, twice its measured move (3.7e-6): at its tolerance (1e-6) both
  solvers sit within 0.8 mK of the 1e-12 solution, where they agree to
  1.6e-9 K.
  Four more tests report steps without a fixed point within their
  tolerance, each with the evidence next to its assertion:
  - `tt_wf_network.rs`, warm–cold–warm hysteresis: the t = 0.5 s step
    leaves 0.37 % of ~25 W of tie heat outside the fluid balance at every
    relaxation from 0.3 to 0.9 (bar 0.1 %; 0.18 % at tol = 1e-8). The
    fraction alone rejects it; the latch counts are unchanged.
  - `fluid_front.rs`, gated 3-segment LH₂ line: the t = 4.75 s step is a
    limit cycle that misses 12.3 W (bar 10 W, 0.21 % against 0.1 %) at
    every tolerance from 1e-6 to 1e-12. The tracer budget closes to 1e-9
    over the converged stretches on either side of it.
  - `chilldown_baseline.rs`, the NBS Table 6 suite (subLN2-P74.97) and the
    trusted traces of Figs. 13 and 14 (subLN2-P61.74, -P86.73): the
    dome-edge steps of the chilldown report's flagged rows, which miss up
    to 45–55 kW, 4–5 times the tie heat, at every tolerance from 1e-5 to
    1e-12 and relaxation from 0.3 to 0.9.
  Every shipped example, in each mode and backend, converges in 0.5.3 as it
  does in 0.5.2, with no step that does not converge.
- **A closed valve passes no flow** (issue #88). 0.4.1 to 0.5.2 closed a
  `valve` at position 0 and a seated `dynamicCheckValve` to an effective
  area of max(C_d A·pos, 1e-9 m²), a leak of up to 10 % of the open flow of
  a small valve. 0.5.3 closes a valve without `leakage` with the momentum
  row ṁ = 0 (`components/valve.rs`, `solver/kernel.rs`), starts its flow at
  0 and refuses a steady model whose closed valves cut nodes off from every
  boundary. Open rows are bit-identical. Nine goldens carry the old leak:
  entrapped-air-line, the five Lee–Martin builders, gfr-transient-default,
  pump-startup and the cryo vent. Each is compared with the leak given back
  as `leakage` = 1e-9 m²/(C_d A), the same effective area to one ulp, at
  its plain tolerance (`examples_golden.rs`, `with_the_0_4_1_closed_valve_leak`).
  The TypeScript result of the K-Site tank is compared the same way
  (`crates/validation/tests/tank_self_pressurization.rs`); without the leak
  its rates move by up to 0.15 %, onto the analytic rate.
  Without it the Lee–Martin and entrapped-air step-1 fill pressures fall by
  up to 40 Pa (133 Pa at dt = 0.003 s) and the peaks move by less than
  1.6 Pa; the GFR loop, sealed in steady mode by its anchor valve, sits
  45 Pa (1.9e-5) higher; pump-startup moves only its t = 0 seed; the cryo
  vent no longer leaks 1.8e-5 kg/s closed, so three of its six openings
  come one 0.2 s step earlier and its peak rises from 322413 to 322737 Pa.
  The t = 0 sample of a valve shut at t = 0 reports ṁ = 0 instead of the
  0.1 kg/s guess. Five shipped examples move against 0.5.2: entrapped-air
  step-1 pressures (40 Pa), the cryo vent as above, MESSENGER (closed
  valves 1.4–5.5e-5 kg/s to below 1e-26, nodes at most 33 Pa, interface
  positions 4e-6 m), the water hammer peak 23.1864 → 23.1869 bar and the No
  accumulator peak 34.1932 → 34.1956 bar, and piston-tank-blowdown, whose piston no longer
  creeps 3e-6 m before the run valve opens (injector flow 1.5 % higher
  just before bottom-out, still at 16.6 s). No quoted figure changes at its
  printed precision. Two validation reports move: the K-Site tank agrees
  with the analytic homogeneous rate to 4.1e-10 instead of 0.15 %, and the
  two-tank equalization lands on its equilibrium to 2.1e-7 % instead of
  1.1e-3 %, both because their closed boundary valves no longer leak.
- **Node mass balances gate a transient step; the ṁ finite-difference step
  scales with small flows** (issue #91). 0.4.1 to 0.5.2 certified a
  transient step on its scaled residual, whose 0.1 kg/s mass-row floor
  cannot see a node lose none of a milligram-per-second flow, and took the
  finite-difference step of a ṁ column as max(|ṁ|·1e-6, 1e-6 kg/s). Below
  1e-3 kg/s the floor misstates ∂R/∂ṁ of an orifice row (10 % at 5e-6
  kg/s), and a 0.1 L helium line drained through a 3e-9 m² orifice froze at
  its step-1 state, certified. 0.5.3 takes the floor as 1e-3 of the warm
  start's largest flow below 1e-3 kg/s (`step/attempt_setup.rs`,
  `MassRowWeights::mdot_fd_floor`) and certifies a transient step only when
  every node's mass row is below `tol`·1e3 of its throughput
  (`step/certification.rs`). The line conserves mass per step to 1.2e-12
  of ṁ·dt and follows the Saint-Venant–Wantzel adiabatic blowdown to 0.71 %
  of its pressure drop and the isentrope to 9e-5 (`tests/small_volume_blowdown.rs`).
  Networks at or above 1e-3 kg/s are bit-identical. One golden moves:
  sanity-tank-equalization, whose last equalization steps fall below
  1e-3 kg/s, by 5.1e-11 in its tank states and 2.6e-9 of peak in its flow
  series, 6000 times less than its distance at tol 1e-8 from the solution
  at 1e-12 (`examples_golden.rs`, asserted at 5e-9 with the flow series on a
  peak floor). Of the shipped examples, only the CubeSat cold-gas thruster
  moves (2.5e-8, both backends). No shipped example certifies a step
  through the best-iterate fallback of a non-converged exit, before or
  after the change. Six tests do, in both solvers (blowdown thrust decay,
  the chilldown2p-n3 golden, the outer-orbit limit-cycle guard, the gated
  3-segment LH₂ line, the GFSSP Fig. 14 pressure sweep, and a few report
  solves): their best iterates meet the scaled, wall-tie and mass bars,
  and none of them is withdrawn by the mass bar. Every test that asserts
  which steps converge holds unchanged; the steps outside the mass bar in
  the test suite are the dome-edge chilldown steps and the choked N₂O
  venturi compromise state, which report non-converged in both solvers.
- **Restrictions fed by two-phase mixtures, and the restriction density**
  (issue #63). 0.4.1 to 0.5.2 gave an `orifice` or `valve` with a two-phase
  upstream node the Bernoulli law on the mixture density with no critical
  flow, and on the coupled [P, ṁ, h] path (steady with `kineticEnergy`,
  analytic-fluid transients) the harmonic mean of the endpoint densities.
  0.5.3 uses the homogeneous-equilibrium law on the real-fluid isentrope,
  choked at G* (`components::isentrope::hem_mass_flux`, exact partials), for
  a two-phase upstream node, and the upstream density for both restrictions
  in every mode. G* equals an independent scan of the isentrope to 1e-6 at
  5 bar N₂ (`crates/core/tests/two_phase_restrictions.rs`) and the
  choked-flow report's HEM reference to 9.4e-8 over the 326 usable NASA
  TP-1484 nozzle points (`crates/validation/tests/choked_flow.rs`). No
  golden and no shipped example moves on either backend; the choked-flow
  report changes text only. The K-Site tank comparison with the TypeScript
  result keeps its 0.4.1 leak, which now leaves the two-phase tank by the
  HEM law, about 1 % below the Bernoulli leak: the model rate moves by
  +1.04e-4, +3.9e-5 and +2.3e-5 relative toward the analytic rate and is
  compared to 1.2e-4 (`tank_self_pressurization.rs`). The hand-calculation
  test of a two-phase-fed orifice (`two_phase_momentum.rs`) checks the HEM
  law, 26 % below the 0.4.1 Bernoulli flow at 3 → 2 bar, x = 0.4. A liquid valve discharging into steam that
  0.5.2 throttled to 0.012441 kg/s passes the Bernoulli 0.37554 kg/s.
- **Species mass in transients.** 0.4.1 to 0.5.2 updated a node's
  composition as Y_k = (m^{n+1}/Δt·Y_k^n + Σ_in ṁ Y_k)/(m^{n+1}/Δt + Σ_out ṁ),
  the end-of-step mass on the step-start composition, and renormalized
  ΣY = 1. 0.5.3 solves the backward-Euler species balance with m^n on Y^n,
  implicit in Y across the internal nodes
  (`crates/core/src/solver/step/species.rs`). Filling a 10 L N₂ tank at
  1 bar with O₂ from 3 bar through 1 mm² for 2 s lost 3.6e-4 of the O₂ at
  Δt = 0.01 s and 3.6e-3 at 0.1 s and gained 3.2e-7 and 3.2e-6 kg of N₂;
  0.5.3 keeps both to 1.4e-13 of the throughput, and every step's species
  rows equal Y_k times its mass row to 1e-12
  (`crates/core/tests/species_transport.rs`). The tank's total-mass
  balance also closes: the inconsistent composition changed ρ after the
  mass row was solved, a 5.1e-6 imbalance over the fill at 0.01 s, 1.3e-13
  with the fix. No golden and no shipped example uses species. The
  species tests at constant node mass (the residence-time exponential)
  pass with their 0.4.1 tolerances.
- **Phase-selective outflow** (`Branch::draw`, 0.5.3). A drawing end takes
  saturated liquid or vapor from a lumped two-phase node
  (`solver/draw.rs`, user manual §4.1.7). Liquid drain and vapor vent of a
  5 L N₂O tank follow an RK4 integration of the equilibrium tank ODE of
  Zimmerman et al. (AIAA 2013-4045) with first-order convergence in Δt and
  Richardson residuals of 2e-7 and 1e-8 in pressure, and mass and energy
  close per step to 1e-11 (`crates/core/tests/phase_draw.rs`). No golden
  moves. The N₂O self-pressurizing feed example draws liquid into its feed
  line, and its injector flow at 4 s moves from 0.254 to 0.320 kg/s on both
  backends; every other example is bit-identical on both backends.
- **Nitrous oxide transport** (0.5.3). 0.4.1 to 0.5.2 had no N₂O viscosity
  or conductivity, as CoolProp has none: μ = 0, k absent, Re = ∞.
  `openflume-heos` adds the extended corresponding-states models of
  REFPROP 10 (Huber, NISTIR 8209, 2018, doi:10.6028/NIST.IR.8209, §6.11.2;
  nitrogen reference fluid; stated uncertainty, k = 2, 5 % in the gas, 10 %
  for the saturated-liquid viscosity, 5 % for the liquid conductivity above
  277 K below 35 MPa) on CoolProp's ECS code (`TransportData::nitrous_oxide`,
  `fluids.bin` unchanged). They give the NISTIR 8209 check values,
  η* = 13.86694 µPa·s and λ = 100.6284 mW/(m·K) to the printed digits, and
  η = 90.969471 against the printed 90.96945 µPa·s (2.3e-7; cause not
  identified). Against REFPROP 10 in the NIST Chemistry WebBook they agree
  to 1.6e-6 over 2927 states, with two rules that reproduce NIST REFPROP
  10's implementation of the published model and are not stated in NISTIR
  8209. (1) θ = φ = 1 where ρ < ρc and p ρc0 Tc0/(ρc Tc) < 1.1 pc0, which
  also avoids the conformal solver's failures in the dilute gas: WebBook
  values agree with the exact conformal state to 1e-7 on the liquid side
  and with θ = φ = 1 to 1e-7 on the vapor side, and the switch brackets to
  ρc within 0.1 % and to 8.4130–8.4135 MPa on the 318–500 K isotherms,
  where 1.1 pc0 ρc Tc/(ρc0 Tc0) = 8.4132 MPa. (2) λc ≤ λ_background: the
  WebBook's near-critical conductivities equal twice the background to
  within 7e-4. NISTIR 6650 (Chichester and Huber, 2008,
  doi:10.6028/NIST.IR.6650) does not state them either; Bell and Laesecke
  (2016, Purdue Refrigeration Conference paper 2287, §1.1) write that the
  conformal-state algorithm "is not adequately described in the existing
  literature". Huber et al. 2003 (doi:10.1021/ie0300880), Klein et al.
  1997 (doi:10.1016/S0140-7007(96)00073-4) and McLinden et al. 2000
  (doi:10.1016/S0140-7007(99)00024-9) are closed access and unchecked for
  either rule. Known limitation, user manual §5.4: rule (1) makes μ jump by
  5.22 % and k by 4.29 % across ρc above Tc, and by 4.90 % and 1.38 %
  across 8.41 MPa, on 1 mK steps; bounded at 5.3 %, 4.3 %, 5.0 % and 1.4 %
  by `the_conformal_switch_steps_are_bounded`
  (`crates/heos/tests/n2o_transport.rs`).
  Moved goldens: `nitrous-oxide-cavitating-venturi` and its steady variant
  gain node `viscosity` and `thermalConductivity` and finite Reynolds
  numbers, every other field within `REAL_TOL_FLOOR` (6.8e-12 and 0;
  exemption `N2O_TRANSPORT` in `crates/core/tests/examples_golden.rs`);
  the N₂O μ and k fields of `golden/real_fluid_cases.json` are held to
  finite and positive (`transport_added` in
  `crates/core/tests/real_fluid_golden.rs`). Of the shipped examples only
  the N₂O self-pressurizing feed moves, on both backends and in both
  modes: it gains the same fields and no other value changes, since its
  feed line has a fixed friction factor and the injector does not read μ.
- **Strict decoding.** Unknown fields and wrongly typed values are decode
  errors with their path. Checks that guarded values outside the declared
  types become decode errors, and about 9 % of the golden's random mutations
  never reach the validator.
- **User components are Rhai.** Syntax-error messages differ from the
  JavaScript ones. Rhai functions cannot capture mutable state.
- **Real fluids default to the tabular backend.** Bounds in section 1.
- **A pressure bit-equal to the critical pressure** takes the supercritical
  branch of the (H|S|U, p) flashes. CoolProp decides it from a 0/0 quality
  whose sign is a rounding accident (`crates/heos/tests/critical_edge.rs`).
- **Fixed-step transients are limited to 10⁷ steps.** A larger or non-finite
  `endTime/dt` is a validation error.
- **A canvas selection inspects only its nodes.** 0.4.1's `selectionInspect`
  matched each selected id against branches and conductors too, so an element
  that shared a node's id was listed with it.
- **Errors are typed.** Messages are kept verbatim where tests match them.

## 3. Findings

### Finding 1: subcooled-LN₂ chilldown is branch-sensitive in both solvers

Given the identical configuration of `subLN2-P61.74` (N = 3, Δt = 5 s), the
TypeScript and Rust solvers agree to 1e-14–1e-12 relative in every field, with
identical Newton and outer counts, until t ≈ 150–180 s. There the outlet node
reaches the saturated-liquid edge of the dome, a 1e-12 difference grows to
O(1), and the trajectories continue on different branches: station-4 knee
192.06 s (TS) against 192.40 s (Rust).

Mechanism, located in `src/core/solver/step.ts` and the same code in
`crates/core/src/solver/step/`:

- The outlet convection coefficient is a step in (P, h) at the
  saturated-liquid edge: 6420.5 W/m²K just outside the dome (Dittus–Boelter),
  72.09 W/m²K just inside (Miropolskii at x clamped to 0.01). No smoothing,
  latch or hysteresis.
- From t ≈ 40–50 s, every step is accepted from retry tier 1, whose budget is
  6 outer iterations. The Picard iterates do not settle, and the attempt
  returns the outer iterate with the smallest scaled residual. All six sit at
  1e-12–1e-10, so round-off decides which one is returned. At t = 160 s that
  choice moves the f3 pressure by 0.4 %.
- Two counterfactual patches to the TypeScript confirm it. Returning the last
  outer iterate makes the knee smooth in ε inside a branch, but branches still
  switch at ε ≈ 1e-15. A 30- or 100-outer budget lets the iteration settle and
  moves the onset of branching up two decades. The discrete branches remain:
  the latched tier order, the certification pass/fail and the closure step.

Perturbation evidence. Each solid node's initial temperature is set to
T₀·(1 + ε), the fluid is untouched, and the report's knee definition is
applied. ε runs over 0, the ladder 1e-15, 1e-13, 1e-11, 1e-9, and seeded random
values in every decade from 1e-15 to 1e-4 (12 per decade at 61.74 psia, 6 for
the other rows). Pooled over |ε| ≥ 1e-13:

| row (psia) | exp. [s] | TS ε = 0 | Rust ε = 0 | sd TS / Rust [s] | knee p10 / median / p90 [s] | error range | KS D |
|---|---|---|---|---|---|---|---|
| 36.75 | 222 | 320.473 | 320.473 | 18.9 / 21.6 | 320.4 / 320.5 / 353.6 | +20 … +69 % | 0.09 |
| 49.97 | 170 | 220.040 | 220.040 | 14.2 / 15.1 | 219.2 / 220.2 / 252.7 | +26 … +53 % | 0.11 |
| 61.74 | 129 | 192.059 | 192.402 | 13.1 / 12.1 | 178.0 / 184.7 / 206.4 | +12 … +67 % | 0.06 |
| 74.97 | 100 | 149.434 | 149.599 | 10.9 / 8.4 | 148.5 / 149.1 / 171.3 | +45 … +88 % | 0.09 |
| 86.73 | 85 | 133.215 | 133.249 | 6.2 / 9.5 | 131.1 / 133.3 / 134.3 | +38 … +109 % | 0.09 |

In the TypeScript solver alone, |ε| ≤ 1e-14 moves the 61.74 psia knee by up to
0.8 s, and |ε| ≥ 1e-13 by a median 9–11 s, with no further growth up to 1e-4.
The knee is a draw from a fixed multimodal distribution (144.6–215.7 s). In
every row the TS − Rust difference at ε = 0 (at most 0.34 s) lies inside the
spread a 1e-15 perturbation causes in TypeScript alone. Two-sample
Kolmogorov–Smirnov finds no difference between the ensembles (n = 57–111 per
solver and row, D = 0.06–0.11, p ≥ 0.89); at these n it detects only
D > 0.18–0.25. Equivalence is not shown: a paired TOST on the knee fails at
±0.8 s in every row and would need ±1.5 to ±3.7 s
(`crates/validation/tests/chill_sensitivity_ensemble.rs`). Every perturbed
solve of every row is late; the sign of the error is reproducible and its size is
not.

The same study on the tabular backend (61.74 psia, the 137-value ladder) gives
KS D = 0.099 against HEOS and 0.108 against TypeScript, critical value 0.182.
Single draws leave the ensemble envelope: HEOS reaches 217.09 s and tabular
143.32 s, outside the 144.60–215.68 s envelope by 0.40 s and 0.27 s beyond its
1 s margin.

Data: `tools/typescript-reference/overlay/scripts/rust-port/chill-sensitivity-results/`
holds the per-solve results of both solvers (`subLN2-P*-N3.json`), the
pick-last counterfactual, and the subcooled-LH₂ studies below. The trace and
counterfactual patches are `chill-instrumentation.patch` beside that directory.

### Branch-sensitive subcooled-LH₂ units

Three subcooled-LH₂ units respond to perturbations of the same kind, with a
spread of about ±1.6 s on a 62 s measurement:

- 86.73 psia, N = 6 (Δt = 1.25 s): 44 perturbed solves give knees on discrete
  branches from 50.5 to 53.7 s. 51.6 s, the 0.4.1 value, is the most frequent
  (19 of 44). HEOS at ε = 0 gives 50.5 s; tabular gives 51.6 s. At N = 3, 41
  of 44 give 51.09 s.
- 111.72 psia, 300 K start, N = 3: HEOS 40.42 s, tabular 41.17 s. HEOS reaches
  41.17 s at ε = −1e-10, tabular reaches 40.42 s at ε = +1e-10.
- Fig. 5 trace run, N = 6, station 4: HEOS 52.09 s, tabular 51.84 s. HEOS
  gives 51.84 s at ε = ±3e-15.

Files: `subLH2-P86.73-N{3,6}.rust.json`, `subLH2-P111.72-N3-T300.json`,
`nbs9264-fig05-N6.json` (27 solves per backend).

### Finding 2: none in the other twelve reports

No solver or EOS difference shows in the other reports. The real-fluid cases
(choked flow, Hord, the LH₂ tank, MRS on R21) agree to every printed digit.

### Finding 3: the native Sample F ullage is 2.08 % warm

The two-zone tank of `lh2-tank-no-vent-fill-two-zone-tank`, at the
coefficients of the logic emulation, ends the 15-minute fill with the vapor
at 48.37 R against the deck's 47.39 R, 2.08 % high and outside the 2 %
agreement of the emulation. Fill, pressure, liquid temperature and vent flow
are within 2 %. Against the emulation the native tank is within about 1 %
(T_V +1.2 %), and the result does not move with `tolerance` or the backend.
The deck's nucleate-boiling enhancement (C_pb) on wetted walls above
saturation is not modeled in either. The test pins the deviation between 0
and 2.1 %; it is a recorded finding, not a tolerance.

### Defects found by the parity comparison

Three differences from the TypeScript were found by comparing the LOX/RP-1
transient startup Newton iterate by iterate, and fixed before release. All 230
Newton iterates of its first step match bit for bit.

- The kernel memoized `u_prev` across a reacting junction's product-gas swap.
- The dual-number pipe pressure drop used the scalar operation order.
- The CEA lookup took ln(Pc) from the platform `log` instead of fdlibm's.

## 4. Chilldown report against v0.4.1

The baseline is the published v0.4.1 report, identical at `cfe6a47`:

```bash
git diff --word-diff v0.4.1 -- docs/validation/chilldown-report.md
```

The saturated-LN₂ and saturated-LH₂ rows, every subcooled-LH₂ cell outside the
three units above, and every statistic that excludes subcooled LN₂ agree to
the printed digit (13 rows: MAE 10.2 %, GFSSP 8.3 %). The subcooled-LN₂ rows
and the statistics and sentences that quote them differ, by finding 1.
Headline cells (current values from the
[committed report](../validation/chilldown-report.md)):

| cell | v0.4.1 | 0.5.0 |
|---|---|---|
| 61.74 psia, N = 3 | 191.7 s (+48.6 %) | 184.6 s (+43.1 %) |
| 61.74 psia, N = 30 | 208.4 s (+61.6 %), flagged | 201.4 s (+56.2 %), flagged |
| 74.97 psia, N = 3 | 149.6 s (+49.6 %) | 148.8 s (+48.8 %) |
| four-row subset, N = 30, MAE | 25.5 % | 24.2 % |
| 61.74 psia, N = 3, outlet 12.05 psia | +174.3 % | +99.6 % |
| 61.74 psia, N = 30, outlet 12.05 psia | stopped at the time limit | 240.6 s (+86.5 %), flagged |

0.5.3 (issue #89): steps at the saturated-liquid dome edge that have no
reachable fixed point report non-converged (section 2). They flag all five
subcooled-LN₂ rows and the subcooled-LH₂ rows at 61.74, 86.73 and 136.72 psia
at N = 3; no step of them certifies at any tolerance from 1e-5 to 1e-12 or
relaxation from 0.3 to 0.9, and their best iterates leave 12 W to 22 kW of
wall heat outside the fluid balances (subcooled LH₂). The mean absolute error
over the eighteen rows is 22.0 % (0.5.2: 19.7 %), 12.0 % over the ten
unflagged rows (GFSSP 8.8 %). Finding: the energy closure of the rows other
than subcooled LN₂ is within ±0.1 %, against up to +9.1 % in 0.5.2 (subcooled
LH₂ 161.7 psia), whose fluid balances had not received all the wall heat of
their certified steps; the subcooled-LN₂ rows close to −1.9 … −5.2 %. Their
N = 3 knees (tabular) stay inside the committed ensemble envelopes.

The committed envelopes are kept. They are the envelopes of the checked-in
TypeScript and Rust perturbation ensembles, against which a regenerated knee
on any platform is checked; NBS 9264 gives no measurement uncertainty and
quotes the times in whole seconds. The same protocol on the 0.5.3 solver alone (842
solves: the five rows, ε = 0, ±1e-15 … ±1e-4, HEOS and tabular; every solve
non-converged) gives envelopes 1.5 to 3 times narrower:

| Row | Committed envelope [s] | 0.5.3 envelope [s] | 0.5.3 sd [s] | Draws below the committed envelope − 1 s |
| --- | --- | --- | --- | --- |
| subLN2-P36.75 | 265.78 … 376.00 | 304.04 … 340.09 | 10.0 | 0 of 142 |
| subLN2-P49.97 | 214.64 … 259.85 | 203.37 … 232.39 | 6.5 | 45 of 142 |
| subLN2-P61.74 | 144.59 … 215.69 | 169.76 … 198.75 | 4.8 | 0 of 274 |
| subLN2-P74.97 | 144.85 … 187.94 | 142.73 … 167.56 | 5.2 | 2 of 142 |
| subLN2-P86.73 | 117.61 … 177.32 | 127.34 … 152.37 | 5.9 | 0 of 142 |

Every unperturbed knee on either backend lies inside the committed envelope
(subLN2-P49.97: 217.71 s HEOS, 232.39 s tabular). The 45 draws at 49.97 psia
cluster at 208.3 s, 6 s below its lower edge; at 74.97 psia two draws reach
142.73 s. No draw lies above a committed envelope.

During the port a fresh TypeScript run gave a 30-segment subset MAE of 22.9 %.
It is not archived and cannot be reproduced; no number here uses it.

`openflume-report check` leaves the subcooled-LN₂ rows, and the units above,
out of the digit comparison (`crates/validation/src/reports/chilldown_check.rs`).
It holds each subcooled-LN₂ row's N = 3 knee to the min–max envelope of its
checked-in ensemble, widened by 1 s. The measured-T₀ N = 3 values of the LH₂
units are still compared in Table 6. The slow gate
(`crates/validation/tests/chilldown_baseline.rs`) checks 74.97 psia as an
ensemble: every knee finite and above 0.5 × experiment, the median of 11
perturbed solves below 1.6 × experiment, and the unperturbed solve inside the
envelope. Single solves exceed 1.6 × experiment in 12 of 71 TypeScript and 9 of
71 Rust perturbations.

## 5. Known limitations

- The subcooled-LN₂ chilldown rows are one draw from a spread of sd 6–19 s.
  Differences of that size between builds, platforms or compilers carry no
  meaning. Read them from the statistics that exclude them, or as bands.
- The N = 30 and halved-Δt subcooled-LN₂ rows were not perturbation-studied;
  they share the mechanism.
- A new draw can leave a 142-draw envelope. The bands are not widened.
- `nbs-sub74` asserts no energy after its 16-sample prefix: the reported wall
  heat rates lag the certified energy rows by one outer iterate.
- Rhai's `**` operator is evaluated by `std` and is not bit-reproducible
  across platforms; `pow()` is.
- Nitrogen PT states below the triple pressure are refused, as in CoolProp
  `a3c74302` and 0.4.1; the PH flash solves them. CoolProp 7.2.0 solves them.
- `openflume-heos` has no mixtures, cubic or PC-SAFT backends.

## 6. Reproduce

```bash
# Tier 1: TS goldens (slow case and the LOX/RP-1 startup included)
cargo test -p openflume-core --release --features scientific --test examples_golden -- --include-ignored
# Tier 2: HEOS against CoolProp, all fluids; prints the cell summary
cargo test -p openflume-heos --release --features scientific --test reference_all -- --nocapture
# Tier 3: tabular against HEOS
cargo test -p openflume-core --release --features scientific --test tabular_vs_heos -- --nocapture
# Tier 4: reports, same backend and HEOS cross-check
cargo run --release -p openflume-validation --bin openflume-report -- check
cargo run --release -p openflume-validation --bin openflume-report -- check --backend heos --against-default
# Finding 1: one row of the perturbation study (Rust half)
cargo run --release -p openflume-validation --example chill_sensitivity -- --row=subLN2-P61.74 --N=3 --eps=0,1e-15,1e-13
cargo run --release -p openflume-validation --example chill_sensitivity -- --row=subLH2-P111.72 --N=3 --T0=300 --backend=heos --eps=-1e-10
cargo run --release -p openflume-validation --example chill_sensitivity -- --run=nbs9264-fig05 --backend=tabular --eps=0
# Dalton mixture against GERG-2008: regenerate the table, print the envelope
uv run --offline --no-project --python 3.12 --with coolprop==7.2.0 python tools/gerg-mixture-reference.py
cargo test -p openflume-core --release --test gerg_envelope -- --nocapture
# Ensemble statistics over the checked-in results
cargo test -p openflume-validation --release --features scientific --test chill_sensitivity_ensemble -- --nocapture
```

The TypeScript half of the study needs a checkout of `last-typescript` with
the overlay applied ([TypeScript reference](../../tools/typescript-reference/README.md)):
`chill_sensitivity.py --row subLN2-P61.74 --out <dir>` runs both halves.
