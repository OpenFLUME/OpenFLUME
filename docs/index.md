---
layout: home
title: OpenFLUME
titleTemplate: Open-source thermo-fluid network solver
description: GFSSP / SINDA-FLUINT-class thermo-fluid network solver written in Rust that runs on your desktop, entirely in your browser, from a command line, or from Python. Steady and transient, real fluids, two-phase, conjugate heat transfer. Verified against NASA benchmarks.

hero:
  name: OpenFLUME
  text: An open-source thermo-fluid network solver.
  tagline: Model rocket feed lines, spacecraft cooling loops, and other fluid systems as nodes and flow paths. MIT-licensed, runs on your desktop, in your browser, from a command line or from Python, and validated against analytic solutions, other codes, and experiments.
  actions:
    - theme: brand
      text: Launch the app
      link: https://openflume.github.io/OpenFLUME/
      target: _self
    - theme: alt
      text: Get started in 5 minutes
      link: /guides/getting-started
    - theme: alt
      text: See the verification record
      link: /validation/

features:
  - title: Zero install, local-first
    details: The browser build runs the whole solver, real-fluid properties included, as WebAssembly in a Web Worker, and the desktop build is one native binary. Nothing is uploaded, so it works on locked-down machines and with sensitive models.
  - title: Built for propulsion and thermal work
    details: Tanks, feed lines, orifices, valves, regulators, cavitating venturis, pumps, heated pipes, regenerative cooling, cryogenic chilldown, radiator loops, and CEA-coupled combustion junctions.
  - title: Steady and transient
    details: A Newton–Raphson steady solver and a backward-Euler transient solver with adaptive time steps. Fluid inertia, trapped-gas cushions, schedules, PID control, and stop conditions.
  - title: Real fluids, two-phase, compressible
    details: A 124-fluid CoolProp HEOS catalogue, served by a pure-Rust equation-of-state backend verified against CoolProp, and a homogeneous-equilibrium two-phase model. Opt-in quasi-1-D compressible flow with Fanno/Rayleigh choking and converging–diverging nozzles.
  - title: Generated verification reports
    details: Thirteen validation reports are generated from live solves, each labeled analytic, code-to-code, or experimental. CI reruns the full scientific suite weekly.
  - title: Scriptable from Python
    details: pip install openflume drives the same Rust solver core from Python, with parallel sweeps and NumPy/pandas output, and the openflume command line solves, validates, converts and sweeps models. Save a model from the app and solve it in a notebook.
  - title: MIT licensed and auditable
    details: Every equation, closure, and tolerance is documented in the user manual, and the source is on GitHub. Cite it with the Zenodo DOI.
---

<video class="home-screenshot" autoplay loop muted playsinline poster="/demo-poster.png" aria-label="A cryogenic transfer line chills down: the canvas colors each station by temperature as the quench front moves down the line, and the plot follows the wall temperature."><source src="/demo.webm" type="video/webm"><source src="/demo.mp4" type="video/mp4"></video>

## Try a model now

Each link opens a working model in the app:

| Model                                                                                                                        | What it shows                                                                 |
| ---------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| [Sanity: orifice hand-calc](https://openflume.github.io/OpenFLUME/#example=sanity-orifice-hand-calc)                         | A steady result you can check by hand                                         |
| [Tank blowdown](https://openflume.github.io/OpenFLUME/#example=tank-blowdown)                                                | Transient ideal-gas tank venting through a choked orifice                     |
| [Cryogenic line cooldown](https://openflume.github.io/OpenFLUME/#example=cryogenic-line-cooldown)                            | Two-phase chilldown of a cryogenic transfer line with conjugate heat transfer |
| [LOX/RP-1 thruster (transient startup)](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-transient-startup)  | Feed system, CEA-coupled combustion chamber, and regen-cooled nozzle          |
| [Spacecraft radiator panel](https://openflume.github.io/OpenFLUME/#example=spacecraft-radiator-panel-ammonia-loop-heat-pipe) | Ammonia loop with a radiating panel                                           |
| [Capillary circuit](https://openflume.github.io/OpenFLUME/#example=capillary-circuit-stop-plus-trigger-valve)                | Microfluidic stop and trigger valves                                          |

All 15 built-in models are in the [examples gallery](./examples.md).

## Where it stands

OpenFLUME is **alpha** software (v0.5.0, a Rust rewrite of the earlier TypeScript implementation): a lumped-parameter network code (not CFD) with no shock capture, no method-of-characteristics water hammer, and HEM-only two-phase flow. The [scope boundaries](./user-manual.md#_1-7-scope-boundaries) list every limitation. If it disagrees with a reference you trust, [open an issue](https://github.com/OpenFLUME/OpenFLUME/issues/new/choose) with the details; well-documented disagreements are the most useful contributions.

New here? Start with the [5-minute guide](./guides/getting-started.md). Coming from GFSSP or SINDA/FLUINT? Read [the migration notes](./guides/from-gfssp.md). Teaching a course? See the [educator kit](./teach/index.md).
