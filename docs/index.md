---
layout: home
title: OpenFLUME
titleTemplate: Open-source thermo-fluid network solver
description: Open-source thermo-fluid network solver in the class of NASA GFSSP and SINDA/FLUINT. Runs on the desktop, in the browser, from a command line and from Python. Steady and transient, real fluids, two-phase flow, conjugate heat transfer.

hero:
  name: OpenFLUME
  text: An open-source thermo-fluid network solver.
  tagline: Model rocket feed lines, spacecraft cooling loops and other fluid systems as nodes and branches. Runs on your desktop, in your browser, from a command line or from Python. Checked against analytic solutions, other codes and experiments.
  # After the download button (site/.vitepress/theme/HeroActions.vue).
  links:
    - text: Launch the web app
      link: https://openflume.github.io/OpenFLUME/
      target: _self
    - text: Get started in 5 minutes
      link: /guides/getting-started
    - text: See the verification record
      link: /validation/

features:
  - title: Nothing to install, nothing uploaded
    details: The browser build runs the whole solver, real-fluid properties included, as WebAssembly on your machine. The desktop build is one native binary. Both work on locked-down machines and with sensitive models.
  - title: Propulsion and thermal hardware
    details: Tanks, feed lines, orifices, valves, regulators, cavitating venturis, pumps, heated pipes, regenerative cooling, cryogenic chilldown, radiator loops and CEA-coupled combustion junctions.
  - title: Steady and transient
    details: A Newton–Raphson steady solver and a backward-Euler transient solver with adaptive time steps. Fluid inertia, trapped-gas cushions, schedules, PID control and stop conditions.
  - title: Real fluids, two-phase, compressible
    details: 124 fluids from CoolProp's Helmholtz-energy equations of state, implemented in Rust and verified against CoolProp, plus CoolProp's incompressible coolants. Homogeneous-equilibrium two-phase flow. Opt-in quasi-1-D compressible flow with Fanno and Rayleigh choking and converging–diverging nozzles.
  - title: Generated verification reports
    details: Thirteen validation reports are generated from live solves, each labeled analytic, code-to-code or experimental. CI reruns the full scientific suite weekly.
  - title: Scriptable from Python
    details: pip install openflume runs the same solver from Python, with parallel sweeps and NumPy and pandas output. The openflume command line solves, validates, converts and sweeps models. Save a model in the editor and solve it in a notebook.
  - title: MIT licensed
    details: Every equation, closure and tolerance is in the user manual, and the source is on GitHub. Cite it with the Zenodo DOI.
---

<video class="home-screenshot" autoplay loop muted playsinline poster="/demo-poster.png" aria-label="A cryogenic transfer line chills down: the canvas colors each station by temperature as the quench front moves down the line, and the plot follows the wall temperature."><source src="/demo.webm" type="video/webm"><source src="/demo.mp4" type="video/mp4"></video>

## Try a model now

Each link opens a working model in the app:

| Model                                                                                                                        | What it shows                                                                 |
| ---------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------- |
| [Sanity: orifice hand-calc](https://openflume.github.io/OpenFLUME/#example=sanity-orifice-hand-calc)                         | A steady result you can check by hand                                         |
| [Tank blowdown](https://openflume.github.io/OpenFLUME/#example=tank-blowdown)                                                | Transient ideal-gas tank venting through a choked orifice                     |
| [Cryogenic line cooldown](https://openflume.github.io/OpenFLUME/#example=cryogenic-line-cooldown)                            | Two-phase chilldown of a cryogenic transfer line with conjugate heat transfer |
| [LOX/RP-1 thruster (transient startup)](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-transient-startup)  | Feed system, CEA-coupled combustion chamber and regen-cooled nozzle           |
| [Spacecraft radiator panel](https://openflume.github.io/OpenFLUME/#example=spacecraft-radiator-panel-ammonia-loop-heat-pipe) | Ammonia loop with a radiating panel                                           |
| [Capillary circuit](https://openflume.github.io/OpenFLUME/#example=capillary-circuit-stop-plus-trigger-valve)                | Microfluidic stop and trigger valves                                          |

All 15 built-in models are in the [examples gallery](./examples.md).

## Limits

OpenFLUME 0.5.0 is alpha software. It is a lumped-parameter network code. It has no shock capture, no method-of-characteristics water hammer, and two-phase flow is homogeneous equilibrium only. The [scope boundaries](./user-manual.md#_1-7-scope-boundaries) list every limitation. If it disagrees with a reference you trust, [open an issue](https://github.com/OpenFLUME/OpenFLUME/issues/new/choose) with the reference and its tolerance.

New here? Start with the [5-minute guide](./guides/getting-started.md). Coming from GFSSP or SINDA/FLUINT? Read [the migration notes](./guides/from-gfssp.md). Teaching a course? See the [educator kit](./teach/index.md).
