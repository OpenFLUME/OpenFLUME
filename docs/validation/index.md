---
title: Verification and validation
description: How OpenFLUME is checked. Analytic verification, code-to-code benchmarks and validation against experiment, in fifteen reports generated from live solves.
---

# Verification and validation

Check a result before you rely on it. The
evidence is below: what class each result belongs to, how the reports are
produced, how often the checks run, and where the evidence stops.

The authoritative record is
[§8 of the user's manual](../user-manual.md#_8-verification-and-validation).
Before using a result to support a decision, read
[§1.7 Scope boundaries](../user-manual.md#_1-7-scope-boundaries) as well.

## Three classes of evidence

The manual (§8.1) separates three kinds of evidence. They mean different
things, and a result should be cited with its class:

| Class | Compared against | What a disagreement means |
| ----- | ---------------- | ------------------------- |
| Analytic verification | A closed-form solution, or an independent reference (e.g. RK4 integration of the exact ODE) converged far below the solver's own tolerance | A code defect, or discretization error that should shrink as the grid or time step is refined |
| Code-to-code benchmarking | Published output of another established program (NASA GFSSP, SINDA/FLUINT sample decks, COMSOL results in papers) | Supports the implementation, but inherits the other code's assumptions |
| Validation against experiment | Measured data, digitized with cited provenance | Could be the model, the closure correlation, the discretization, or the experiment |

Where a correlation has research status or no validation, the manual
says so and gives no agreement figure for it
([§8.5](../user-manual.md#_8-5-correlation-status)).

## How the reports are generated

Each of the fifteen reports is written by a generator in the
`openflume-validation` crate (`crates/validation/src/reports/`). The generator
builds the cases, solves them, computes the reference solutions, and writes the
Markdown and the SVG figures. No number is typed in by hand. The prose of each
report is a template (`crates/validation/src/reports/templates/`) filled with
the computed values.

| Report | Generator (`openflume-report run …`) | Related tests (Rust) |
| ------ | --------- | --------------------------------- |
| [Compressible flow](compressible-report.md) | `compressible` | `crates/core/tests/compressible_duct_flow.rs` |
| [Incompressible hydraulics](incompressible-hydraulics-report.md) | `hydraulics` | `solver.rs`, `benchmarks.rs` (core) |
| [Thermal network](thermal-network-report.md) | `thermal` | `thermal.rs`, `thermal_validation.rs`, `solid_thermal_transient.rs` (core), `schumann.rs`, `schumann_conjugate.rs` (validation) |
| [Fluid transient](fluid-transient-report.md) | `fluid-transient` | `fluid_transient.rs` (core) |
| [Tank transient](tank-transient-report.md) | `tank-transient` | `transient.rs`, `benchmarks.rs` (core) |
| [Combustion](combustion-report.md) | `combustion` (slow) | `combustion.rs` and the example goldens (core) |
| [Microfluidics](microfluidics-report.md) | `microfluidics` | `microfluidics.rs` (validation), plus the `rect_channel`, `capillary_channel` and `flow_scaled_tolerance` tests (core) |
| [Cryogenic chilldown](chilldown-report.md) | `chilldown` (slow) | `chilldown_baseline.rs`, `nbs_chilldown.rs`, `nbs_trace_corpus.rs`, `nbs_initial_temperature.rs`, `trace_baseline.rs` (validation) |
| [Choked flow and cavitation](choked-flow-report.md) | `choked-flow` | `choked_flow.rs`, `cavitation_hord.rs`, `experimental_data.rs` (validation) |
| [Tank self-pressurization](tank-self-pressurization-report.md) | `tank-pressurization` | `tank_self_pressurization.rs` (validation) |
| [Two-zone tank](two-zone-tank-report.md) | `two-zone-tank` | `two_zone_tank.rs` (validation), `tanks.rs`, `lh2_two_zone_tank.rs` (core) |
| [Mixture tank](mixture-tank-report.md) | `mixture-tank` | `mixture_tank.rs` (validation), `real_mixture.rs`, `real_mixture_network.rs`, `real_mixture_components.rs` (core) |
| [Shuttle Modular Radiator System](mrs-report.md) | `mrs` (slow) | `mrs_radiator.rs` (validation), `external_transport_validation.rs` (core) |
| [A-1 engine balance](engine-balance-report.md) | `engine-balance` | `a1_engine.rs` (validation) |
| [Code-to-code benchmarks](benchmarks-report.md) | `benchmarks` | `gfssp_benchmarks.rs`, `lee_martin.rs`, `lh2_storage_tank.rs`, `nureth.rs` (core) |

To regenerate a report from a clone (output goes to `docs/validation`; `--out DIR`
writes elsewhere), or to check that the committed reports match what the
solvers produce:

```bash
cargo run --release -p openflume-validation --bin openflume-report -- list
cargo run --release -p openflume-validation --bin openflume-report -- run compressible
cargo run --release -p openflume-validation --bin openflume-report -- check --quick
```

The reports are not rewritten by CI. `openflume-report check` regenerates each
report into a scratch directory and compares it with the committed one:
everything that is not a number (prose, verdicts, table structure) must be
identical, and numbers must agree within a relative tolerance of 1e-6 or one
unit of the last printed digit (scientific-notation numbers below 1e-6 agree
within one decade; lines that state a wall-clock time are skipped). A report
shows the solver at its last regeneration, and the check recomputes it.

The committed reports are generated on the default real-fluid backend
(tabular); `run --backend heos` generates them on HEOS.
References, data QC and the experiment-derived inputs of a solve stay on
HEOS either way. Each report states its backend in a provenance line under
its "Generated by" paragraph. `check` compares with committed reports of the
same backend. `check --backend heos --against-default` cross-checks HEOS
against the committed tabular reports: every verdict, mark and flag must be
identical, and every number outside the chilldown chaotic units must agree
within one printed digit or 1e-5 relative. The
[verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md#1-verification-tiers) gives the measured difference
between the backends.

The chilldown baseline test (`crates/validation/tests/chilldown_baseline.rs`)
gates the station-4 chilldown time within 0.5–1.6 × experiment, and the
four-case slow suite at a mean absolute error under 25 %. The subcooled-LN₂
74.97 psia case is gated as an ensemble. These bands are regression guards,
not precision claims.

The chilldown report's subcooled-LN₂ rows are numerically chaotic (the report's
section "Numerical reproducibility of the subcooled-LN₂ rows"). Its check
therefore leaves out of the digit-by-digit comparison the table rows,
paragraphs and list items that quote those solves, or a statistic over them.
Instead it checks each row's N = 3 knee against the min–max envelope of the
checked-in perturbation ensemble of that row, widened by 1 s
(`crates/validation/src/reports/chilldown_check.rs`). The representative-subset
row of subcooled LH₂ 86.73 psia, the 300 K start of subcooled LH₂ 111.72 psia
and the Fig. 5 trace rows are left out as well, because they are
branch-sensitive in the same way
([verification record, findings](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md#3-findings)). Every other row, including the saturated-LN₂
and LH₂ rows, the other subcooled-LH₂ rows and the statistics that exclude
subcooled LN₂, is compared exactly.

## CI cadence

From [`.github/workflows/validation-reports.yml`](https://github.com/OpenFLUME/OpenFLUME/blob/main/.github/workflows/validation-reports.yml):

- Pull requests that touch `crates/validation`, `crates/core`,
  `crates/heos` or `docs/validation`: `openflume-report check --quick`
  (every report except combustion, MRS and chilldown, which take minutes),
  and `check --quick --backend heos --against-default`.
- Weekly (Mondays 03:43 UTC) and on manual dispatch: the full
  `openflume-report check`, the full `check --backend heos --against-default`,
  then the ignored report tests
  (`cargo test --release -p openflume-validation --features scientific --test reports -- --include-ignored`).

The Rust unit, solver and scientific test tiers (`cargo test`, `cargo test
--workspace --features scientific`, `-- --include-ignored`) are described in
[§8.6](../user-manual.md#_8-6-test-tiers) and [`testing-slow.md`](../testing-slow.md);
see `.github/workflows/` for which of them each workflow runs.

## The fifteen reports

The headline figures below are copied from each report's abstract or summary
table. Each report gives the definitions, normalizations, and excluded
stations behind its figures. Read those before quoting a number.

| Report | Cases | Reference | Headline agreement |
| ------ | ----- | --------- | ------------------ |
| [Compressible flow](compressible-report.md): recreation of the NASA GFSSP TFAWS-2007 study | 5 cases (Fanno, Rayleigh, combined, two nozzles), 7 grid configurations | RK4 of the generalized 1-D ODE, cross-checked with Fanno/Rayleigh closed forms | With `central` momentum faces: mass flow within 0.18 %, worst profile error 2.5 % (Rayleigh ΔP/P and ΔM/M). With the default `upwind` faces: mass flow 0.36–3.48 %, max ΔM/M 4.0 %. The original study reports agreement within 5 % for its Rayleigh case |
| [Incompressible hydraulics](incompressible-hydraulics-report.md) | 6 cases, 51 compared quantities | Closed forms (Hagen–Poiseuille, Darcy–Weisbach, hydrostatics) and independently converged references (Hardy-Cross network, pump operating point) | All 51 within 9.98e-10 % (a relative error of 1e-11), below the relative Newton tolerance of 10⁻⁹. The friction closure and the reference are the same expression, so this verifies the network solve, not the friction law |
| [Thermal network](thermal-network-report.md) | 6 cases | Series resistance, radiation–convection balance, lumped capacitance, heated-pipe exponential, ε–NTU, Anzelius–Schumann transient chilldown | Composite wall 6.9e-14 %. Lumped cooldown within 0.18 % of span at dt = τ/100 (error ratio 4.01 for a 4× step refinement). 20-segment heat exchanger: effectiveness within 2.62 %, outlets within 1.730 K. The error shrinks as segmentation is refined. Anzelius–Schumann chilldown of a tube (wall temperature at three stations, N × Δt study): 2.96e-3 and 1.03e-2 of the initial wall–inlet difference at N = 40, Δt = 0.03125 s for b = 0.94 and 4 1/m, with first-order convergence (observed order 0.99 and 0.97) |
| [Fluid transient](fluid-transient-report.md) | 4 cases | Exact tanh/hyperbolic rigid-column laws, RK4 gas-spring oscillator, polytropic law | Startup/decay within 0.05 % RMS at the refined step. Oscillator period within 0.2 % (linearized) and 0.1 % (RK4). Method-of-characteristics water hammer is out of scope |
| [Tank transient](tank-transient-report.md) | 5 cases (including a 4-level dt study) | RK4 of the lumped ODEs, choked blowdown closed form, equalization equilibrium, fill-heating limit | Every pressure and temperature trace within 1.5 % at dt = 0.05 s; the scheduled-valve flow trace within 5.6 % of its peak. Mass conserved to 0.001 % or better. First-order convergence in dt confirmed |
| [Combustion](combustion-report.md): CEA reacting junction and LOX/RP-1 thruster | 5 groups of checks | CEA identities, choked-flow/orifice closed forms, RK4 quasi-1-D nozzle ODE, exact wall-resistance network | Local nozzle profile error 3.16 % (subsonic) and 4.87 % (supersonic). Mass flow biased 3.01 % by the sonic cell. Wall temperatures 3.4e-13 K. Startup ramp vs. quasi-static reference 7.8e-5 % |
| [Microfluidics](microfluidics-report.md) | 5 closed-form cases (Part A) + 6 published networks (Part B) | Shah & London, Washburn, Jurin; papers' COMSOL values, design values and measurements | Duct friction constant 0.002 %. Serial diluter inlet pressure 85.1 Pa vs. 85.2 Pa (COMSOL). Capillaric valve pressures within 1.3 %. Siphon flow 2.87 µL/s at nominal diameter vs. 3.63 ± 0.07 µL/s measured. The measurement lies inside the ±27 % flow band set by the stated diameter uncertainty |
| [Cryogenic chilldown](chilldown-report.md): NBS Report 9264 | All 18 Table-6 cases (LN₂ and LH₂, saturated and subcooled; 14 trusted, 4 diagnostic by record QC), four-case refinement N = 3–30 and time-step study, 7 trusted trace runs | Measured chilldown times and digitized wall traces; GFSSP's published predictions | Without the subcooled LN₂ rows (13 rows, N = 3): mean absolute error 10.2 % (signed mean −10.2 %, none late) against 8.3 % for GFSSP. No row flagged. The subcooled LN₂ rows depend on the outlet pressure and on GFSSP's unpublished exit restriction, and are numerically chaotic, so every statistic that includes them is one draw from a spread (see the report's "Numerical reproducibility of the subcooled-LN₂ rows"). At N = 30 (GFSSP's resolution), saturated LN₂ is +8.1 % (GFSSP +7.7 %). Trace RMSE 23.0–68.0 K for the saturated runs (N = 6); the modeled front is 3.0–4.9 times broader than measured |
| [Choked flow and cavitation](choked-flow-report.md): NASA TP-1484, TM X-71760, CR-2054 | 326 nozzle and 26 orifice points (N₂, CH₄), 32 LH₂ venturi cavities | Measured maximum mass flux; measured cavity pressures; HEM as a reference model | Subcooled-liquid nozzle inlets: median +4.5 % (−3.4 % to +17.1 %). Gas: −5.6 % to +4.7 %. Near-saturated liquid under-predicted (down to 0.15×); supercritical over-predicted (median +30 %) by the frozen-κ expansibility closure. Sharp-edged orifice at measured back pressure, C_d = 0.61: −6.1 % to +1.3 % (subcooled). Venturi leading-edge cavity pressure 6–55 % below P_v(T₀) |
| [Tank self-pressurization](tank-self-pressurization-report.md): NASA TM-103804 | 3 heat fluxes, 4.89 m³ LH₂ tank | Measured rise rates; the paper's homogeneous model; analytic homogeneous reference | Lumped tank equals the analytic homogeneous rate to 4.1e-10 % and the paper's model to −3.9 % to +5.8 %. Measured rise 1.06, 2.47 and 3.04 times faster (stratification, not represented) |
| [Two-zone tank](two-zone-tank-report.md): SINDA/FLUINT Sample F, NASA TM-103804, TM-106476, Zimmerman 2015 | Sample F at 15 min, 3 K-Site heat fluxes, 5 pressurant-bound cases, 5 N₂O blowdowns; no sourced interfacial coefficient, so each case runs at h = 0 and at an equilibrium h as bounds | SINDA/FLUINT output and the logic emulation; measured rise rates and run-out pressures; the closed-form bounds of Van Dresar & Haberbusch; the analytic homogeneous rate | Sample F within 2 % of the deck except the vapor temperature (+2.08 %). K-Site: equilibrium bound 1.4e-4 from the analytic rate; measured rise 1.06, 2.47, 3.04 times the equilibrium bound and inside the bracket. Equilibrium pressurant bound within 0.245 %; ideal bound within 0.41 % at F1 = 0.99, −2.91 % at F1 = 0.95 from mixing in one ullage. N₂O run-out pressure −11.8 % to +1.8 % (equilibrium tank, adiabatic) |
| [Mixture tank](mixture-tank-report.md) | 1 case, 4-level dt study | RK4 of the lumped ullage ODE on the same Dalton mixture model | He into a He–N₂ ullage expelling a liquid across a massless diaphragm: P, T, V and outflow within 1.4e-4 relative at dt = 0.01 s, first order in dt (observed order 1.00); helium mass fraction exact to rounding |
| [Shuttle Modular Radiator System](mrs-report.md): LTV T169-28, NASA CR-140269 | 2 measured test points (TP1A and TP54, 16 panel outlets), a high-level system test of the thermal network | Measured panel outlet temperatures; the 1973 model's tabulated predictions; an independent first-principles hand calculation | Panel outlet error against the test, N = 8 segments per tube, over 16 outlets: RMS 5.21 F, max 7.71 F, bias +4.98 F (1973 model RMS 3.77 F, hand calculation 3.47 F). Agreement with the hand calculation 2.61 F RMS at N = 8, with a first-order discretization error removed by extrapolation. A 5 % change of the absorbed flux moves the TP1A outlets by about 5 F, the size of the offset to the test. Thermal network only, flows imposed, no hydraulic claim |
| [A-1 engine balance](engine-balance-report.md): NASA SP-125 design example | 1 design-point engine (750 klbf LOX/RP-1 gas-generator cycle), 31 published balance numbers compared, a nested pump and turbine power balance with the pressure budgets | The printed design values of Table 3-2 and the book's own power equations | See the report. Code-to-code against a published design example, not a measurement. Flows and station pressures at the design point are reproduced largely by the sizing of effective areas. At 7000 rpm the balance residual is the output (209 bhp, 0.77 % of the turbine power) and the nested iteration closes it at a shaft speed 0.47 % from 7000. Pc is +1.22 % and c* +2.16 % from the book through the CEA table. No turbine component, no shaft unknown, gas generator state imposed |
| [Code-to-code benchmarks](benchmarks-report.md): GFSSP and SINDA/FLUINT problems | 6 benchmarks (manual §8.3) | GFSSP output, SINDA/FLUINT output, analytic (fin solution, ε-NTU), independent RK4 | Achieved errors against each reference, with the gate alongside; see the table below |

Most of these reports are analytic verification. The compressible report
recreates a code-to-code study case for case, but its references are
analytic. The chilldown, choked-flow, tank self-pressurization and
Shuttle radiator reports are validation against experiment, and the
two-zone tank report mixes code-to-code, analytic and experimental
evidence; each reports its
disagreements as findings. The Shuttle radiator report is a small
system-level check of two measured traces. The benchmarks report states the reference type of every row: two
of its benchmarks are gated wholly or partly against analytic references,
and the SINDA/FLUINT sample problem is reproduced only through a logic-rule
emulation. Part B of the microfluidics report mixes classes: COMSOL values are
code-to-code, while the siphon, dilution-ratio, and bead-trap outcomes are
compared with measurements.

![Mach number along the Fanno-flow duct: OpenFLUME against the RK4 analytical reference](figures/compressible/fig06-fanno-mach.svg)

_Fanno flow, Mach number along the duct, from the
[compressible-flow report](compressible-report.md)._

![Heat-exchanger effectiveness error against the number of wall segments](figures/thermal/fig08-hx-segmentation.svg)

_Counterflow heat-exchanger segmentation study, from the
[thermal-network report](thermal-network-report.md). The ε–NTU discrepancy
shrinks as the wall is refined._

![Tank pressure during adiabatic blowdown through a choked orifice, solver against RK4 reference](figures/tank/fig03-blowdown-pressure.svg)

_Choked adiabatic blowdown, tank pressure, from the
[tank-transient report](tank-transient-report.md)._

## Code-to-code benchmarks

The manual's §8.3 lists six benchmarks, each gated by a test. The
[benchmarks report](benchmarks-report.md) gives the achieved values. The
gates in parentheses are pass bands:

| Benchmark | Reference type | Achieved (gate) |
| --------- | -------------- | --------------- |
| GFSSP Example 13, conduction rod with convection | Analytic fin solution (analytic verification) | Solid temperatures within 2.59 K (3.0 K); end heat flows −4.4 % and −5.6 % (7 %); energy balance 0.31 % (0.5 %) |
| N₂–N₂ counterflow heat exchanger (JANNAF 2024, Majumdar & LeClair) | Duty: ε-NTU (analytic); outlets: GFSSP output | Duty −0.84 % (5 %); outlets −0.38 K and +0.33 K (2.5 K) |
| GFSSP Example 5, water-water heat exchanger | GFSSP output | Hot outlet +0.44 K of 295.67 K (1.0 K); cold outlet +0.19 K of 290.94 K (0.5 K); duty −2.8 % (3 %) |
| Lee & Martin entrapped air (GFSSP Figure 10) | GFSSP output; independent RK4 rigid column | First peak −11 % of ≈1.90 MPa (15 %); against RK4 at refined step −6.1 % peak, +0.1 % time, 0.0 % period (8 %) |
| SINDA/FLUINT Sample Problem F, LH₂ no-vent fill | SINDA/FLUINT output; emulated with logic rules | At 15 min: fill −0.8 %, pressure −0.3 %, vapor temperature +0.8 %, liquid temperature +2.1 %, vent flow −1.9 % (±5 %; ±0.5 % pressure) |
| NURETH-16 gas-cooled reactor loop | Published trends only; geometry is representative | Qualitative |

See [OpenFLUME vs. GFSSP](../compare/gfssp.md) and
[OpenFLUME vs. SINDA/FLUINT](../compare/sinda-fluint.md) for what these
benchmarks do and do not show.

## Experimental corpora and trust levels

From [§8.4](../user-manual.md#_8-4-validation-against-experiment):

- NBS Report 9264 cryogenic chilldown (Brennan et al., 1966). Table 6 of
  the GFSSP Version 6 paper (AIAA 2015-3850) tabulates eighteen chilldown
  times from the report for saturated and subcooled LH₂ and LN₂. Eleven
  digitized oscillograph figures give forty-four station traces
  (10 195 samples), loaded from the source CSVs in
  [`validation/data/digitized/`](https://github.com/OpenFLUME/OpenFLUME/tree/main/validation/data/digitized)
  (`openflume_validation::data::nbs_trace`, source hash pinned by a test).
  - Trust levels come from the experimental record alone. Four subcooled
    hydrogen runs (Figs. 3, 4, 6, 7) are diagnostic only: their cold tails
    overlap so that they cannot be assigned to stations, or the valve opened
    before the chart's zero time. The other seven runs (twenty-eight traces,
    saturated and subcooled) are trusted; per-trace QC flags restrict which
    features may be compared. Every Table-6 row is solved and reported
    (fourteen trusted, four diagnostic only).
  - Model and digitized trace share one knee threshold, T_sat(P_local) + 15 K,
    and each solve starts from the run's measured initial wall temperature
    (271–307 K). The line follows GFSSP's layout (30 segments, 31 fluid nodes
    at N = 30).
  - Subcooled LN₂ depends on an unpublished input. Its knee waits on the
    outlet node turning liquid, which depends on the outlet pressure and on
    GFSSP's exit restriction, whose coefficient is not published. The rows
    are also numerically chaotic. The chilldown report gives them as
    sensitivities in "Outlet pressure and the exit restriction" and
    "Numerical reproducibility of the subcooled-LN₂ rows".
  - Single-phase chilldown surrogates match the plateau-then-plunge shape only.
    They are not comparable on absolute times and are asserted as trends.

Cryogenic chilldown is the least mature area of the code.

Three further experimental comparisons have their own reports (above):
critical flow of nitrogen and methane through nozzles and a sharp-edged
orifice (NASA TP-1484, TM X-71760), Hord's liquid-hydrogen venturi
cavitation (NASA CR-2054), and the self-pressurization of a liquid-hydrogen
tank (NASA TM-103804). Their datasets are loaded by
the validation crate from the CSVs under `validation/data/digitized/`
(`openflume_validation::data::experimental`, embedded at build time), with a
source hash pinned by `crates/validation/tests/experimental_data.rs`.

The repository carries further digitized datasets under
[`validation/data/digitized/`](https://github.com/OpenFLUME/OpenFLUME/tree/main/validation/data/digitized) that no
report uses: Hord's hydrofoil and ogive cavitation series, the other
NASA tank tests (no-vent fill, pressurant injection, vent systems), further
chilldown studies, and two-phase boiling pressure-drop data. The choked-flow
and tank reports state why the ones in their directories were left out.
They are reference data. No validation claim rests on them.

## Correlation status

Closure correlations are where network codes most often go wrong.
[§8.5](../user-manual.md#_8-5-correlation-status) records the status of each
one. Swamee–Jain and Dittus–Boelter are standard. Miropolskii film boiling is
used as GFSSP uses it for chilldown. Darr–Hartwig is verified structurally
against its published equations, inside an LH₂ / vertical-upflow / 1 g
envelope. TT-WF has research status and is not validated. A custom expression
is the user's responsibility.

## Result provenance

Every run hashes the configuration that produced it. If the model is edited
after a run, that result is marked stale. Exports and sweep CSVs carry
the model name, a solver-settings summary, and the config hash
([§8.7](../user-manual.md#_8-7-result-provenance)).

## Reporting a disagreement

If OpenFLUME disagrees with a reference you trust,
[open an issue](https://github.com/OpenFLUME/OpenFLUME/issues/new/choose).
A well-documented disagreement is a welcome contribution. The bug-report
template asks for:

- the reference value and its source (analytical, published benchmark, or
  experiment);
- the tolerance you consider acceptable;
- units and assumptions;
- the model, as an attached `.fn` file or a pasted JSON config.

New validation cases are welcome too. See
[CONTRIBUTING.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/CONTRIBUTING.md). Numerical claims must state their
reference, tolerance, and units. Do not relax tolerances without physical or
numerical justification. Do not submit export-controlled material.
