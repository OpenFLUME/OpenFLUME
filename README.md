# OpenFLUME

![OpenFLUME](docs/public/logo.svg)

[![CI](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/ci.yml/badge.svg)](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/ci.yml)
[![Deploy demo](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/deploy.yml/badge.svg)](https://github.com/OpenFLUME/OpenFLUME/actions/workflows/deploy.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![DOI](https://zenodo.org/badge/1341200353.svg)](https://doi.org/10.5281/zenodo.22051608)
[![PyPI](https://img.shields.io/pypi/v/openflume.svg)](https://pypi.org/project/openflume/)
[![Docs](https://img.shields.io/badge/docs-openflume.github.io-197cb4.svg)](https://openflume.github.io/)

**OpenFLUME** (Open **FLU**id **M**odel **E**nvironment) is a finite-volume thermo-fluid network simulator written in Rust. It runs as a native desktop app, in the browser (WebAssembly), from a command line, and from Python. Inspired by NASA GFSSP and SINDA/FLUINT, it solves coupled mass, momentum, and energy equations on arbitrary pipe-and-node networks using a Newton–Raphson steady solver and a backward-Euler transient solver.

**[Try it in your browser →](https://openflume.github.io/OpenFLUME/)** — no install, no account, nothing leaves your machine. · **[Documentation →](https://openflume.github.io/)**

Open a working model with one click: [tank blowdown](https://openflume.github.io/OpenFLUME/#example=tank-blowdown) · [cryogenic line chilldown](https://openflume.github.io/OpenFLUME/#example=cryogenic-line-cooldown) · [LOX/RP-1 thruster startup](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-transient-startup) · [spacecraft radiator loop](https://openflume.github.io/OpenFLUME/#example=spacecraft-radiator-panel-ammonia-loop-heat-pipe) · [all examples](https://openflume.github.io/examples.html)

![OpenFLUME demo: open an example, run a tank blowdown, plot pressure, color the canvas by pressure](docs/figures/demo.gif)

---

## What It Is

A local-first engineering tool for modeling 1-D fluid flow networks. It pairs a visual node-and-branch editor with a self-contained Rust solver library (`openflume-core`). One code base builds the editor for the desktop (native window) and for the browser (WebAssembly, where the solver runs in a Web Worker and nothing leaves your machine). The same solver backs the `openflume` command line and the `openflume` Python package, so all four give identical results. The command line can also serve the web build and a local component-file directory.

It is a lumped-parameter code. With `momentumFlux` and `kineticEnergy` enabled, it extends the network model with quasi-1-D compressible-flow effects, supporting subsonic and seeded supersonic solutions as well as friction-, heat-, and area-driven choking. Shock capture, Rankine–Hugoniot jumps, and acoustic wave propagation are out of scope. See [Limitations](#limitations) below.

## Capabilities

| Area                        | Summary                                                                                                                                                                                                                                                                                     |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Solvers**                 | Newton–Raphson steady-state solver with convergence aids for difficult cases. Backward-Euler transient solver with fixed or adaptive time steps.                                                                                                                                            |
| **Components**              | 19 branch types: `areaChange`, `bend`, `capillaryChannel`, `cavitatingVenturi`, `checkValve`, `customResistance`, `dpTable`, `dynamicCheckValve`, `flowSource`, `heatedPipe`, `orifice`, `pipe`, `pump`, `rectChannel`, `regulator`, `reliefValve`, `resistance`, `userComponent`, `valve`. |
| **Fluids**                  | Incompressible, ideal gas, compressible liquid, and real fluid with a 124-fluid HEOS catalogue (a pure-Rust implementation of CoolProp's Helmholtz-energy equations of state, verified against CoolProp).                                                                                                                                                                      |
| **Conjugate heat transfer** | Coupled fluid–solid thermal modeling with conduction, convection, and radiation, plus a sourced catalogue of temperature-dependent material properties.                                                                                                                                     |
| **Compressible flow**       | Opt-in quasi-1-D compressible flow for every fluid model, with stagnation-enthalpy transport and per-branch Mach-number calculations.                                                                                                                                                       |
| **Two-phase**               | Transient homogeneous-equilibrium model (HEM) for real fluids, with Miropolskii film boiling for conjugate heat transfer.                                                                                                                                                                   |
| **Reacting flows**          | Transient multi-species flow with node-level Arrhenius kinetics and CEA-coupled combustion junctions.                                                                                                                                                                                       |
| **Microfluidics**           | Rectangular microchannels with the exact laminar duct law, and capillary channels: Washburn filling with displaced-gas resistance, capillary pumps, stop/burst and trigger valves, and air-trap detection, with an event log.                                                               |
| **Transient momentum**      | Optional fluid inertia `(L/A)·dṁ/dt` on pipe branches and trapped-gas cushions `P·V_gⁿ = const` on internal nodes.                                                                                                                                                                          |
| **Workflow**                | Visual network editing with subnetworks and notes, selection repeat and pipe splitting for line discretization, parameter sweeps, named variants, convergence diagnostics, provenance-tracked run history, `.fn` text files, and 14 built-in examples.                                      |
| **Extensibility**           | Custom pressure-drop tables, resistance models, sandboxed [Rhai](https://rhai.rs) user components, stateful lifecycle registers, stop conditions, and transient PID control.                                                                                                                                         |

## Quick Start

Requires a stable Rust toolchain (1.90 or newer; install with [rustup](https://rustup.rs)).

```bash
git clone https://github.com/OpenFLUME/OpenFLUME.git
cd OpenFLUME
cargo run -p openflume-app --release     # desktop editor
```

Other ways in:

| You want                       | Run                                                                                                                                    |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| The editor in a browser        | `cargo install trunk --locked`, `rustup target add wasm32-unknown-unknown`, then `cd crates/app && trunk serve` (http://127.0.0.1:8080) |
| A static web build to host     | `cd crates/app && trunk build --release` (output in `crates/app/dist`)                                                                  |
| The command line               | `cargo install --path crates/cli` (installs `openflume`; see [Command line](docs/cli.md))                                               |
| Python                         | `pip install openflume` (see [Python package](docs/python.md))                                                                          |
| The solver as a Rust library   | depend on `crates/core` (`openflume-core`); see [§5.5 of the manual](docs/user-manual.md#55-using-the-core-as-a-library)                |

Then run something immediately:

1. Open the **Examples ▾** dropdown in the toolbar.
2. Select **"Sanity: orifice hand-calc"** and click **Run**. It converges to a closed-form result you can check by hand.
3. Select **"Tank blowdown"** — a transient ideal-gas tank venting through an orifice — and click **Run** to see time-history charts.

Or, without the editor: `openflume solve example:sanity-orifice-hand-calc`.

The [user's manual](docs/user-manual.md) walks through this in detail, and OpenFLUME is also usable as a library; see [§5.5 Using the Core as a Library](docs/user-manual.md#55-using-the-core-as-a-library).

### From Python

The core is also available as a Python package: a native extension built from the same Rust crates, with no other runtime to install.

```bash
pip install openflume
```

```python
import openflume as of

result = of.load("feed_system.fn").solve()   # a model saved from the app
print(result.converged, result.node("tank")["pressure"])
```

See [Python package](docs/python.md) for the API, parallel sweeps, and the trust model. Wheels cover Linux (glibc and musl, x86_64 and aarch64), macOS and Windows x86_64; on other platforms pip falls back to the old 0.4.1 package, so require `openflume>=0.5` there (see [Other platforms](docs/python.md#how-it-works)).

### Running tests

```bash
cargo test                                          # fast tier: every pull request
cargo test --workspace --features scientific        # adds the scientific, benchmark and real-fluid suites
cargo test --workspace --features scientific -- --include-ignored   # adds slow sweeps and convergence studies
cargo run -p openflume-validation --bin openflume-report -- check   # regenerate every validation report and compare with docs/validation
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full test tiers and the pull-request gate.

## Documentation

The documentation is published at **[openflume.github.io](https://openflume.github.io/)**, with a [getting-started guide](https://openflume.github.io/guides/getting-started.html), tutorials, an [examples gallery](https://openflume.github.io/examples.html), [notes for GFSSP and SINDA/FLUINT users](https://openflume.github.io/guides/from-gfssp.html), and [teaching labs](https://openflume.github.io/teach/). The site is built from this repository's `docs/` folder with VitePress (`cd site && npm ci && npm run dev`; Node.js is needed only for the documentation site).

The **[user manual](docs/user-manual.md)** provides the complete reference for network definitions, units and sign conventions, data structures and fields, component equations, solution methods, the interface, fourteen worked examples, and verification results.

| Document                                             | Covers                                                                            |
| ---------------------------------------------------- | --------------------------------------------------------------------------------- |
| [User's manual](docs/user-manual.md)                 | Everything. Start here.                                                           |
| [Architecture](docs/architecture.md)                 | Crate structure, solver runner, testing strategy, simulation variants, and the provenance of the Rust port |
| [Command line](docs/cli.md)                          | `openflume solve`, `validate`, `convert`, `sweep`, `fluids`, `serve`              |
| [Combustion](docs/combustion.md)                     | CEA-coupled reacting junctions and species transport                              |
| [Python package](docs/python.md)                     | `pip install openflume`: Python API, sweeps, numpy/pandas output                  |
| [User code](docs/usercode.md)                        | Embedded components, registers, logic, controllers                                |
| [Parameter bindings](docs/parameter-bindings.md)     | Formula-bound fields and convection correlations                                  |
| [Fluid catalogue](docs/fluid-catalogue.md)           | The 124-fluid HEOS catalogue and the pure-Rust `openflume-heos` backend           |
| [Solid properties](docs/solid-properties-results.md) | Material catalogue and validity ranges                                            |
| [Solver convergence](docs/solver-convergence.md)     | Diagnosing a solve that will not converge                                         |

The full index is in [docs/README.md](docs/README.md).

## Verification

Verification evidence is split into three deliberately distinct classes, and every case is labeled with which one it belongs to:

1. **Analytic verification** — closed-form comparison, where a discrepancy is a code defect.
2. **Code-to-code benchmarking** — agreement with GFSSP or SINDA/FLUINT, which inherits the other code's assumptions.
3. **Validation against experiment** — comparison to digitized published test data.

Thirteen validation reports are regenerated from live solves, not transcribed:

| Report                                                                           | Contents                                                                                                          |
| -------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| [Incompressible hydraulics](docs/validation/incompressible-hydraulics-report.md) | Hagen–Poiseuille, Darcy–Weisbach, parallel splits, Hardy-Cross loops, pump operating point                        |
| [Compressible flow](docs/validation/compressible-report.md)                      | Case-for-case recreation of the NASA GFSSP TFAWS-2007 verification paper                                          |
| [Thermal network](docs/validation/thermal-network-report.md)                     | Composite walls, radiation–convection equilibrium, lumped cooldown, ε–NTU exchangers, Anzelius–Schumann chilldown |
| [Fluid transient](docs/validation/fluid-transient-report.md)                     | Rigid-column surge, gas-spring oscillation, polytropic compression                                                |
| [Tank transient](docs/validation/tank-transient-report.md)                       | Choked blowdown, dt convergence, two-tank equalization, fill heating                                              |
| [Combustion](docs/validation/combustion-report.md)                               | CEA identities, frozen c, injector and chamber balances, quasi-1-D nozzle, regen wall stack                       |
| [Microfluidics](docs/validation/microfluidics-report.md)                         | Rectangular-duct and capillary closures; six published microfluidic networks rebuilt from their papers            |
| [Code-to-code benchmarks](docs/validation/benchmarks-report.md)                  | GFSSP and SINDA/FLUINT problems: reference type, achieved error, and CI gate for each                             |
| [Chilldown](docs/validation/chilldown-report.md)                                 | NBS 9264 LN₂/LH₂ transfer-line chilldown: experiment, GFSSP's published predictions, and OpenFLUME                |
| [Choked flow](docs/validation/choked-flow-report.md)                             | Cryogenic nozzle and orifice critical flow (NASA TP-1484, TM X-71760); Hord LH₂ venturi cavitation                |
| [Tank self-pressurization](docs/validation/tank-self-pressurization-report.md)   | Heated 4.89 m³ LH₂ tank (NASA TM-103804) against the lumped homogeneous tank                                      |
| [Shuttle Modular Radiator System](docs/validation/mrs-report.md)                 | Thermal-vacuum test points 1A and 54 (NASA CR-140269): 16 panel outlet temperatures, system level                 |
| [A-1 engine balance](docs/validation/engine-balance-report.md)                   | 750 klbf LOX/RP-1 gas-generator engine balance (NASA SP-125 design example), system level                         |

The chilldown, choked-flow, tank self-pressurization and radiator reports are validation against experiment, using digitized data with cited provenance: NBS Report 9264 cryogenic chilldown, NASA critical-flow measurements for nitrogen and methane, Hord's liquid-hydrogen venturi cavitation data, a NASA liquid-hydrogen tank self-pressurization test, and the Shuttle radiator thermal-vacuum test. Each states per-dataset trust levels, assigned from the quality of the experimental record rather than from the model's error — trusted runs are separated from diagnostic-only runs — and reports disagreements as findings, including the regimes where a closure does not apply. See [§8 Verification and Validation](docs/user-manual.md#8-verification-and-validation) for the full record, tolerances, and the correlation status table.

Continuous integration reruns the complete scientific validation suite weekly. Version 0.5.0 is a Rust rewrite of the earlier TypeScript implementation; the verification record was carried over and re-checked, as described under [Provenance of the Rust port](docs/architecture.md#provenance-of-the-rust-port). The regenerated reports differ from the TypeScript-era ones only in round-off-level residuals and wall-clock statements, except for the subcooled liquid-nitrogen rows of the [chilldown report](docs/validation/chilldown-report.md), which are sensitive to the equation-of-state implementation (see [§8.4](docs/user-manual.md#84-validation-against-experiment)).

## Checking the Results

The project is built so that you do not have to take any of it on trust:

- Every validation report is regenerated from live solves by the [`openflume-validation`](crates/validation/) crate (`openflume-report`), not written by hand; `openflume-report check` regenerates them all and compares with the committed text.
- Every numerical claim states its reference, tolerance, units, and assumptions.
- Benchmarks run against published NASA GFSSP and SINDA/FLUINT cases and against digitized experimental data with cited provenance.
- Correlations that are not validated are labeled as not validated. See [§8.5 Correlation Status](docs/user-manual.md#85-correlation-status).
- The full validation suite runs in CI weekly, not just at release.

Check it rather than trust it. If you find a case where OpenFLUME disagrees with a reference you trust, please [open an issue](https://github.com/OpenFLUME/OpenFLUME/issues/new/choose) — a well-documented disagreement, with its reference and tolerance, is the single most useful contribution this project can receive.

## Limitations

The main scope limitations are:

- **No shock capture** — no Rankine–Hugoniot jump condition, so shock position, over-expanded operation, and supersonic → subsonic transitions are out of scope. Thrust is not computed.
- **No acoustic wave propagation** — lumped fluid inertia captures bulk surge, but there is no method-of-characteristics water-hammer solution.
- **Cavitation only at the venturi closure** — no general cavitation-inception check on pumps, valves, or low-pressure nodes.
- **Turbomachinery is a pump curve** — no compressor or turbine maps, and no shaft-work term in the energy equation.
- **No general junction mixing** — outside a declared CEA reacting junction, unlike fluids may not meet at a node; couple them through a solid wall.
- **Two-phase is HEM** — accurate for dispersed, high-mixing, or low-quality flows; under-predicts pressure drop at high void fraction. Lockhart–Martinelli multipliers are not yet implemented.
- **User code is sandboxed, but it is still your physics** — embedded components are [Rhai](https://rhai.rs) scripts run in a restricted engine (no file or network access, no clock, bounded operations). A component cannot harm your machine, but it can return any pressure drop it likes, so review it like any other model input. See [SECURITY.md](SECURITY.md).
- **Steady closed ideal-gas loops** are singular without a pressure anchor; use a small leak or run in transient mode.

The authoritative, fully-qualified list is [§1.7 Scope Boundaries](docs/user-manual.md#17-scope-boundaries) in the user's manual.

## Roadmap

- [x] Multi-fluid networks (isolated continua, mixed EOS classes) with per-branch fluid context for user components
- [x] Kinetic-energy (stagnation-enthalpy) term in the energy balance, any EOS, steady or transient
- [x] Compressible duct flow: Fanno/Rayleigh choking and quasi-1-D converging–diverging nozzles
- [x] Reacting flows: transient species transport with stiff chemistry, and CEA-coupled reacting junctions
- [ ] Steady species transport and shifting-equilibrium downstream combustion
- [ ] Lockhart–Martinelli separated-flow pressure-drop multipliers
- [ ] Shock capture (Rankine–Hugoniot jump, over-expanded and separated nozzles, thrust)
- [ ] Distributed acoustic wave propagation (method of characteristics) for water hammer
- [ ] Cavitation-inception warnings on pumps, valves, and low-pressure liquid nodes
- [ ] Higher-order stiff chemistry integrator (Rosenbrock or BDF2+) to replace node-local BDF1

## Contributing

Contributions are welcome, particularly validation cases and disagreements with published references. Please read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request — numerical claims must state their reference, tolerance, and units, and contributions must not include export-controlled material.

Project policies: [Code of Conduct](CODE_OF_CONDUCT.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md)

## How to Cite

If this software contributes to your research, please cite it. See [CITATION.cff](CITATION.cff) for current metadata, or use:

> Rising, J. (2026). OpenFLUME: Open FLUid Model Environment (v0.5.0). Zenodo. [https://doi.org/10.5281/zenodo.22051608](https://doi.org/10.5281/zenodo.22051608)

## License

[MIT](LICENSE)

## Third-party notices

`crates/heos` (`openflume-heos`) is a Rust port of the Helmholtz-energy (HEOS)
backend of [CoolProp](https://github.com/CoolProp/CoolProp) and embeds
CoolProp's fluid data (`crates/heos/data/fluids.bin`). CoolProp is
Copyright (c) 2012-2018 Ian H. Bell and other CoolProp developers and is
distributed under the MIT License; its notice is in
[crates/heos/LICENSE-CoolProp](crates/heos/LICENSE-CoolProp).
