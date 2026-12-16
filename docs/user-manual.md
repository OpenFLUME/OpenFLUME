<p align="center">
  <img src="./public/logo.svg" alt="OpenFLUME" width="320" />
</p>

# OpenFLUME, Version 0.5.0

_Open FLUid Model Environment_

## User's Manual

John Rising

---

**Document status:** This manual covers OpenFLUME v0.5.0 (the Rust implementation) and is maintained within the repository. In the event of a conflict between this documentation and the source code, the persisted types in [`crates/core/src/schema/`](../crates/core/src/schema/) and the validator in [`crates/core/src/validate/`](../crates/core/src/validate/) serve as the authoritative source of truth. The interface screenshots in sections 2 and 6 were captured from the 0.4.1 web application; the editor in 0.5.0 has the same layout and behavior, with the differences listed at the start of section 6, and its look differs.

**How to cite.** See [CITATION.cff](../CITATION.cff), or:

> Rising, J. (2026). _OpenFLUME: Open FLUid Model Environment_ (v0.5.0).
> [https://github.com/OpenFLUME/OpenFLUME](https://github.com/OpenFLUME/OpenFLUME)

---

## Preface

The aerospace industry has long needed an accessible, open-source tool for thermal-fluid network analysis. While legacy codes like NASA's GFSSP and C&R Technologies' SINDA/FLUINT are highly capable and validated, they can be difficult to extend, challenging to automate, and largely inaccessible to students, researchers, and engineers without institutional licenses. As a result, many organizations build their own proprietary network solvers—duplicating effort, repeating common mistakes, and re-running the same validation benchmarks without contributing to a shared foundation.

OpenFLUME aims to break this cycle. It solves this same class of problems using a proven finite-volume network formulation, provided entirely open-source.

Although a visual editor is provided, the solver core is a plain Rust library with no user-interface dependency, also available as a command line and a Python package, so it can be integrated into a research pipeline. The tool is designed to be easily understood and clear, so simulations can be created programmatically.

This manual is organized so that a new user can stop after section 2 and still
run a useful model. Section 1 introduces the method and limitations. Section 2 installs the program and walks through a first simulation.
Sections 3 and 4 describe the data structure and the mathematical formulation. Section 5 covers program
structure and scripting. Section 6 describes the interface. Section 7 describes example problems, and section 8 records verification and validation.

An engineer with an undergraduate background in fluid mechanics and heat transfer
should be able to build a defensible model from this manual.

---

## Executive Summary

OpenFLUME (Open FLUid Model Environment) is a finite-volume, general-purpose program for
simulating arbitrary thermo-fluid networks, in both steady state and transient
operation. The system under analysis is discretized into **fluid nodes**,
**branches**, **solid nodes**, and **conductors**. Scalar properties like pressure,
temperature, density, enthalpy, quality, and species composition are computed at
nodes; mass flow rates are computed in branches and heat transfer rates in
conductors.

The program is written in Rust and runs entirely on your machine: as a native
desktop application, or in a web browser as a WebAssembly build. A visual network
editor is backed by a solver that executes on a separate thread (a Web Worker in
the browser) so that long runs do not block the interface. Models are saved as
`.fn` text files and autosaved locally (to a configuration directory, or to
browser storage in the web build). Everything runs locally, and nothing is
transmitted to a server. The same solver is available from a command line
(`openflume`) and as a Python package.

Four equation-of-state classes are supported: constant-density incompressible
liquid, ideal gas with user-settable gas constants, thermal-expansion liquids (for
buoyancy-driven circulation), and real fluid through a pure-Rust implementation
of CoolProp's Helmholtz-energy equations of state.
Nineteen branch component
types model momentum sources and sinks: pipe, orifice, cavitating venturi,
generic resistance, valve, check valve, dynamic check valve, relief valve, pump,
bend, area change, flow source, pressure regulator, heated pipe, tabulated
pressure drop, Reynolds-dependent custom resistance, rectangular channel,
capillary channel, and user-authored components.
Conjugate heat transfer is available through solid lumped
masses and ambient reservoirs linked by conduction, convection, and radiation
conductors, with a temperature-dependent material catalogue and five
convection heat-transfer models including two cryogenic chilldown correlations.
CEA-coupled reacting junctions (steady or transient) support LOX/RP-1 and
LOX/methane combustors, while the separate species-transport path supports
transient ideal-gas chemistry.

The steady-state solver uses a coupled Newton–Raphson method to simultaneously resolve mass and momentum residuals. In challenging convergence scenarios, it leverages an analytic Jacobian (computed via forward-mode automatic differentiation), trust-region dogleg globalization, and pseudo-transient continuation. Transient simulations use a fully implicit backward-Euler scheme, supporting both fixed and variable time steps. Advanced optional capabilities include lumped fluid inertia, trapped-gas cushions, multi-species advection with stiff Arrhenius kinetics, declarative logic registers, transient PID control, and parameter sweeps (in the editor's Sweep tab, from the command line and from Python).

Fourteen example problems ship with the program, spanning hand-checkable sanity
cases, engineering applications, and published benchmarks.

---

## Nomenclature

| Symbol        | Quantity                                                                                    | Unit              |
| ------------- | ------------------------------------------------------------------------------------------- | ----------------- |
| $A$           | flow or heat transfer area                                                                  | m²                |
| $a$           | speed of sound                                                                              | m/s               |
| $C$           | quadratic loss coefficient, $1/(2\rho C_d^2 A^2)$                                           | 1/(kg·m)          |
| $C_d$         | discharge coefficient                                                                       | —                 |
| $d$           | orifice or pipe bore (diameter ratio $\beta = d/D$)                                         | m                 |
| $c$           | damping coefficient (dynamic check valve)                                                   | N·s/m             |
| $c_p$         | specific heat at constant pressure                                                          | J/(kg·K)          |
| $c_v$         | specific heat at constant volume                                                            | J/(kg·K)          |
| $D$           | diameter (hydraulic)                                                                        | m                 |
| $F$           | radiation view factor; also force ($F_\text{preload}$)                                      | —; N              |
| $f$           | Darcy friction factor                                                                       | —                 |
| $G$           | mass flux                                                                                   | kg/(m²·s)         |
| $g$           | gravitational acceleration, 9.80665                                                         | m/s²              |
| $h$           | specific enthalpy; also liquid height (hydrostatic-column check)                            | J/kg; m           |
| $h_0$         | stagnation enthalpy, $h + \tfrac12 v^2$                                                     | J/kg              |
| $h_c$         | convection heat transfer coefficient (property panel: Specified h)                          | W/(m²·K)          |
| $\mathbf{J}$  | Jacobian of the residual                                                                    | —                 |
| $K$           | loss coefficient, including $K_{90}$, $K_\text{bend}$, $K_\text{exp}$, $K_\text{con}$       | —                 |
| $k$           | thermal conductivity; also spring stiffness                                                 | W/(m·K); N/m      |
| $L$           | length                                                                                      | m                 |
| $M$           | Mach number, $v/a$                                                                          | —                 |
| $\dot m$      | mass flow rate                                                                              | kg/s              |
| $m$           | mass                                                                                        | kg                |
| $\mathrm{Nu}$ | Nusselt number                                                                              | —                 |
| $n$           | polytropic index                                                                            | —                 |
| $O/F$         | oxidizer-to-fuel mass ratio                                                                 | —                 |
| $P$           | pressure                                                                                    | Pa                |
| $P_v$         | saturation (vapor) pressure                                                                 | Pa                |
| $\mathrm{Pr}$ | Prandtl number                                                                              | —                 |
| $p$           | valve or poppet fractional opening                                                          | —                 |
| $Q$           | volumetric flow rate                                                                        | m³/s              |
| $\dot Q$      | heat transfer rate                                                                          | W                 |
| $R$           | specific gas constant; also reverse-flow resistance $R(\dot m)$                             | J/(kg·K); Pa·s/kg |
| $\mathbf{R}$  | residual vector                                                                             | —                 |
| $\mathrm{Re}$ | Reynolds number                                                                             | —                 |
| $r$           | pressure ratio $P_\text{down}/P_\text{up}$; also venturi recovery factor                    | —                 |
| $r_*$         | critical (choke) pressure ratio, $(2/(\kappa+1))^{\kappa/(\kappa-1)}$                       | —                 |
| $T$           | temperature                                                                                 | K                 |
| $T_0$         | stagnation temperature; also EOS reference temperature                                      | K                 |
| $t$           | time                                                                                        | s                 |
| $UA$          | overall conductance                                                                         | W/K               |
| $u$           | specific internal energy                                                                    | J/kg              |
| $V$           | volume                                                                                      | m³                |
| $v$           | velocity                                                                                    | m/s               |
| $\mathbf{x}$  | Newton unknown vector                                                                       | —                 |
| $x$           | vapor quality; also poppet travel                                                           | —; m              |
| $Y$           | ISO/AGA expansibility factor; also Miropolskii two-phase factor; also species mass fraction | —                 |
| $z$           | elevation (positive up)                                                                     | m                 |
| $\beta$       | volumetric thermal expansion coefficient; also orifice diameter ratio ($d/D$)               | 1/K; —            |
| $\gamma$      | ratio of specific heats                                                                     | —                 |
| $\Delta P$    | pressure drop, $P_\text{from} - P_\text{to}$                                                | Pa                |
| $\Delta T$    | temperature difference                                                                      | K                 |
| $\Delta t$    | time step                                                                                   | s                 |
| $\Delta z$    | elevation change, $z_\text{to} - z_\text{from}$                                             | m                 |
| $\varepsilon$ | pipe roughness; also effectiveness; also emissivity                                         | m; —; —           |
| $\epsilon$    | smoothing scale in $\tanh$ switches                                                         | kg/s              |
| $\eta$        | energy-release efficiency (reacting junction)                                               | —                 |
| $\kappa$      | isentropic exponent ($\gamma$ for an ideal gas; $a^2\rho/P$ for a real fluid)               | —                 |
| $\mu$         | dynamic viscosity                                                                           | Pa·s              |
| $\rho$        | density                                                                                     | kg/m³             |
| $\rho_0$      | reference density (expandable-liquid EOS)                                                   | kg/m³             |
| $\sigma$      | Stefan–Boltzmann constant, 5.670374×10⁻⁸                                                    | W/(m²·K⁴)         |
| $\tau$        | time constant                                                                               | s                 |
| $\theta$      | bend angle                                                                                  | deg               |
| $\omega$      | under-relaxation factor                                                                     | —                 |

**Subscripts.** `from`, `to` — branch or conductor endpoints in declared
orientation. `up`, `down`/`dn` — upstream, downstream by sign of $\dot m$.
`f`, `g` — saturated liquid, saturated vapor; `g` is also the cushion gas
volume $V_g$. `w` — wall; also the incompressible liquid volume $V_w$ in a
cushion. `sat` — saturation. `0` — stagnation or EOS reference.
`src` — source. `c` — component drop $\Delta P_c$, or chamber ($P_c$).
`disc`, `stroke`, `preload`, `crack`, `full` — dynamic / relief-valve geometry
and set-points. `in`, `out` — area-change ports. `set` — regulator set pressure.
`top` — free surface of a hydrostatic column. `arc` — bend centreline arc.

**Superscripts.** $n$, $n+1$ — time level. $\|\mathbf{R}\|_\infty$ — infinity
norm of the residual.

**Abbreviations.**

| Abbreviation | Meaning                                      |
| :----------- | :------------------------------------------- |
| **AD**       | Automatic differentiation                    |
| **BDF1**     | First-order backward differentiation formula |
| **CEA**      | Chemical Equilibrium with Applications       |
| **CFD**      | Computational fluid dynamics                 |
| **DAE**      | Differential-algebraic equation              |
| **EOS**      | Equation of state                            |
| **FD**       | Finite difference                            |
| **HEM**      | Homogeneous equilibrium model                |
| **HEOS**     | Helmholtz Energy Equation of State           |
| **HEX**      | Heat exchanger                               |
| **LHP**      | Loop heat pipe                               |
| **NTU**      | Number of transfer units                     |
| **ODE**      | Ordinary differential equation               |
| **P&ID**     | Piping and instrumentation diagram           |
| **PID**      | Proportional–integral–derivative             |
| **PTC**      | Pseudo-transient continuation                |
| **TVS**      | Thermodynamic vent system                    |

---

## Contents

1. [Introduction](#1-introduction)
2. [Installation and First Run](#2-installation-and-first-run)
3. [Data Structure](#3-data-structure)
4. [Mathematical Formulation](#4-mathematical-formulation)
5. [Program Structure](#5-program-structure)
6. [Graphical User Interface](#6-graphical-user-interface)
7. [Example Problems](#7-example-problems)
8. [Verification and Validation](#8-verification-and-validation)
9. [Appendix A — Branch Component Quick Reference](#appendix-a--branch-component-quick-reference)
10. [Appendix B — Conductor Quick Reference](#appendix-b--conductor-quick-reference)
11. [Appendix C — The `.fn` File Format](#appendix-c--the-fn-file-format)
12. [Appendix D — Glossary](#appendix-d--glossary)
13. [Appendix E — References](#appendix-e--references)

---

# 1. Introduction

## 1.1 Purpose and Scope

This program computes the distribution of pressure, temperature, density, and
mass flow rate in a network of pipes and components, together with the
temperature distribution in solid structure thermally coupled to that fluid. It
addresses the class of problem in which the _system_ behavior is the question —
how much flow each leg of a manifold takes, how fast a tank blows down, how hot a
cooling channel wall runs, when a cryogenic line finishes chilling — as distinct
from problems in which the local flow field inside a single component is the
question, which require computational fluid dynamics.

Typical applications include propellant feed and pressurization systems, vent and
relief circuits, regenerative cooling jackets, water and process distribution
networks, cryogenic transfer lines, passive-circulation loops, and spacecraft
thermal control loops.

## 1.2 Network Flow Analysis

The system is represented as a directed graph. Control volumes are placed at
**nodes**, where the extensive fluid state is stored and conservation of mass and
energy is enforced. **Branches** connect pairs of nodes, and each branch carries
one scalar unknown, its mass flow rate, governed by a momentum relation between
the pressures at its two endpoint nodes.

You might wonder why the program separates nodes (volume) and branches (flow) instead of just offering a single "pipe" component that has both. This staggered approach is standard in thermal-fluid network solvers because it handles complex junctions naturally: a single node can connect to any number of branches without needing to define which pipe "owns" the junction's volume. It also avoids numerical instabilities that often occur when mass and momentum are computed at the exact same location.

![Schematic of a multi-loop water network with two pressure boundaries and twelve square-law branches](validation/figures/hydraulics/fig01-network-schematic.svg)

_Figure 1-1. A representative network: two pressure boundaries, six internal
nodes, and twelve branches forming interconnected loops. This topology is the
multi-loop verification case of
[`docs/validation/incompressible-hydraulics-report.md`](validation/incompressible-hydraulics-report.md)._

Two consequences of this arrangement dictate how you will build and scope your models:

First, **spatial resolution is entirely up to you**. A 100 m pipe represented by a single branch has only one flow rate and no interior temperature profile. If you represent that same pipe with twenty branches and nineteen interior nodes, you can capture an axial temperature profile and a distributed friction gradient. Wherever a gradient matters to your result you must subdivide the line into enough segments to resolve it. (The shipped cryogenic line cooldown example of section 7.11 uses twenty axial segments for a 61 m line for exactly this reason; the Repeat and Split commands of section 3.13 build such discretizations.)

Second, **a node's volume determines its ability to store mass and energy**. In a steady-state run, volume is irrelevant and you can safely ignore it. In a transient run, however, an interior node accumulates mass and energy in proportion to its volume. This means you must assign a positive volume to every interior node in a transient model, because how you distribute that volume directly sets your system's behavior.

### 1.2.1 Network Definitions

**Fluid node.** A control volume holding fluid state. An **internal** (interior)
node has unknown pressure and temperature solved by the program. A **boundary**
node has its pressure and temperature imposed, either as constants or from a
time schedule; it acts as an infinite reservoir. Every network must contain at
least one boundary node, which anchors the pressure level of the whole system.

**Branch.** A directed connection between two fluid nodes carrying a mass flow
rate. Its **component** assigns the momentum relation — pipe friction, an orifice
closure, a pump curve, and so on. Both endpoints must be fluid nodes resolving to
the same named fluid, and a branch may not connect a node to itself.

**Solid node.** A lumped thermal mass with a temperature, a mass, and a specific
heat. It holds no fluid and passes no flow.

**Ambient node.** A fixed-temperature thermal reservoir of effectively infinite
capacity, optionally driven by a temperature schedule. It plays the same role in
the thermal network that a boundary node plays in the fluid network.

**Conductor.** A directed thermal link carrying a heat transfer rate by
conduction, convection, or radiation. Conduction and radiation conductors join
two thermal (solid or ambient) nodes. A convection conductor is the fluid-solid
coupling: exactly one endpoint must be a fluid node and the other a solid or
ambient node.

**Group (subnetwork).** A purely visual container for organizing a large diagram.
The solver ignores groups; a grouped network produces identical numbers to an
ungrouped one.

**Note.** A free-floating text annotation. Notes are inert — the solver never
reads them and they are excluded from the provenance hash, so documenting a model
never invalidates its results.

## 1.3 Units

**All quantities in a model are SI.** The solver, the saved `.fn` file, and the
scripting interface use SI exclusively and carry no unit metadata.

| Quantity                    | Unit            | Quantity                  | Unit     |
| --------------------------- | --------------- | ------------------------- | -------- |
| Pressure                    | Pa              | Volume                    | m³       |
| Temperature                 | K               | Mass                      | kg       |
| Mass flow rate              | kg/s            | Heat rate, power          | W        |
| Density                     | kg/m³           | Specific heat             | J/(kg·K) |
| Dynamic viscosity           | Pa·s            | Thermal conductivity      | W/(m·K)  |
| Length, diameter, roughness | m               | Heat transfer coefficient | W/(m²·K) |
| Area                        | m²              | Overall conductance $UA$  | W/K      |
| Time                        | s               | Activation energy         | J/mol    |
| Elevation                   | m (positive up) | Molecular weight          | kg/mol   |

The interface can _display and accept_ other units. The **Units ▾** menu offers
three presets — **SI**, **Metric engineering**, and **US customary** — which
convert values in property fields for display and entry only, including degrees
Rankine, °F, and psi. Conversion happens at the input and output; the stored model
is always SI. Values typed into the parameter sweep workspace and into the model
text editor are SI regardless of the display preset.

## 1.4 Sign Conventions

Sign errors are the most common cause of a physically wrong but numerically
converged model. The four conventions below are enforced consistently throughout.

**Mass flow.** A branch is declared `from` one node `to` another. **Positive mass
flow is in the declared** `from` **→** `to` **direction.** A negative reported $\dot m$
means the fluid runs backward through that branch relative to how you drew it,
which is normal and correct for legs whose direction you did not know in advance.

**Pressure drop.** $\Delta P \equiv P_\text{from} - P_\text{to}$. A component's
pressure-drop relation returns a positive value for a loss. A pump therefore
returns a _negative_ pressure drop, being a pressure rise in the `from` → `to`
direction.

**Elevation.** `elevationChange` on a pipe is $z_\text{to} - z_\text{from}$, in
metres, positive when the `to` end is higher. The hydrostatic contribution is
$\Delta P_\text{elev} = \rho g\Delta z$ with $g = 9.80665$ m/s², so lifting
fluid costs pressure. Elevation may instead be derived from physical node
coordinates (section 3.10). Note that `settings.gravity` exists in the schema as
a vector but hydrostatics currently use the fixed scalar $g$ above.

**Heat.** A conductor's heat rate is positive when heat flows from its `from`
endpoint toward its `to` endpoint. A `heatInput` on any node, fluid or solid, is
positive when heat is _added to_ that node. In a fluid node's energy balance,
convective heat arriving from a wall is positive.

## 1.5 Capability Summary

| Category                | Available                                                                                                               |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| Solution modes          | Steady state; transient with fixed or adaptive time step                                                                |
| Equations of state      | Incompressible liquid, ideal gas, thermal-expansion liquid, real fluid (CoolProp HEOS data, 124-fluid catalogue)        |
| Two-phase               | Transient homogeneous-equilibrium model for real fluids                                                                 |
| Compressible duct flow  | Opt-in quasi-1-D (`momentumFlux` + `kineticEnergy`, any fluid model): Fanno/Rayleigh choking, seeded supersonic nozzles |
| Branch components       | 19 types (Appendix A)                                                                                                   |
| Conjugate heat transfer | Solid and ambient nodes; conduction, convection, radiation conductors                                                   |
| Convection models       | Specified $h$ or expression, Dittus–Boelter, Miropolskii, Darr–Hartwig, TT-WF                                           |
| Solid properties        | Constant, sourced material catalogue, table, equation, time table                                                       |
| Transient momentum      | Optional lumped fluid inertia; trapped-gas cushions                                                                     |
| Species                 | Multi-species advective transport with Arrhenius chemistry (transient, ideal gas)                                       |
| Combustion              | CEA-coupled reacting junctions (steady or transient + `kineticEnergy`; LOX/RP-1 and LOX/CH₄)                            |
| Control and logic       | Registers, declarative logic rules, stop rules, transient PID controllers                                               |
| Multi-fluid             | Named isolated fluid continua, mixed EOS classes allowed (wall-coupled only)                                            |
| Extensibility           | Tabulated $\Delta P$, $K(\mathrm{Re})$ resistances, user-authored sandboxed Rhai components                             |
| Exploration             | Parameter sweeps in the editor's Sweep tab; parallel sweeps from the command line and Python (any number of parameters) |
| Persistence             | `.fn` text save/load, autosave (local configuration directory or browser storage), 15 shipped examples                  |

## 1.6 Program Structure

The program is a Rust workspace with four kinds of part. The **core**
(`crates/core`, the `openflume-core` library) contains the schema, validation,
equations of state, component relations, the `.fn` text projection and both
solvers; it has no user-interface dependency. The **real-fluid backend**
(`crates/heos`, `openflume-heos`) is a pure-Rust implementation of CoolProp's
Helmholtz-energy equations of state, with the fluid data embedded, and the
lazily built property tables over them that real fluids use by default. The
**editor** (`crates/app`) is one egui application that builds as a native
desktop program and as a WebAssembly web build; it owns the canvas, panels, run
history and a solver runner that keeps long solves off the interface thread (a
worker thread natively, a Web Worker in the browser). The **command line**
(`openflume`, `crates/cli`) solves, validates, converts and sweeps models, and
can serve the web build and a component directory; the **Python package**
(`crates/python`) is the same core as a native extension. Section 5 develops
this in detail.

## 1.7 Scope Boundaries

The following limitations are structural. They follow from the lumped-parameter
formulation and cannot be worked
around by refining the mesh or tightening tolerances. Read this list before
using a result to support a decision.

**No shocks.** With `settings.momentumFlux` and `settings.kineticEnergy` both
enabled, the solver handles quasi-1-D compressible duct flow, specficially
Fanno friction choking, Rayleigh thermal choking, and converging–diverging
nozzles built from tapered pipe. Smoothly expanding
supersonic branches are reachable, like converging-diverging nozzles.
Under the default limited-upwind momentum faces
(`settings.momentumFluxScheme: "upwind"`, section 4.1.2) the transonic solve
is seed-robust: entropy-violating roots such as a station dipping onto
the supersonic branch mid-convergent do not satisfy the discrete equations
at all, so even a flat cold start converges to the physical branch. The
legacy `"central"` scheme is a couple of percent more accurate at the choke
but must be seeded onto the physical branch (`initialMdot` near the choked
value and a monotonically falling nodal $P$/$T$ guess); its converged root
is certified by the second-law audit (`settings.transonicAdmissibility`).

What remains structurally out of scope is **shock capture**. There is no
Rankine–Hugoniot jump condition and no mechanism for locating a normal shock, so
over-expanded and separated nozzle operation, shock position, and any case where
the flow must pass supersonic → subsonic cannot be modeled. Thrust is likewise
not computed; the solver returns the internal flow field, not a momentum balance
on the vehicle. Point choking at restrictions is separately available through
`orifice` (expansibility $Y(r,\kappa)$, any gas-capable fluid) and
`cavitatingVenturi` (choked liquid). With the flags off (the default), branch momentum is the incompressible
algebraic relation $\Delta P(\dot m)$ with no Mach number in the formulation, and
a long gas line driven toward sonic velocity returns unphysical answers rather
than friction-choking.

**Kinetic energy transport is opt-in and steady-oriented.** By default static
enthalpy is fluxed; the $\tfrac12 v^2$ term is not carried, so there is no
stagnation/static distinction and recovery temperature and diffuser heating are
not modeled. `settings.kineticEnergy` switches the energy equation to
stagnation-enthalpy transport for any fluid model — the solver couples
pressure, mass flow, and enthalpy in one Newton system (`[P, ṁ, h]`), which is
what lets it hold near-sonic states, and enthalpy is a complete state
coordinate for every EOS including CoolProp real fluids. The coupled system is
not steady-only: transient solves take it too, for real fluids and for every
analytic `kineticEnergy` network. Only species-transport networks keep the
segregated stagnation-enthalpy update, composition not being a coupled
unknown, and that path is not designed to track choking fronts.

**No acoustic wave propagation.** Optional lumped fluid inertia $(L/A)d\dot
m/dt$ captures bulk surge, but there is no distributed wave equation or
method-of-characteristics solution. Classical water hammer — wave timing,
reflection, anything limited by the speed of sound — cannot be simulated.

**Cavitation only at the venturi closure.** There is no general
cavitation-inception check on pumps, valves, or low-pressure liquid nodes. The
venturi closure places a choked throat at the vapor pressure of the inlet
liquid and has no thermodynamic-suppression term; in liquid hydrogen near its
normal boiling point the measured cavity pressure is well below that value
(section 8.4).

**Turbomachinery is a pump curve.** Pressure rise versus volumetric flow only. No
compressor or turbine maps, and no shaft-work term in the energy equation, so
pump heating of the fluid is not captured.

**No general junction mixing.** Outside an explicitly declared reacting
junction, unlike fluids may not meet at a node; couple them thermally through a
solid wall instead. A reacting junction is the narrow exception: declared
oxidizer and fuel inlet branches terminate at a chamber node and produce one
named ideal-gas stream under the CEA closure. Different EOS classes may
otherwise coexist in one network (e.g. an ideal-gas hot side with a real-fluid
coolant) precisely because the wall is the only coupling — property access
dispatches per node.

**Two-phase flow is homogeneous-equilibrium.** The HEM assumption suits
dispersed, high-mixing, or low-quality flows. At high void fraction it
under-predicts pressure drop relative to separated-flow correlations such as
Lockhart–Martinelli, which are not implemented. There is no thermal non-equilibrium: choked flow of a liquid near saturation,
which stays metastable below its vapor pressure, is under-predicted, and a
lumped tank cannot stratify, so the self-pressurization of a heated tank in
gravity is under-predicted (section 8.4).

**Reacting-flow support is split between two models.** Species transport with
Arrhenius chemistry is transient-only and ideal-gas-only. CEA-coupled reacting
junctions run in steady and transient solves (in a transient the chamber's
mass row stores mass while its energy row stays quasi-steady), require
`kineticEnergy`, freeze product composition
downstream, and support only the committed LOX/RP-1 and LOX/CH₄ tables though more can be generated by the user; see
[`combustion.md`](combustion.md).

**User code is sandboxed, but it is still your physics.** Embedded and local
components are [Rhai](https://rhai.rs) scripts run in a restricted engine: no
file-system or network access, no clock, and every call bounded in operations,
depth and size (section 5.6). A component cannot harm the machine, but it can
return any pressure drop it likes, so review component files like any other
model input.

**Steady closed ideal-gas loops need a pressure anchor.** In a steady-state simulation, the solver finds a balance of flows. If a section of your network is completely sealed off (like a closed loop or a trapped section behind a closed valve), there is no fixed pressure boundary to tell the solver what the overall pressure inside that isolated section should be. For an ideal gas, this missing information makes the math unsolvable (a singular Jacobian). To fix this, connect a boundary node to the isolated section or run the model in transient mode (where the known initial pressure anchors the system over time).

## 1.8 How to Read This Manual

As a new user, you should first read section 1.4 (sign conventions), work through section 2, and then jump straight to the example in section 7 that most closely matches your problem so you can start modifying it. Sections 3 and 4 provide deep reference material—they are best read after you've built your first model and want to understand exactly what is happening under the hood. If you are preparing to publish a paper or certify an engineering result, you must read section 1.7 (limitations) and section 8 (verification) in full to ensure you are operating within the solver's validated bounds.

---

# 2. Installation and First Run

## 2.1 Prerequisites

The editor runs as a native desktop program or in a browser. Building from source
needs a stable Rust toolchain (1.92 or newer; [rustup](https://rustup.rs)). The
web build additionally needs the `wasm32-unknown-unknown` target and
[trunk](https://trunkrs.dev), and is used from a current Chromium-, Firefox-, or
WebKit-based browser. For the Python package, `pip install openflume` needs
Python 3.10 or newer and no toolchain. No other services, licenses, or network
access are required; real-fluid support is built in, not fetched at run time.

## 2.2 Installation

```bash
git clone https://github.com/OpenFLUME/OpenFLUME.git
cd OpenFLUME
cargo run -p openflume-app --release          # the desktop editor
```

For the browser build:

```bash
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
cd crates/app && trunk serve                  # http://127.0.0.1:8080
```

(`trunk build --release` writes a static site to `crates/app/dist`.) For the
command line, `cargo install --path crates/cli` installs the `openflume` binary
([Command line](cli.md)), and `pip install openflume` installs the Python
package ([Python package](python.md)). Wheels are published for Linux
x86_64/aarch64 (glibc and musl), macOS arm64/x86_64 and Windows x86_64. On
other platforms pip resolves to the old 0.4.1 package; require
`openflume>=0.5`.

The application loads with an empty canvas, or with your most recent network
restored from autosave. `cargo run -p openflume-app --release -- --example
tank-blowdown` opens a built-in example directly, and so does `#example=tank-blowdown`
in the web address (a confirmation is asked if a model is already open).

## 2.3 First Simulation

The fastest way to confirm a working installation is to run a case whose answer
is known in closed form.

1. Open **Examples ▾** in the toolbar and choose, under _Verify-by-inspection_,
   **Sanity: orifice hand-calc**. Two boundary nodes appear, joined by a single
   orifice branch, with the expected answer written on the canvas as a note.
2. Click **Run**. The status pill reports **Converged** with an iteration count
   and final residual.
3. Select the orifice branch. The **Results** section at the top of the property
   panel shows the solved mass flow rate. It should agree with
   $C_d A\sqrt{2\rho\Delta P} \approx 0.8485$ kg/s to within 0.5 %.

![The orifice sanity check after a converged run, with the orifice branch selected and the property panel showing the solved results](figures/user-manual/first-run-orifice.png)

_Figure 2-1. The orifice sanity check after a converged run. The status pill in
the toolbar reports the iteration count and final residual; the property
panel's **Results** section and the dock's **Branches** table report the solved
mass flow of 848.5 g/s against the hand-calculated 0.849 kg/s._

Then run a transient:

1. Choose **Tank blowdown** from _Applications_ — a 0.1 m³ air tank at 500 kPa,
   300 K venting through an orifice to atmosphere over 5 s.
2. Click **Run**. The status pill reports **Converged** with the accepted step
   count. You stay on the **Model** tab: the network is coloured by pressure
   and the **results dock** opens under the canvas on the **Pressure** view,
   which already plots the tank (picked by the default-series rule, see §6.8),
   its value at the time cursor in the legend. Tank pressure should decay
   monotonically toward the 101 325 Pa ambient. Click **Temperature** in the
   dock to see tank temperature fall well below its initial 300 K: the
   expansion is adiabatic, not isothermal.
3. Press play (▶) in the dock header, or drag its time slider: the canvas
   colours, the element labels and the plot cursor all follow the same time.

![The Model tab after the tank blowdown transient: the canvas coloured by pressure and the results dock plotting tank pressure versus time](figures/user-manual/tank-blowdown-results.png)

_Figure 2-2. The **Model** tab after the tank-blowdown transient, with no
further clicks: the network coloured by pressure, and the dock's **Pressure**
view plotting the tank over the 5 s run, its value at the cursor in the
legend._

![The Results tab after the transient run, the maximised dock with the time control, views and plot](figures/user-manual/tank-blowdown-scrubber.png)

_Figure 2-3. The **Results** tab is the maximised dock: the same time control,
views and plot, with run details, tables, the solver diary and the run history
below._

If both cases converge, the installation is sound.

## 2.4 Command Line and Local Server (Optional)

Neither is needed to use the editor. The `openflume` binary runs models without
it (`openflume solve model.fn`, [Command line](cli.md)). `openflume serve` serves
a built web build and exposes a component-library directory on the same origin:

```bash
openflume serve                              # crates/app/dist and library/components on http://127.0.0.1:4174
openflume serve --dir crates/app/dist --library ~/my-components --port 8080
```

Relevant environment variables are `PORT`, `OPENFLUME_HOST`, `DIST_DIR`,
`LIBRARY_DIR` (default `library/components`), and `ALLOW_REMOTE_WRITES`. The
`HOST` variable is ignored. On a loopback bind, requests whose `Host` header is
not `localhost`, 127.0.0.0/8 or `[::1]` get 403 (DNS-rebinding protection).
Without `--dir`, the server uses `crates/app/dist` of the enclosing checkout.
Component creation over HTTP is restricted to localhost and refuses to
overwrite existing files.
The desktop editor reads its component directory itself (section 5.6).

## 2.5 Files Read and Written

| Artifact                            | Direction                  | Notes                                                                                |
| ----------------------------------- | -------------------------- | ------------------------------------------------------------------------------------ |
| `.fn` model file                    | Save / Load                | Line-oriented lossless text projection (Appendix C)                                  |
| Autosave                            | Write on every edit        | Desktop: a configuration directory (`$OPENFLUME_CONFIG_DIR` overrides it). Web: browser `localStorage`. Holds the last network, unit preferences, and the session's run history, restored on reload |
| `library/components/*.component.rhai` | Read (and optional create) | User components; the desktop editor reads the directory, the web build uses bundled and imported components |
| `<model>.runs.json`                 | Write / Load               | Optional run-history sidecar written beside a saved model                            |
| CSV exports                         | Write                      | Channel data, result tables, transient time series, run comparisons                  |
| Solver diary JSON / text            | Write                      | Convergence record with config-hash provenance                                       |

## 2.6 Running the Test Suites

```bash
cargo test                                                          # fast tier (every pull request)
cargo test --workspace --features scientific                        # adds scientific, benchmark and real-fluid suites
cargo test --workspace --features scientific -- --include-ignored   # adds slow sweeps and convergence studies
cargo run -p openflume-validation --bin openflume-report -- check   # regenerate every validation report and compare
```

Tiers are described in [`docs/testing-slow.md`](testing-slow.md) and section 8.6.

---

# 3. Data Structure

A complete model is a single `NetworkConfig` object. This section describes each
element and its properties. The exact Rust declarations live in
[`crates/core/src/schema/`](../crates/core/src/schema/) (persisted with the
camelCase field names used below); the constraints quoted here are
enforced by [`crates/core/src/validate/`](../crates/core/src/validate/) before
any solve. Fields the types do not declare are rejected when a model is decoded.

## 3.0 A Complete Model

Before the field-by-field reference, it is worth seeing the whole object at
once. The listing below is the shipped **Three-pipe junction** example
(section 7.2) in full — a steady incompressible case with one inlet boundary,
one junction node, one outlet boundary, and two pipe branches. Every structure
the rest of section 3 documents appears here in its concrete form: `meta`,
`settings`, `fluid`, `nodes`, and `branches`.

```json
{
  "meta": {
    "name": "Three-pipe junction",
    "version": 2
  },
  "settings": {
    "mode": "steady",
    "tolerance": 1e-9,
    "maxIterations": 500,
    "relaxation": 0.9
  },
  "fluid": {
    "model": "incompressible",
    "preset": "water"
  },
  "nodes": [
    {
      "id": "in",
      "type": "boundary",
      "x": 0,
      "y": 0,
      "pressure": 300000,
      "temperature": 300,
      "label": "Inlet"
    },
    {
      "id": "j",
      "type": "internal",
      "x": 200,
      "y": 0,
      "pressure": 250000,
      "temperature": 300,
      "label": "Junction",
      "volume": 0.001
    },
    {
      "id": "out1",
      "type": "boundary",
      "x": 400,
      "y": 100,
      "pressure": 200000,
      "temperature": 300,
      "label": "Out 1"
    }
  ],
  "branches": [
    {
      "id": "b1",
      "from": "in",
      "to": "j",
      "label": "Pipe 1",
      "component": {
        "type": "pipe",
        "length": 2,
        "diameter": 0.03,
        "roughness": 1e-5,
        "elevationChange": 0
      }
    },
    {
      "id": "b2",
      "from": "j",
      "to": "out1",
      "label": "Pipe 2",
      "component": {
        "type": "pipe",
        "length": 3,
        "diameter": 0.02,
        "roughness": 1e-5
      }
    }
  ]
}
```

Note what is _absent_. `x` and `y` are diagram pixels and never reach the
solver. `volume` on the junction node is carried even though this is a steady
case, where it is ignored — it costs nothing and makes the model runnable as a
transient. `elevationChange` is stated explicitly on the first pipe and omitted
on the second, which is the same thing: an omitted optional field takes its
default rather than being an error. `solidNodes`, `conductors`, `groups`, and
`notes` are all optional and simply do not appear.

The `.fn` file format is a line-oriented projection of exactly this object, not
a different model; see Appendix C.

## 3.1 Top-Level Structure

| Key                | Required | Contents                                                        |
| ------------------ | -------- | --------------------------------------------------------------- |
| `meta`             | yes      | `name` and `version` (must be `2`)                              |
| `settings`         | yes      | Mode, tolerances, time stepping, solver strategy (section 3.11) |
| `fluid`            | yes      | Default equation of state for the network (section 4.2)         |
| `fluids`           | no       | Named additional fluids as isolated continua                    |
| `nodes`            | yes      | Fluid nodes, at least one, at least one of them a boundary      |
| `branches`         | yes      | Fluid branches, at least one                                    |
| `solidNodes`       | no       | Solid lumped masses and ambient reservoirs                      |
| `conductors`       | no       | Thermal links                                                   |
| `species`          | no       | Species list and Arrhenius reactions (ideal gas, transient)     |
| `junctions`        | no       | CEA-coupled reacting junctions (steady or transient)            |
| `registers`        | no       | Named numeric state for logic and expressions                   |
| `logic`            | no       | Declarative event rules and stop rules                          |
| `controllers`      | no       | Transient PID controllers                                       |
| `componentLibrary` | no       | Embedded user-component source                                  |
| `closureParams`    | no       | Overrides for correlation constants                             |
| `groups`           | no       | Visual subnetwork containers                                    |
| `notes`            | no       | Text annotations (inert)                                        |

Only schema version `2` is accepted. Decoding rejects unknown structure before
validation runs, and validation runs before every solve.

A `realFluid` spec (in `fluid`, in `fluids`, or in a variant's fluid
replacement) may carry `params.backend`, which selects how its properties are
evaluated: `"tabular"` (the default) or `"heos"` (section 4.2). It is the only
backend-related field; a file without it, including every file written before
0.5.0, runs on the default backend, and the `.fn` text and JSON formats are
otherwise unchanged. In a `.fn` file the key sits in the fluid line, for
example `fluid: {"model":"realFluid","params":{"fluidName":"Nitrogen","backend":"heos"}}`.

## 3.2 Fluid Node Properties

| Field                 | Type                    | Unit  | Required                     | Meaning                                                |
| --------------------- | ----------------------- | ----- | ---------------------------- | ------------------------------------------------------ |
| `id`                  | string                  | —     | yes                          | Unique; shares one namespace with solid nodes          |
| `label`               | string                  | —     | no                           | Display name                                           |
| `type`                | `internal` / `boundary` | —     | yes                          | Interior control volume or reservoir                   |
| `x`, `y`              | number                  | px    | yes                          | Diagram position; never a solver input                 |
| `position`            | `{x,y,z}`               | m     | no                           | Physical coordinates, $z$ up; formula-bindable         |
| `group`               | string                  | —     | no                           | Subnetwork membership                                  |
| `fluid`               | string                  | —     | no                           | Names an entry in `fluids`; omit for the default       |
| `pressure`            | number                  | Pa    | see below                    | Boundary value, or transient initial value             |
| `temperature`         | number                  | K     | see below                    | Boundary value, or transient initial value             |
| `quality`             | number                  | —     | alternative to `temperature` | Real fluid only; mutually exclusive with `temperature` |
| `volume`              | number or expression    | m³    | internal, transient          | Storage volume; must be positive                       |
| `heatInput`           | number                  | W     | no                           | Heat added to the node                                 |
| `pressureSchedule`    | `[[t,P],…]`             | s, Pa | no                           | Boundary only                                          |
| `temperatureSchedule` | `[[t,T],…]`             | s, K  | no                           | Boundary only                                          |
| `gasCushion`          | object                  | m³, — | no                           | Trapped gas; transient liquid networks only            |
| `massFractions`       | map                     | —     | no                           | Species composition                                    |
| `fluidFrontInlet`     | number on [0,1]         | —     | no                           | Boundary only; cryogenic front inlet                   |
| `initiallyWet`        | boolean                 | —     | no                           | Capillary networks: liquid present at $t=0$ (§4.3.19)  |

**A boundary node requires** `pressure`, and either `temperature` or `quality`
but not both. `quality` is accepted only when that node's fluid model is
`realFluid`.

**An internal node in a transient requires** a positive `volume`, plus
`pressure` and either `temperature` or `quality` as the initial condition. In
steady state, an internal node needs neither: its pressure and temperature are
unknowns, and any values supplied serve only as the starting iterate. Supplying a
good initial guess is nevertheless the single most effective way to help a
difficult steady case converge.

Note the distinction between `x`, `y` — pixel coordinates that place the symbol
on the diagram — and `position` — physical coordinates in metres that can feed
physics, notably derived pipe elevation change and derived convection axial
stations.

## 3.3 Branch Properties

Every branch carries `id`, an optional `label`, `from`, `to`, and a `component`
object whose `type` selects the momentum relation. Both endpoints must be fluid
nodes, must resolve to the same named fluid, and must differ from each other.

The nineteen component types are `pipe`, `orifice`,
`cavitatingVenturi`, `resistance`, `valve`, `checkValve`, `dynamicCheckValve`,
`reliefValve`, `pump`, `bend`, `areaChange`, `flowSource`, `regulator`,
`heatedPipe`, `dpTable`, `customResistance`, `rectChannel`,
`capillaryChannel`, and `userComponent`. Their
parameters, constraints, interface labels, and governing equations are
tabulated in Appendix A and derived in section 4.3.

## 3.4 Solid Node Properties

| Field                 | Type                | Unit     | Required         | Meaning                                        |
| --------------------- | ------------------- | -------- | ---------------- | ---------------------------------------------- |
| `id`                  | string              | —        | yes              | Unique across fluid and solid nodes            |
| `label`               | string              | —        | no               | Display name                                   |
| `type`                | `solid` / `ambient` | —        | yes              | Lumped mass or fixed reservoir                 |
| `x`, `y`              | number              | px       | yes              | Diagram position                               |
| `position`            | `{x,y,z}`           | m        | no               | Physical coordinates                           |
| `temperature`         | number              | K        | yes              | Fixed value (ambient) or initial value (solid) |
| `mass`                | number              | kg       | solid, transient | Lumped mass; must be positive                  |
| `cp`                  | number or spec      | J/(kg·K) | solid, transient | Specific heat; see below                       |
| `heatInput`           | number              | W        | no               | Heat added to the node                         |
| `temperatureSchedule` | `[[t,T],…]`         | s, K     | no               | Ambient only                                   |

A **solid** node has finite thermal capacity $m c_p$ and therefore a thermal time
constant; in steady state its temperature floats to satisfy its heat balance and
neither `mass` nor `cp` is required. An **ambient** node is a fixed-temperature
reservoir of unbounded capacity, appropriate for a room, deep space, or a
temperature-controlled bath.

`cp` accepts five forms: a constant; `{ material }` naming an entry in the
sourced catalogue (OFHC copper, GRCop-84, Aluminum 6061-T6, stainless 304 and
316, Inconel 718, PTFE, anisotropic G-10 CR — each with a documented validity
range and end-value clamping); `{ table }` of temperature–value pairs;
`{ expression, tRange }`; or `{ timeTable }`, which is transient-only. Catalogue
sources and validity ranges are recorded in
[`docs/solid-properties-results.md`](solid-properties-results.md).

## 3.5 Conductor Properties

Every conductor carries `id`, an optional `label`, `from`, `to`, and a `type`
object discriminated by `kind`.

| `kind`       | Endpoints                       | Parameters                                                                     |
| ------------ | ------------------------------- | ------------------------------------------------------------------------------ |
| `conduction` | both thermal (solid or ambient) | `k` (W/(m·K), constant, spec object, or expression), `area` (m²), `length` (m) |
| `convection` | exactly one fluid, one thermal  | `area` (m²), and either `h` (W/(m²·K)) or a `correlation` block                |
| `radiation`  | both thermal                    | `emissivity`, `area` (m²), `viewFactor`                                        |

The convection conductor is the only fluid-to-solid coupling in the program, and
it is coupled implicitly: the fluid node's energy residual and the solid node's
energy residual both carry the same conductor heat rate with opposite signs.

A `correlation` block replaces a constant $h$ with one computed from the local
flow state. Its `model` is `dittusBoelter`, `miropolskii`, `darrHartwig` (which
also needs `axialPosition`), `ttWf` (which also needs `axialPosition` and
`segmentLength`, and is transient-only), or `custom` (which needs an
`expression`). `diameter` must be positive; `flowArea` defaults to $\pi D^2/4$.
All named models require the `realFluid` fluid model; `custom` does not. When a
correlation is present, `h` becomes optional and a floor of 5 W/(m²·K) prevents
zero conductance. Correlation forms are given in section 4.4.

A worked conjugate fragment: a heated wall lump tied to a fluid node by
convection and to deep-space-like surroundings by radiation. Added to a network
that already declares a fluid node `fluid1`, these two arrays are the whole
thermal side of the model.

```json
{
  "solidNodes": [
    {
      "id": "wall",
      "type": "solid",
      "x": 200,
      "y": 150,
      "temperature": 350,
      "mass": 1,
      "cp": 500,
      "heatInput": 5000
    },
    { "id": "amb", "type": "ambient", "x": 300, "y": 0, "temperature": 300 }
  ],
  "conductors": [
    {
      "id": "c1",
      "from": "wall",
      "to": "fluid1",
      "type": { "kind": "convection", "h": 1000, "area": 0.1 }
    },
    {
      "id": "c2",
      "from": "wall",
      "to": "amb",
      "type": {
        "kind": "radiation",
        "emissivity": 0.8,
        "area": 0.5,
        "viewFactor": 1
      }
    }
  ]
}
```

The `wall` node carries `mass` and `cp` because it is a lumped capacity; `amb`
carries neither, being a reservoir. Conductor `c1` has exactly one fluid
endpoint, which is what makes it legal as a convection tie, and its heat rate
appears with opposite signs in the `wall` and `fluid1` energy residuals.

## 3.6 Ambient Nodes and Boundary Thermal Conditions

To impose a wall temperature, connect the wall solid node to an ambient node
through a conductor sized for the physics you intend: a large-conductance
conduction or convection tie clamps the wall near the ambient temperature, while
a radiation tie to a 4 K ambient represents deep space. The same trick makes a
gas tank near-isothermal — attach a convection conductor with
$hA \gg 10^4$ W/K between the tank fluid node and an ambient node, and the tank
will track the set point within about 1 K, which is a useful control case against
the adiabatic default.

## 3.7 Schedules

A schedule is an array of `[time, value]` pairs with time in seconds and the
value in SI units for its quantity. Interpolation between knots is piecewise
linear, and values outside the range clamp to the first or last entry. Available
schedules are boundary node `pressureSchedule` and `temperatureSchedule`, ambient
node `temperatureSchedule`, valve `positionSchedule`, and flow source
`massFlowSchedule`.

Under adaptive time stepping, the step size is truncated so that every accepted
step lands exactly on schedule breakpoints, which prevents a discontinuity from
being straddled and smeared.

## 3.8 Registers, Logic, and Controllers

`registers` are named numbers that persist across a transient and are returned
with the results. `logic` rules fire on lifecycle events, evaluate a guarded
condition, atomically assign registers, and can stop the run with a stated
reason — enough to build hysteresis bands, latches, event counters, and
termination criteria without writing code. `controllers` are PID controllers that
run on accepted transient steps and actuate valves, flow sources, boundary
conditions, or heat inputs on the following step.

Controllers are transient-only, have no anti-windup, and take effect on the step
_after_ the one that measured the error unless `initialOutput` seeds the first
step. Logic can write registers and stop a solve but cannot mutate component
settings directly. The full contract is in
[`docs/usercode.md`](usercode.md).

## 3.9 Multiple Fluids and Species

A network has one required default `fluid` and may declare named extras in
`fluids`. A node owns its fluid; a branch inherits from its endpoints and is
rejected unless both resolve to the same named fluid. Unlike fluids therefore
never mix at a junction — the only permitted coupling between them is heat
through a solid wall, using convection conductors on opposite faces. EOS
_classes_ may differ between continua (an `idealGas` hot side with a
`realFluid` coolant is the canonical regenerative-cooling case): since unlike
fluids never share an equation, the solver dispatches property access per node.

Each spec is the `{ model, preset?, params? }` object of section 4.2, written
as the same JSON in a `.fn` file, for example
`fluid: {"model":"incompCoolant","params":{"fluidName":"MPG","concentration":0.4}}`
for 40 % propylene glycol–water. Decoding rejects unknown fields of the spec
itself and unknown `model` names.

`species` enables multi-species advective transport with optional Arrhenius
chemistry. It requires the `idealGas` model and transient mode, and is rejected
when named fluids are present. Chemistry is integrated node-locally with a
first-order backward-difference method and adaptive sub-stepping; see section
4.1.6.

### 3.9.1 Species Configuration

| Field                        | Type               | Unit     | Required | Meaning                                                 |
| ---------------------------- | ------------------ | -------- | -------- | ------------------------------------------------------- |
| `names`                      | `string[]`         | —        | yes      | Ordered species identifiers; sets the index order below |
| `molecularWeights`           | `number[]`         | kg/mol   | yes      | Aligned with `names`                                    |
| `cp`                         | `number[]`         | J/(kg·K) | no       | Constant-pressure specific heats, aligned with `names`  |
| `formationEnthalpy`          | `number[]`         | J/kg     | no       | Formation enthalpies, aligned with `names`              |
| `viscosity`                  | `number[]`         | Pa·s     | no       | Dynamic viscosities, aligned with `names`               |
| `reactions`                  | `Reaction[]`       | —        | no       | Arrhenius reactions; omit for inert transport           |
| `reactions[].reactants`      | map species→number | —        | yes      | Reactant stoichiometric coefficients                    |
| `reactions[].products`       | map species→number | —        | yes      | Product stoichiometric coefficients                     |
| `reactions[].A`              | number             | —        | yes      | Arrhenius pre-exponential factor                        |
| `reactions[].b`              | number             | —        | yes      | Arrhenius temperature exponent                          |
| `reactions[].Ea`             | number             | J/mol    | yes      | Activation energy                                       |
| `reactions[].heatOfReaction` | number             | J/kg     | no       | Enthalpy change per kilogram of mixture                 |

The array-valued fields are positional: `molecularWeights[k]`, `cp[k]`,
`formationEnthalpy[k]`, and `viscosity[k]` all describe `names[k]`, so each
supplied array must have the same length as `names`. Composition itself is not
declared here but per node, as `nodes[].massFractions` (section 3.2), for both
boundary values and internal-node initial conditions.

A reaction rate follows the modified Arrhenius form
$k = A\,T^{b}\exp\left(-E_a/(R_u T)\right)$ with $R_u$ the universal gas
constant, which is why `Ea` is per mole while `heatOfReaction` is per kilogram
of mixture. Omitting `reactions` leaves species purely advective.

### 3.9.2 Reacting Junctions

`junctions` declares combustion at an internal chamber node, in steady or
transient mode. Each entry names the chamber `node`, one or more inlet
branches with roles `oxidizer` or `fuel`, a `model` of type `ceaTable`, and a
named `productFluid`. The committed tables support `propellants: "lox-rp1"`
and `"lox-ch4"` over chamber pressure 0.2–30 MPa and O/F 1–5; out-of-range
requests clamp to the table edge. `model.efficiency` must lie in (0, 1].

The product fluid and chamber node must use the same named `idealGas` entry.
Every inlet branch must end at the chamber, and at least one non-inlet branch
must carry products away. Junctions require `settings.kineticEnergy` and
cannot be combined with `species`. In transient mode the chamber node must
additionally carry a positive `volume`: the mass balance then integrates a
genuine `d(ρV)/dt` storage term, so `Pc(t)` responds to a feed-pressure
transient with real fill/drain dynamics, while the energy closure stays
quasi-steady (combustion/residence time is far below any ramp rate a
network's boundary schedules would author). The chamber closure is solved
inside the coupled Newton system (steady or transient); product-gas
properties are updated between outer iterations. Composition is frozen
downstream and the CEA tables assume standard-state reactant injection. See
[`combustion.md`](combustion.md) for the complete contract.

## 3.10 Formula-Bound Fields

Geometry-like fields accept a formula instead of a number: node volume, pressure,
temperature, and heat input; solid mass, temperature, and heat input; every
physical-coordinate axis; pipe and heated-pipe length, diameter, roughness,
elevation, and $UA$; bend diameter and $r/D$; branch areas, discharge
coefficients, and the mechanical parameters of `dynamicCheckValve` (`mass`,
`springRate`, `preload`, `damping`, `stroke`, `initialPosition`, `discArea`);
conductor area, length, emissivity, and view factor; and convection-correlation
geometry. A formula references other parts of the _static_ model — for example
`pipe('seg1').surfaceArea` — and is resolved once against the model immediately
before each solve, so it expresses geometric consistency, not feedback on the
solution.

In the property panel, the **f(x)** button lists the valid
references and helpers for the field, and an inline preview shows the resolved
value in the current display unit. Two derived quantities are especially useful:
an unset pipe `elevationChange` and unset convection `axialPosition` /
`segmentLength` can be derived automatically from resolved physical `position`
coordinates along a unique pipe path. Scope, allowlist, and semantics are
specified in [`docs/parameter-bindings.md`](parameter-bindings.md).

## 3.11 Solver Settings

| Field                     | Type                         | Required        | Default                     | Meaning                                                                                                                                                                          |
| ------------------------- | ---------------------------- | --------------- | --------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `mode`                    | `steady` / `transient`       | yes             | —                           | Solution mode                                                                                                                                                                    |
| `tolerance`               | number                       | yes             | 1×10⁻⁶ (new network)        | Residual convergence threshold                                                                                                                                                   |
| `maxIterations`           | number                       | yes             | 200 (new network)           | Newton iteration limit                                                                                                                                                           |
| `relaxation`              | number on (0,1]              | no              | 1.0 (0.9 for a new network) | Under-relaxation factor                                                                                                                                                          |
| `dt`                      | number                       | fixed transient | —                           | Time step, s                                                                                                                                                                     |
| `endTime`                 | number                       | transient       | —                           | Final time, s                                                                                                                                                                    |
| `timeStepping`            | `fixed` / `adaptive`         | no              | `fixed`                     | Time-step control                                                                                                                                                                |
| `adaptive.dtMin`, `dtMax` | number                       | adaptive        | —                           | Step bounds, s; `dtMin` < `dtMax`                                                                                                                                                |
| `adaptive.relTol`         | number                       | adaptive        | —                           | Relative error tolerance                                                                                                                                                         |
| `adaptive.absTolP`        | number                       | no              | 100                         | Absolute pressure tolerance, Pa                                                                                                                                                  |
| `adaptive.absTolT`        | number                       | no              | 0.01                        | Absolute temperature tolerance, K                                                                                                                                                |
| `adaptive.absTolMdot`     | number                       | no              | 1e-4                        | Absolute mass-flow tolerance for fluid-inertia branches, kg/s                                                                                                                    |
| `adaptive.safety`         | number                       | no              | 0.9                         | Step-size safety factor                                                                                                                                                          |
| `adaptive.dtInitial`      | number                       | no              | derived                     | First step size, s                                                                                                                                                               |
| `steadySolver`            | `ptc` / `direct`             | no              | `ptc`                       | Real-fluid steady strategy                                                                                                                                                       |
| `globalization`           | `trustRegion` / `lineSearch` | no              | `trustRegion` (real fluid)  | Inner-loop globalization                                                                                                                                                         |
| `jacobian`                | `hybrid` / `fd`              | no              | `hybrid`                    | Analytic/FD or pure finite difference                                                                                                                                            |
| `momentumFlux`            | boolean                      | no              | `false`                     | Include convective acceleration term                                                                                                                                             |
| `kineticEnergy`           | boolean                      | no              | `false`                     | Stagnation-enthalpy transport (any fluid model; see section 4.1.4)                                                                                                               |
| `momentumFluxScheme`      | `upwind` / `central`         | no              | `upwind`                    | Momentum-flux face scheme for compressible branches: limited-upwind (seed-robust transonic) or exact endpoint form (section 4.1.2)                                               |
| `transonicAdmissibility`  | boolean                      | no              | `true`                      | Second-law audit + re-seed for central-scheme transonic roots, ideal-gas branches only (section 4.1.2; no effect unless `momentumFlux` is on with `central`)                     |
| `gravity`                 | `{x,y,z}`                    | no              | `{0,0,−9.80665}`            | Gravity vector (see section 1.4)                                                                                                                                                 |
| `certifyAfterCoupling`    | boolean                      | no              | `false`                     | Experimental: certify transient real-fluid steps on the post-coupling residual ([`solver-convergence.md`](solver-convergence.md) §1)                                             |
| `closureFluidState`       | `current` / `lagged`         | no              | `current`                   | Transient: fluid state at which convection h correlations are evaluated — the current iterate, or the start of the step with the wall temperature still implicit (section 4.4.1) |
| `maxOuterIterations`      | positive integer             | no              | 1000                        | Transient: cap on the outer coupling iterations of one step attempt; a safety net (section 4.4.1)                                                                                |

## 3.12 Presentation and Variant Records

Three top-level arrays exist for the benefit of the reader rather than the
solver: `groups`, `notes`, and `variants`. None of them changes a number.

**Groups** are visual subnetwork containers.

| Field    | Type   | Unit | Required | Meaning                      |
| -------- | ------ | ---- | -------- | ---------------------------- |
| `id`     | string | —    | yes      | Unique subnetwork identifier |
| `label`  | string | —    | yes      | Display name                 |
| `x`, `y` | number | px   | yes      | Container position on canvas |

Membership is declared from the other side: a node or solid node joins a group
by carrying that group's id in its own `group` field (sections 3.2 and 3.4).

**Notes** are free-floating text annotations.

| Field             | Type   | Unit | Required | Meaning                                       |
| ----------------- | ------ | ---- | -------- | --------------------------------------------- |
| `id`              | string | —    | yes      | Unique note identifier                        |
| `text`            | string | —    | yes      | Annotation body; may contain newlines         |
| `x`, `y`          | number | px   | yes      | Card top-left position on canvas              |
| `width`, `height` | number | px   | no       | Explicit card size; absent means fit the text |
| `group`           | string | —    | no       | Subnetwork the note is pinned inside          |

Note ids live in **their own namespace** and can never collide with node ids —
unlike fluid and solid nodes, which share one namespace (section 3.4). A note
without a `group` sits on the main canvas. `width` and `height` are written only
once the card has been resized; clearing them returns the card to fitting its
text. Notes are excluded from the provenance hash, so annotating a model never
stales its results.

**Variants** are named alternatives to the network in the file (section 6.12).

| Field   | Type   | Unit | Required | Meaning                                   |
| ------- | ------ | ---- | -------- | ----------------------------------------- |
| `id`    | string | —    | yes      | Unique variant identifier (own namespace) |
| `name`  | string | —    | yes      | Display name, e.g. `"Cold day"`           |
| `patch` | object | —    | no       | Sparse overrides on the base network      |

A `patch` is not a copy of the network; it records only the differences, so
edits to the base keep flowing into every variant that does not override them.
Its shape is:

- `settings` — field overrides on `settings`;
- `fluid` — whole-value replacement of the default fluid spec;
- `fields` — whole-value overrides of the remaining top-level fields
  (`closureParams`, `fluids`, `species`, `registers`, `logic`, `controllers`,
  `junctions`, `componentLibrary`, `groups`, `notes`). `meta` is never
  patched: it names the file, so renaming the model always edits the base;
- `nodes`, `branches`, `solidNodes`, `conductors` — each a map from entity `id`
  to a field map for that entity;
- `added` — entities the variant introduces;
- `removed` — ids the variant deletes.

Inside `settings`, `fields`, and the per-entity field maps, a value of `null`
means "delete this key from the base". `null` is not a legal value anywhere
else in a network, so the marker cannot be confused with data, and it survives
the JSON encoding used by the `.fn` file.

An absent `patch` means the variant matches the base exactly. The solver never
sees a variant: the active one is resolved against the base first
(`openflume_core::variants`), and variants are excluded from the provenance hash,
so adding one cannot stale another variant's results.

## 3.13 Repeating and Discretizing

Section 1.2 leaves spatial resolution to you: wherever a gradient matters, a
line must be subdivided into enough segments to resolve it. Many models are
therefore one pattern repeated — a cryogenic transfer line resolved as N
identical segments of pipe, node volume, wall mass, and convection conductor
(the shipped chilldown example of section 7.11 is exactly that: twenty
segments over 61 m). The **Repeat as chain** and **Split** commands do the mechanical
part of building such a model. Both are ordinary edits — one undo step each —
and neither changes the `.fn` file format.

**The unit and the seam.** A repeat _unit_ is a selection of fluid and solid
nodes, taken together with the branches and conductors whose endpoints both
lie inside the selection. The _seam_ is the single branch that enters the
unit from outside, and it must be unambiguous: when exactly one branch enters
the selection it is the seam; when several do, the menu action stays disabled
(with the reason as its tooltip) until the intended entry branch is included
in the selection — a shift-click or marquee selection may carry one branch
alongside the nodes.

**Repeat as chain.** With the unit selected, **Repeat as chain…** in the
canvas selection-actions menu (or the right-click menu) asks for the _total_
instance count — the original plus the copies, so 20 builds the chilldown line
from one segment, and the dialog's button says so (**Repeat ×20**). It is not
**Duplicate** (Ctrl/Cmd+D), which makes one unconnected copy of the selection
beside it. The seam branch
is cloned once per added instance, chaining the previous instance's exit node
to the new one, and every branch that left the unit _from the unit's exit
node_ is rewired to leave from the last instance: the result is a series
chain. A branch leaving from any other member — a side tap on the first
segment, say — describes instance 1 specifically and stays attached to it. A
conductor crossing the unit boundary is cloned per instance with only its
member endpoint remapped, so every instance's wall ties to the _same_
external ambient node. The unit must be chainable: it cannot contain a
boundary node (a copied pressure boundary would re-impose itself on every
instance — Duplicate is the way to copy those), and every member must be
reachable from the seam's target along the unit's own branches so no copy is
left without inflow. The dialog's canvas spacing defaults to the pitch that
keeps the chain drawn as one continuous run, and its physical spacing
defaults to the seam pipe's resolved length along +x, so the repeated line
also lands end-to-end in hydrostatics and the 3D view. Copied ids bump a
trailing integer (`n1` → `n2`) and labels that mention member ids are
remapped to match, following the naming the shipped multi-segment models
already use.

**Parameter linking.** Two rules decide what a copied parameter means. The
first always applies: a formula on a copied entity is rewritten to reference
the copy's _own_ members, so `pipe('seg1').volume` on the template arrives as
`pipe('seg2').volume` on instance 2. The second is the dialog's **Link
parameters to the first instance** checkbox, on by default: each copied
literal number on a formula-capable field is replaced by a binding to
instance 1 — the copied pipe's length becomes
`{ "expr": "pipe('seg1').length" }` — so retuning the first segment retunes
the whole line. Turn linking off when the copies are meant to differ: a
tapered line, a degraded segment, a per-segment variation edited by hand.
Canvas and physical positions are never linked; they are offset per instance.
The expression syntax and the bindable-field allowlist are specified in
[`docs/parameter-bindings.md`](parameter-bindings.md) (see section 3.10).

Linking interacts with two other features worth knowing about:

- **Sweeps.** A formula-bound field cannot be a sweep target (a sweep writes
  literal numbers, and overwriting a binding would silently lose the
  formula), so the linked copies' parameters are not sweepable directly.
  Instance 1 keeps the literal and stays sweepable — sweeping it propagates
  through the links to every copy, which is usually exactly what you want
  from a uniform line.
- **Actuator set points are linked too.** Valve positions, dynamic
  check-valve initial positions and regulator set pressures are bindable
  fields like any other, so with linking on they follow instance 1 as well.
  That is consistent with the checkbox contract, but if your copies are
  meant to be actuated or tuned _differently_, link parameters off (or
  re-point those fields by hand afterwards).

**Split pipe.** For the common case — one pipe that needs more resolution and
nothing else — select the pipe and choose **Split…** from the canvas
selection-actions menu or the right-click menu (beside **Repeat as chain…**). The
dialog asks for the segment count and splits a selected pipe or heated pipe
into N equal series segments in place: N−1 internal nodes
and N−1 new pipes are inserted, and the original branch keeps its id as the
last segment. The extensive quantities are _divided_, not duplicated — total
length, elevation change, and a heated pipe's $UA$ come out of the split
exactly as they went in (copying $UA$ verbatim would multiply the wall heat
leak by N) — while the intensive quantities (diameter, roughness, wall
temperature) are copied to every segment. Each inserted node inherits its
initial pressure and temperature from the internal endpoint and binds its
volume to its own upstream pipe, so a split line stays transient-ready.

**Known limitations.**

- **Series chaining only.** Repeat builds an end-to-end chain; there is no
  parallel repeat (N identical tubes sharing an inlet and outlet header) in
  this release.
- **Controllers, logic rules, and reacting junctions are not cloned or
  retargeted.** They are top-level records keyed by id (sections 3.8 and
  3.9.2), and Repeat touches only nodes, solid nodes, branches, and
  conductors — a copied valve arrives uncontrolled, and a copy of a combustor
  node is a plain internal node. The Repeat as chain dialog and the Split dialog warn
  when the unit you are about to copy is actually referenced by one of these
  records; the copies themselves are always left out of them.
- **Discretize on Base.** Repeating or splitting while a named variant is
  active records the whole structural change in that variant's patch (the
  copies become variant-only additions, and switching back to Base hides the
  chain). That round-trips correctly, but a discretization is structural —
  run it on Base unless the segment count itself is what the variant varies.
- **The count is not stored.** A repeat has no memory of how it was made; to
  change N, undo (Ctrl/Cmd+Z — the whole repeat is one undo step) and run it
  again.

Copied nodes and solid nodes keep the template's subnetwork membership (the
`group` field is cloned with the node), so a repeated unit lands inside the
same subnetwork tab, tiled by the canvas spacing exactly as on the main
canvas.

---

# 4. Mathematical Formulation

## 4.1 Governing Equations

### 4.1.1 Mass Conservation

For every internal fluid node $i$, with inflows counted positive:

$$\sum_\text{in} \dot m - \sum_\text{out} \dot m = 0 \qquad \text{(steady)}$$

$$\sum_\text{in} \dot m - \sum_\text{out} \dot m + \frac{d}{dt}\left(\rho_i V_i\right) = 0 \qquad \text{(transient)}$$

Boundary nodes enforce no mass residual; they absorb or supply whatever flow the
network demands. This is why at least one boundary node is mandatory — without
one, mass conservation alone leaves the pressure level undetermined.

### 4.1.2 Branch Momentum

Each branch supplies one algebraic momentum relation between its endpoint
pressures and its mass flow rate. With the component pressure-drop function
$\Delta P_c(\dot m, \rho, \mu, t)$:

$$P_\text{from} - P_\text{to} - \Delta P_c(\dot m) - \Delta P_\text{accel} = 0$$

The acceleration (momentum-flux) term is included only when
`settings.momentumFlux` is enabled:

$$\Delta P_\text{accel} = \left(\frac{\dot m}{A}\right)^{2}\left(\frac{1}{\rho_\text{to}} - \frac{1}{\rho_\text{from}}\right)$$

evaluated at the endpoint states with the component's flow area; a tapered pipe
(`diameterOut`) contributes each endpoint's own area, so velocity-head change
from area taper is represented. The term vanishes identically for
constant-density flow and captures the pressure paid to accelerate a fluid that
expands along a branch through heating, decompression, or area change. It is
off by default so that published-benchmark baselines are unchanged, and
branches whose component carries no flow area contribute no term.

The endpoint (central) form above is an exact integral balance, so it also
admits nonphysical discrete roots near a sonic transition — "expansion
shocks" (a subsonic upstream state jumping to a supersonic downstream state
away from an area minimum), forbidden by the second law but algebraically
valid — and on some throat-clustered transonic grids it has no admissible
root at all. `settings.momentumFluxScheme` selects how compressible
branches (ideal gas always; real fluid when `kineticEnergy` is on, which is
when its density carries the Mach coupling) evaluate the term:

- `"upwind"` (default) — **limited-upwind faces** (GFSSP-style donor-cell
  momentum advection with a MUSCL/van Albada limited face density). Each
  compressible branch carries one exit-face velocity built from its
  _upstream_ node's density plus a slope-limited correction, and its
  momentum row advects the feeding branches' face velocities. A momentum
  row's sensitivity to its downwind density is bounded by grid-smooth
  increments, so the expansion-shock roots cease to exist and transonic
  solves converge from cold starts. Accuracy is second-order on smooth
  profiles and first-order at the sonic cell: choked mass flow lands within
  2–6% of the analytic value on the validation grids. Liquids, real fluids
  without `kineticEnergy`, species mixtures, junction-inlet branches, and
  chain entrances keep the central form bit-identically (with no Mach
  coupling there is no expansion-shock pathology, and for them the central
  form is exact).
- `"central"` — the endpoint form everywhere. Sub-1% choked-flow accuracy
  when it converges to the physical root, which requires a warm start on
  the physical branch; the second-law audit
  (`settings.transonicAdmissibility`, on by default) checks every converged
  ideal-gas branch against the entropy condition and, because a jump in a
  constant-area duct can satisfy that condition, also rejects any
  subsonic-to-supersonic crossing that does not touch a strict area
  minimum (unless the downwind node is cooled or the passage widens
  there). It re-seeds and re-solves on a violation, and reports unresolved
  violations in `SteadyResult.warnings`.

See [combustion.md](combustion.md) and the derivations in
`crates/core/src/solver/kernel.rs` and `crates/core/src/solver/admissibility.rs`.

> **Validity.** Without `kineticEnergy` these relations assume low-Mach flow;
> with it they extend to compressible duct flow up to and through choking,
> including seeded supersonic bells (section 4.1.4). See section 1.7.

### 4.1.3 Fluid Energy

Steady state fluxes upwinded enthalpy with no storage:

$$\sum_\text{in} \dot mh_\text{upwind} - \sum_\text{out} \dot mh_\text{node} + \dot Q_\text{in} = 0$$

The transient form stores internal energy:

$$\frac{d}{dt}(m u) = \sum_\text{in} \dot mh_\text{upwind} - \sum_\text{out} \dot mh_\text{node} + \dot Q_\text{in}$$

with $m = \rho V$, $u$ the specific internal energy, and $h$ the specific
enthalpy. $\dot Q_\text{in}$ collects the node `heatInput`, convective heat from
attached conductors, and any branch heat delivered by a `heatedPipe`.

Using $u$ for storage and $h$ for flux is what makes flow work come out right.
For an ideal gas, $c_p - c_v = R$, which yields adiabatic blowdown cooling
($T \propto m^{\gamma-1}$) and adiabatic fill heating approaching
$\gamma T_\text{supply}$. For liquids $c_v = c_p$ and $dm/dt \approx 0$, so
behavior is unchanged from a $c_p$ formulation. For real fluids $h(P,T)$ and
$u(P,T)$ come directly from CoolProp, giving genuine non-ideal cooling — a
nitrogen blowdown from 10 MPa drops more than 20 K.

By default both forms flux _static_ enthalpy (section 1.7); the optional
stagnation-enthalpy form is described in section 4.1.4.

### 4.1.4 Compressible Duct Flow (`kineticEnergy`)

`settings.kineticEnergy: true` (any fluid model, steady or transient; species
networks keep the segregated update) switches the energy equation to transport
_stagnation_ enthalpy,

$$h_0 = h + \tfrac12 v^2, \qquad v = \frac{\dot m}{\rho A},$$

so the kinetic-energy content of the stream is carried and static temperature
falls as the flow accelerates, conserving $T_0$ along an adiabatic duct. The
momentum equation's friction and acceleration terms are then evaluated at the
resulting static states; friction uses the harmonic mean of the endpoint static
densities, the correct integral weighting for a flow that accelerates along the
segment.

Together with `settings.momentumFlux`, this closes the quasi-1-D compressible
duct equations. A chain of `pipe` branches — with a constant `frictionFactor`
and, for nozzles, linear taper via `diameterOut` — then reproduces:

- **Fanno flow** — friction-driven acceleration in an adiabatic constant-area
  duct, choking at $M = 1$ at the critical length;
- **Rayleigh flow** — thermal choking in a frictionless heated duct (node
  `heatInput` supplies the wall heat);
- **combined friction and heat**, and **converging–diverging nozzles** with
  friction and heat transfer — subsonic venturis through fully choked
  transonic operation with a supersonic bell (sections 1.7 and 7.7).

The solver detects this configuration and couples node enthalpies into the
Newton system alongside pressures and mass flows (the coupled `[P, ṁ, h]`
system), which is what lets it hold near-sonic exit states that a segregated
energy update cannot. This applies in **both** modes: steady solves always take
the coupled row, and transient solves take it too — for real fluids, and, via
`useCoupledHMode`, for every analytic (non-real-fluid) `kineticEnergy` network,
whether or not it declares a reacting junction (see
[`combustion.md`](combustion.md)). Species-transport networks are the exception
and keep the segregated update. Solved branches report a Mach number in the
results. Near-choked cases benefit from grids clustered near the choke point.
Under the default `momentumFluxScheme: "upwind"` they converge from cold
starts; the `"central"` scheme requires reasonable initial guesses —
`branches[].initialMdot` plus node pressure/temperature seeds on the physical
branch — as GFSSP itself does (section 4.1.2).

The capability is verified against analytic solutions in a recreation of the
NASA GFSSP compressible-flow verification paper (Bandyopadhyay & Majumdar,
TFAWS 2007, NTRS 20070036728) in
`crates/core/tests/compressible_duct_flow.rs`: all five cases (Fanno,
Rayleigh, combined, adiabatic nozzle, heated nozzle) match an RK4 integration
of the generalized 1-D compressible-flow ODE within the paper's own 5 %
agreement band; this is analytic verification, not a comparison with
GFSSP output. Real-fluid transonic flow is verified in
`crates/core/tests/real_fluid_transonic.rs`: a real-fluid (CoolProp HEOS) nitrogen choked
CD nozzle matches an analytic ideal-gas twin (same grid, same scheme, N₂'s
R and γ) on mass flow to 0.17 %, chokes within the upwind scheme's
documented margin, and reaches the same root from a flat cold start.

### 4.1.5 Solid Energy and Conjugate Coupling

For each solid node, summing over attached conductors:

$$\sum \dot Q + \dot Q_\text{src} = 0 \qquad \text{(steady)}$$

$$\sum \dot Q + \dot Q_\text{src} + m c_p \frac{dT}{dt} = 0 \qquad \text{(transient)}$$

Conductor laws:

- **Conduction** — $\dot Q = \dfrac{kA}{L}\left(T_\text{from} - T_\text{to}\right)$
- **Convection** — $\dot Q = h_c A\left(T_\text{solid} - T_\text{fluid}\right)$
- **Radiation** — $\dot Q = \varepsilon \sigma A F\left(T_\text{from}^4 - T_\text{to}^4\right)$

The thermal subsystem is solved by Newton–Raphson. Radiation contributes its
exact derivative $\partial \dot Q/\partial T = 4\varepsilon\sigma A F T^3$, which
matters for convergence because the fourth-power law is stiff. Fluid-solid
convection is coupled implicitly, as noted in section 3.5.

### 4.1.6 Species Transport and Reacting Flow

Species are handled by operator splitting rather than monolithic Newton coupling.
Advective transport is upwinded in the outer successive-substitution loop,
mirroring the enthalpy update. Once per converged time step, a node-local stiff
chemistry sub-step integrates the Arrhenius source terms with a first-order
backward-difference method, dense Newton, and adaptive sub-stepping, updating
each internal node's composition and temperature.

This species-transport reacting-flow path is transient-only and ideal-gas-only;
`realFluid` and `incompressible` combinations with species are rejected by
validation. It is distinct from the CEA-coupled reacting-junction model
described in section 3.9.2 and [`combustion.md`](combustion.md). The first-order
integrator is robust for small reaction sets but requires many small sub-steps
at tight tolerances; large detailed mechanisms would want a higher-order stiff
method.

## 4.2 Equations of State

| Model              | Density                                            | Enthalpy                    | Notes                                                                                                            |
| ------------------ | -------------------------------------------------- | --------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `incompressible`   | $\rho = \text{const}$                              | $h = c_p T$                 | $\mu$ constant; `water` preset                                                                                   |
| `idealGas`         | $\rho = P/(RT)$                                    | $h = c_p T$                 | Custom `R`, `gamma`, `mu`, `cp` for He, CO₂, …; `air` preset                                                     |
| `expandableLiquid` | $\rho(T) = \rho_0\left[1 - \beta (T - T_0)\right]$ | $h = c_p T$                 | Enables buoyancy loops; `waterExpandable` preset uses $\rho_0 = 998$, $\beta = 2.07\times10^{-4}$, $T_0 = 293$ K |
| `realFluid`        | CoolProp $\rho(P,T)$                               | CoolProp $h(P,T)$, $u(P,T)$ | NIST-grade $\mu$, $c_p$, $c_v$; two-phase by HEM                                                                 |
| `incompCoolant`    | CoolProp INCOMP fit $\rho(T, x)$                   | $h(T, P)$ of the fits       | Heat-transfer fluids and aqueous solutions (glycols, brines); $\mu$, $c_p$, $k$ fits in $T$; liquid only        |

A fluid spec is `{ model, preset?, params? }`. `preset` is a quick-select for
the analytic models — `water`, `air`, or `waterExpandable` — and is not used by
`realFluid`. `params` supplies the constants of the chosen model; every key is
optional (except the names and concentration of `realFluid` and
`incompCoolant`), keys not recognized by a model are ignored (`incompCoolant`
rejects them), and a matching `preset`
short-circuits `params` entirely.

| Model              | `params` keys                    | Meaning                                                                                                                            |
| ------------------ | -------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `incompressible`   | `rho`, `mu`, `cp`                | Density kg/m³, dynamic viscosity Pa·s, specific heat J/(kg·K)                                                                      |
| `idealGas`         | `R`, `gamma`, `mu`, `cp`         | Specific gas constant J/(kg·K), ratio of specific heats, viscosity Pa·s, specific heat J/(kg·K) — this is how helium or CO₂ is set |
| `expandableLiquid` | `rho0`, `beta`, `T0`, `mu`, `cp` | Reference density kg/m³ at reference temperature `T0` K, volumetric expansion coefficient 1/K, viscosity, specific heat            |
| `realFluid`        | `fluidName`, `backend`           | Canonical CoolProp HEOS name or unambiguous alias; everything else comes from the equation of state. `backend`: `"tabular"` (default) or `"heos"`, see below |
| `incompCoolant`    | `fluidName`, `concentration`     | CoolProp INCOMP library name (`MEG`, `MPG`, `T66`, …; `INCOMP::` prefix optional) and, for a solution, its fraction in the fluid's basis |

`fluidName` is the only way a real fluid is selected — there is no `realFluid`
preset — and it is resolved through the alias canonicalization described in
[`docs/fluid-catalogue.md`](fluid-catalogue.md).

**Incompressible coolants (`incompCoolant`).** The 120 non-example fluids
of CoolProp's incompressible library (`openflume fluids list --incomp`):
pure heat-transfer fluids such as Therminol 66 (`T66`) or Syltherm 800
(`S800`), and binary solutions such as ethylene or propylene glycol–water
(`MEG`, `MPG`, `AEG`, `APG`), brines and alcohol–water. Every property is a
CoolProp fit in temperature and, for a solution, concentration $x$; density
does not depend on pressure, and
$h(T,P) = \int c\,dT + P\,(1/\rho)\left(1 + (T/\rho)\,\partial\rho/\partial T\right)$,
$u = h - P/\rho$, $c_v = c_p$ (reference $h = s = 0$ at 293.15 K and
101325 Pa at the fluid's own concentration, so enthalpies of different
concentrations are not on a common scale). The solver carries enthalpy for
these nodes, as for a real fluid, but there is no saturation dome:

```json
"fluid": { "model": "incompCoolant", "params": { "fluidName": "MPG", "concentration": 0.4 } }
```

- `concentration` is a fraction (0.4 for 40 %) in the fluid's own basis —
  mass fraction for the `M…` solutions, volume fraction for `AEG`, `APG`,
  `AN`, `ZM` and the other commercial blends; the Setup panel and
  `fluids list --incomp` show each fluid's basis and range. It is required for
  a solution and rejected for a pure fluid. CoolProp's `"MPG-40%"` and
  `"MPG[0.4]"` spellings are accepted in `fluidName` instead, but not
  together with `concentration`. Other `params` keys are rejected.
- The fits are not extrapolated. Validation rejects node and boundary
  temperatures (including schedule points, and the 300 K default of a node
  without one) outside $[T_\text{min}, T_\text{max}]$ or below the freezing
  point of the solution, and pressures below the fluid's vapour pressure
  where it has one (the liquid would boil). A temperature less than 2 K above
  the freezing point is accepted with a warning (readiness checklist, CLI
  `warning:`). During iterations, states are clamped into the fit box.
- Transport: viscosity and conductivity come from the fits; the `Food…`
  entries have no viscosity fit and run with $\mu = 0$ (warned). Convection
  correlations accept `dittusBoelter` and `custom`; the boiling and chilldown
  correlations, `cavitatingVenturi` and node `quality` need a real fluid.
  There is no speed of sound.

The real-fluid path evaluates properties through `openflume-heos`, a pure-Rust
implementation of CoolProp's Helmholtz-energy (HEOS) backend with CoolProp's fluid
data embedded, verified against reference tables generated from CoolProp; there is
nothing to load or initialise. A generated 124-fluid HEOS
catalogue with alias canonicalization is documented in
[`docs/fluid-catalogue.md`](fluid-catalogue.md); derivative
semantics and performance guidance (the TypeScript-era study and the current
Rust numbers) are in
[`docs/real-fluid-performance.md`](real-fluid-performance.md).

**Property backend (`params.backend`).** Two backends evaluate the same
equations of state:

- `"tabular"` (default since 0.5.0) answers each pressure–enthalpy state from
  bicubic tables built from HEOS on first use, in small tiles around the states
  a solve actually visits, so it builds nothing it does not need. A lookup costs
  0.3–1.1 µs against 4–40 µs for a Helmholtz flash. Outside the near-critical
  band the tables reproduce HEOS to about 1e-7 relative in temperature and
  density and 1e-6 in $c_p$, $\mu$ and $k$ (measured per fluid in
  [`docs/dev/tabular-backend.md`](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/tabular-backend.md)). States the tables
  do not serve are answered by HEOS itself and counted: the near-critical band
  ($0.95\,P_{sat,max} \le P \le 1.05\,P_c$ around the critical enthalpy),
  cells HEOS cannot compute, states within a hair of the saturation curve, and
  anything outside the tabulated range. Solved networks agree with HEOS to the
  bounds listed in `crates/core/tests/tabular_vs_heos.rs`. The CLI reports how
  many property updates fell back to HEOS, and why (`openflume solve
  --diagnostics`).
- `"heos"` flashes the Helmholtz-energy equation of state directly at every
  call. Choose it for work that sits near the critical point (the tables hand
  that band to HEOS anyway, but the joins at its edges are continuous only to
  the interpolation error, not smooth), for reference checks against CoolProp
  or published property data, and when a result depends on quantities the
  tables do not tabulate (entropy, $c_v$, speed of sound and the second
  derivatives are evaluated by HEOS at the table's state, so they inherit its
  temperature and density error).

`openflume solve --backend heos|tabular` overrides the choice for every real
fluid of a run without editing the file.

**Two-phase (HEM).** Transient two-phase flow is supported for real fluids
through a homogeneous-equilibrium model, in which the liquid and vapour phases
are assumed to travel at the same velocity and to be in thermodynamic
equilibrium at the local pressure. Its three parts are:

- **Properties** — mixture state is evaluated from pressure and enthalpy
  (`statePH`) rather than pressure and temperature, because inside the dome
  $T$ is no longer an independent coordinate. Enthalpy fixes the quality
  $x$, and mixture density follows from the saturated-phase values.
- **Solution** — the network is solved with the extended `[P, ṁ, h]`
  system, so nodal enthalpy is a coupled unknown rather than a lagged update.
  This is what allows a node to sit on the saturation line for many steps
  without oscillating across it.
- **Momentum** — the `pipe`, `orifice`, and `valve` pressure-drop relations are
  evaluated with the **HEM mixture density** and a **McAdams** mixture
  viscosity, $1/\mu = x/\mu_g + (1-x)/\mu_f$, so friction factor and Reynolds
  number stay defined and continuous through the dome.

Conjugate heat transfer in two-phase flow uses the Miropolskii film-boiling
correlation (section 4.4). The HEM assumption is most accurate for dispersed,
high-mixing, or low-quality flows; its limits are stated in section 1.7 and its
verification record in sections 8.2 and 8.4.

For branches with elevation change the solver averages upstream and downstream
density when forming the elevation head, which is essential for
natural-circulation loops driven by thermal expansion.

## 4.3 Branch Component Relations

Unless noted, $v = \dot m/(\rho A)$ and the $\dot m|\dot m|$ form is used so that
the relation is smooth, correctly signed, and differentiable through zero flow.

### 4.3.1 Pipe

Darcy–Weisbach friction plus hydrostatic head:

$$\Delta P = f\frac{L}{D}\frac{\rho v |v|}{2} + \rho g\Delta z$$

with the friction factor $f = 64/\mathrm{Re}$ for $\mathrm{Re} < 2300$, the
Swamee–Jain explicit approximation for $\mathrm{Re} \ge 4000$,

$$f = 0.25 \Big/ \left[\log_{10}\left(\frac{\varepsilon}{3.7 D} + \frac{5.74}{\mathrm{Re}^{0.9}}\right)\right]^{2},$$

and, for $2300 \le \mathrm{Re} < 4000$, a cubic smoothstep blend of the two
evaluated at the actual Reynolds number,

$$f = (1-s)\frac{64}{\mathrm{Re}} + s\,f_\text{SJ}(\mathrm{Re}), \qquad s = t^2(3-2t), \quad t = \frac{\mathrm{Re}-2300}{4000-2300},$$

whose weight has zero slope at both ends, so $f$ and $df/d\mathrm{Re}$ are
continuous across the transition. Optional lumped inertia is described in
section 4.5.1.

An optional constant `frictionFactor` overrides the correlations with a
prescribed Darcy $f$ (0 gives a frictionless pipe), as textbook Fanno/Rayleigh
problems and code-to-code comparisons require. An optional `diameterOut` makes
the segment linearly tapered from `diameter` to `diameterOut`: friction uses
the mean flow area, and with `momentumFlux` each endpoint contributes its own
area to the acceleration term. A chain of tapered pipes models a
converging–diverging nozzle (section 4.1.4).

### 4.3.2 Orifice

One restriction, one mass-flow law, for every fluid:

$$\dot m = C_d A\, Y(r,\kappa)\,\sqrt{2\rho_\text{up}\Delta P}$$

$Y$ is the ISO/AGA expansibility factor for a simple restriction ($\beta\to 0$):

$$Y(r,\kappa)=\sqrt{\frac{\kappa}{\kappa-1}\frac{r^{2/\kappa}-r^{(\kappa+1)/\kappa}}{1-r}},\qquad r=\frac{P_\text{down}}{P_\text{up}}$$

The isentropic exponent $\kappa$ comes from the branch fluid: the constant
$\gamma$ for an ideal gas, $a^2\rho/P$ from the equation of state for a real
fluid, and omitted ($Y=1$) for an incompressible liquid. $Y\to 1$ as
$\Delta P/P\to 0$, so the incompressible Bernoulli inversion

$$\Delta P = \frac{\dot m |\dot m|}{2\rho\left(C_d A\right)^2}$$

is recovered automatically. When $r$ falls below the critical ratio
$r_\ast=(2/(\kappa+1))^{\kappa/(\kappa-1)}$ the same formula is evaluated at
$r_\ast$ and mass flow no longer depends on further back-pressure drop
(choked). Legacy models authored as `orificeCompressible` load as this
component. $\kappa$ is evaluated once, at the upstream state, so the closure is
an ideal-gas isentrope with that exponent. That is accurate for gases, but for a
dense supercritical fluid $\kappa$ changes strongly along the expansion and the
closure over-predicts choked flow (by a median 30 % against nitrogen nozzle
data, section 8.4). For a liquid, $\kappa$ is large, $Y \approx 1$, and the
closure does not represent flashing.

### 4.3.3 Cavitating Venturi

An analytical choked-flow closure for real fluids, blending two regimes. When
throat pressure reaches the saturation pressure $P_v(T_\text{up})$ the flow
chokes and becomes independent of downstream pressure:

$$\dot m_\text{choked} = C_d A\sqrt{2\rho\left(P_\text{up} - P_v\right)}$$

At small overall $\Delta P$ the throat never reaches $P_v$ and the component
behaves as an incompressible orifice on $P_\text{up} - P_\text{down}$. The
recovery factor $r$ sets the critical downstream pressure
$P_\text{crit} = r P_\text{up} + (1-r) P_v$ at which cavitation onset occurs, and
the transition is smoothed by

$$\text{blend} = \tfrac12\left[1 + \tanh\left(\frac{100\left(P_\text{crit} - P_\text{down}\right)}{P_\text{up} - P_v}\right)\right].$$

Note that $r$ has two different starting values depending on how the branch is
created: omitting `recoveryFactor` gives the solver default 0.0, meaning no
diffuser recovery and legacy simple-orifice onset behavior, whereas placing the
component from the interface seeds it at 0.5. Set it explicitly rather than
relying on either.

Requires `realFluid`, since $P_v$ is needed; validation rejects it otherwise.

### 4.3.5 Resistance and Custom Resistance

$$\Delta P = \frac{K\dot m |\dot m|}{2 \rho A^2}$$

`customResistance` accepts either a constant $K$ or a table of
$K(\mathrm{Re})$ pairs, in which case a `diameter` is required to form the
Reynolds number.

### 4.3.6 Valve

Effective discharge area scales with position $p(t)$, optionally driven by a
schedule:

$$\Delta P = \frac{\dot m|\dot m|}{2\rho\left(C_d Ap\right)^2}, \qquad \left(C_d A p\right)_\text{eff} = \max\left(pC_d A, 10^{-9}\right)$$

The floor area at $p = 0$ keeps the Jacobian non-singular; a fully closed valve
therefore leaks negligibly rather than dividing by zero.

### 4.3.7 Check Valve

Forward flow behaves as an orifice; reverse flow meets a smooth, very large
resistance:

$$\Delta P = C\dot m|\dot m| + R(\dot m)\dot m$$

with $C = 1/(2\rho C_d^2 A^2)$, $R(\dot m) = R_0 (1 - s)$,
$s = \tfrac12\left[1 + \tanh(\dot m/\epsilon)\right]$, $R_0 = 10^{11}$, and
$\epsilon = 10^{-3}$. The `tanh` switch is deliberate: a hard discontinuity at
zero flow would stall Newton iteration.

### 4.3.8 Dynamic Check Valve

Where `checkValve` (§4.3.7) treats the poppet position as an instantaneous,
smooth function of flow direction, `dynamicCheckValve` gives the poppet a
genuine mechanical degree of freedom: travel $x \in [0, x_\text{stroke}]$
advanced by a linear spring-mass-damper ODE driven by the pressure force on
the disc,

$$m\ddot x + c\dot x + kx = \Delta P \cdot A_\text{disc} - F_\text{preload}, \qquad \Delta P = P_\text{from} - P_\text{to}$$

with an inelastic hard stop at $x = 0$ and $x = x_\text{stroke}$. The preload
$F_\text{preload}$ is the spring's closing force at $x = 0$, so the cracking
pressure is $\Delta P_\text{crack} \approx F_\text{preload}/A_\text{disc}$.
Fractional opening $p = x/x_\text{stroke}$ then drives the same orifice
relation as `valve`/`checkValve`:

$$\Delta P = \frac{\dot m|\dot m|}{2\rho\left(C_d A p\right)_\text{eff}^2}, \qquad \left(C_d A p\right)_\text{eff} = \max\left(pC_dA, 10^{-9}\right)$$

The ODE is integrated once per **accepted** transient step (semi-implicit
Euler), using the pressure differential of the step just solved — never during
the Newton solve itself, so `position` is a frozen constant at every trial
iterate and finite-difference perturbation, exactly like `valve`'s
`positionOverride`. This is a one-step-lagged coupling between the mechanical
and fluid states, standard for lumped valve-dynamics models; it can
occasionally show one step of reverse-flow leakage right before the valve
slams shut, which is the "water-hammer precursor" real check valves exhibit,
not a modeling artifact. Steady-state solves (and the very first transient
step) never advance the ODE, so `position` simply holds `initialPosition` for
the whole solve — a fixed-position valve. Model a transient to see opening
lag, slam-shut, and chatter.

### 4.3.9 Relief Valve

Closed below the crack pressure, opening smoothly to full-open pressure, with the
same reverse blocking as the check valve:

$$\left(C_d A\right)*\text{eff} = C_d A \cdot \text{smoothstep}\left(P*\text{crack}, P_\text{full}, \Delta P\right), \qquad \Delta P = \frac{\dot m |\dot m|}{2\rho \left(C_d A\right)_\text{eff}^2} + R(\dot m)\dot m$$

### 4.3.10 Pump

Pressure _rise_ is interpolated from a curve of volumetric flow versus rise,
$Q = \dot m/\rho$, and returned as a negative drop:

$$\Delta P_\text{pump} = -\text{interp}(Q)$$

The curve must be monotonically decreasing in rise so that a unique operating
point exists. No shaft work enters the energy equation (section 1.7).

### 4.3.11 Bend

An Idelchik/Crane-style loss coefficient plus arc friction:

$$K_\text{bend} = K_{90}\left(\frac{\theta}{90}\right)^{0.85}, \qquad K_\text{arc} = f\frac{L_\text{arc}}{D}, \qquad \Delta P = \frac{\left(K_\text{bend} + K_\text{arc}\right)\dot m|\dot m|}{2\rho A^2}$$

### 4.3.12 Area Change

Borda–Carnot sudden expansion and an empirical sudden-contraction coefficient,
direction-aware so that reversed flow swaps the inlet and outlet roles:

$$K_\text{exp} = \left(1 - \frac{A_\text{in}}{A_\text{out}}\right)^{2}, \qquad K_\text{con} = 0.5\left(1 - \frac{A_\text{out}}{A_\text{in}}\right)^{0.75}, \qquad \Delta P = \frac{K\dot m|\dot m|}{2\rho A_\text{ref}^2}$$

### 4.3.13 Flow Source

Imposes a mass flow rate regardless of pressure difference,
$\dot m = \dot m_\text{set}(t)$, optionally from a schedule. Useful for
prescribing a demand leg or a metered feed, but note that it will impose that
flow no matter how unreasonable the pressures required.

### 4.3.14 Regulator

Holds downstream pressure at a set point using a smooth minimum between the set
pressure and an orifice-like upstream drop, so the component acts as a regulator
while it has authority and as a restriction when it does not:

$$P_\text{down} - \text{softmin}\left(P_\text{set}, P_\text{up} - \Delta P_\text{orifice}(\dot m)\right) = 0$$

### 4.3.15 Heated Pipe

Identical hydraulics to `pipe`, plus convective heat transfer in
effectiveness-NTU form against a specified wall temperature:

$$\dot Q = \dot m c_p\varepsilon\left(T_\text{wall} - T_\text{in}\right), \qquad \varepsilon = 1 - \exp\left(-\frac{UA}{\dot m c_p}\right)$$

The heat is delivered to the downstream node's energy balance. This is the
lightweight alternative to building an explicit solid node and conductor when the
wall temperature is known rather than solved.

### 4.3.16 Pressure Drop Table

Pressure drop interpolated from tabulated $(\dot m, \Delta P)$ pairs, with at
least two points and strictly increasing mass flow. Outside the table, behavior
is set by `extrapolate`: `clamp` holds the end value, `linear` continues the end
slope. This is the standard way to enter vendor test data.

### 4.3.17 User Component

Executes a user-authored `pressure_drop(args)` and optional `heat(args)` (sandboxed
Rhai functions) from an entry in `componentLibrary` or from the local component
library on disk.
Callbacks receive scalar flow and state arguments plus a branch-scoped read-only
fluid accessor. There is no global registry, register access, async API,
persistent state, or dual-number derivative support, so these branches always
take finite-difference Jacobian entries. See
[`docs/usercode.md`](usercode.md).

### 4.3.18 Rectangular Channel

`rectChannel` is a straight channel of rectangular cross-section, width $w$
and height $h$ — the standard geometry of soft-lithography (PDMS), etched-glass
and milled microfluidic chips. Fully developed laminar flow uses the exact
Fourier-series solution of the rectangular-duct Poisson problem (White,
_Viscous Fluid Flow_; Bruus, _Theoretical Microfluidics_ eq. 3.56), summed to
machine precision:

$$R_\text{hyd} = \frac{\Delta P}{Q} = \frac{12\mu L}{a^3 b\,F}, \qquad F = 1 - \frac{192\,a}{\pi^5 b}\sum_{n\ \text{odd}}\frac{\tanh(n\pi b/2a)}{n^5}$$

with $a = \min(w,h)$, $b = \max(w,h)$. Equivalently the Darcy Poiseuille
number is $f\,Re_{D_h} = 24 D_h^2/(a^2F)$ on the hydraulic diameter
$D_h = 2wh/(w+h)$: 56.91 for a square, 96 for parallel plates (Shah & London,
Table 41, reproduced to 0.02 %). A circular `pipe` given $D_h$ mis-predicts
the flow of a 2:1 channel by about 30 %.

Below $Re_{D_h} = 2300$ the law is evaluated directly as
$\Delta P = R_\text{hyd}Q$ (linear, exact as $Re \to 0$). Above it, $f$ blends
smoothly to Swamee–Jain on $D_h$ exactly like `pipe` (§4.3.1), with the duct's
own $f\,Re$ in the laminar limb. `roughness` (default 0) only matters there.
`elevationChange` adds $\rho g\Delta z$. Reported velocity is $Q/(wh)$ and the
Reynolds number uses $D_h$. Entrance effects are neglected
($L_e \approx 0.06\,Re\,D_h$ is a vanishing fraction of a microchannel).

Microchannel flows (nL/min to µL/min) sit far below the residual wrappers'
$10^{-7}$ kg/s zero-flow linearisation threshold, so `rectChannel` and
`capillaryChannel` opt out of it (`exactNearZeroFlow`), and both start Newton
from $\dot m = 10^{-9}$ kg/s instead of the network default 0.1 kg/s.

### 4.3.19 Capillary Channel

`capillaryChannel` is a rectangular channel that can be partly filled with
liquid, the rest being gas. It is the building block for capillary-driven
("capillaric") circuits: capillary filling, capillary pumps, stop (burst)
valves, trigger valves, and air-trap detection. The network fluid must be
`incompressible` — it is the liquid. Gas is treated as incompressible and
leaves through **dry** nodes, so one volumetric flow $Q = \dot m/\rho$ runs
through every branch, liquid or gas: wherever liquid advances, the same volume
of gas is pushed ahead of it.

**Momentum relation.** With liquid occupying length $s$ from the end it
entered by ($\sigma = +1$ for `from`, $-1$ for `to`):

$$P_\text{from} - P_\text{to} = R_\ell(s)\,Q + R_g(L-s)\,Q - \sigma P_\text{cap} + \rho g\,\Delta z\,\frac{s}{L}$$

$R_\ell$ is the `rectChannel` law with the network viscosity, $R_g$ the laminar
law with `gasViscosity` (default $1.81\times10^{-5}$ Pa·s). The Young–Laplace
capillary pressure of the meniscus, positive when it wicks liquid in, is

$$P_\text{cap} = \gamma\left[\frac{\cos\theta_\text{top} + \cos\theta_\text{bottom}}{h} + \frac{2\cos\theta_\text{sides}}{w}\right]$$

from `surfaceTension` $\gamma$ (default 0.072 N/m) and the advancing contact
angles in degrees (`contactAngle` for every wall, optionally overridden per
wall — e.g. a hydrophilic glass floor under a hydrophobic PDMS roof).
`capillaryPressure` overrides the value for wicks that are not plain
rectangles (pillar-array capillary pumps, paper).

**Fill state.** Each channel is `dry`, `filling`, `full`, `pinnedInlet`,
`pinnedOutlet`, or `trapped`. Pinned and trapped channels are closed: their
resistance is $10^6$ times the full-liquid value. Each node touched by a
capillary channel is wet or dry; set `initiallyWet` on loaded inlet
reservoirs. By default a node is dry when every branch at it is a
`capillaryChannel`. Only capillary channels may touch dry nodes.

The fill state is frozen during each Newton solve and advanced once per
accepted transient step (with snapshot and rollback for adaptive candidates):

- A **filling** meniscus integrates $A\,ds/dt = q(s)$ across the step (RK4
  sub-steps) against the Thevenin equivalent of the rest of the network seen
  from the channel's nodes — the driving-point conductance $G_\text{th}$ of the
  network linearised at the solved state:

  $$q(s) = \frac{q_0\,[1 + G_\text{th}R(s_0)] - G_\text{th}\,k\,(s-s_0)}{1 + G_\text{th}R(s)}, \qquad R(s) = R_\ell(s) + R_g(L-s), \quad k = \frac{\rho g\Delta z}{L}$$

  Fixed-pressure reservoirs ($G_\text{th}\to\infty$) give the Washburn law
  exactly, including its stiff start; a syringe pump ($G_\text{th}=0$) gives
  $q = q_0$ exactly; a channel behind any linear network is exact in its own
  resistance change. Only the coupling between several fronts moving at once
  is first order in $\Delta t$.

- A front that reaches $s = 0$ pins at the entrance (`pinnedInlet`); it
  reopens when $P_\text{wet} - P_\text{dry} + P_\text{cap} > 0$. A dry channel
  reached by liquid starts `pinnedInlet` when $P_\text{cap} \le 0$ (a
  hydrophobic entrance).
- A front that reaches $s = L$ wets the exit node — unless a `stopValve`
  guards that end, in which case it pins (`pinnedOutlet`) and **bursts** when
  $P_\text{wet} - P_\text{dry} - \rho g\Delta z \ge \Delta P_\text{burst}$. For
  sidewalls opening out at angle $\beta$ (`expansionAngle`, default 90°) while
  the roof and floor continue (Cho et al., _J. Colloid Interface Sci._ 306,
  2007):

  $$\Delta P_\text{burst} = -\gamma\left[\frac{\cos\theta_\text{top}+\cos\theta_\text{bottom}}{h} + \frac{2\cos\theta^*}{w}\right], \qquad \theta^* = \min(\theta_\text{sides}+\beta,\ 180°)$$

  Validation rejects a valve whose burst pressure is not positive (strongly
  wetting roof and floor defeat a planar expansion); `burstPressure`
  overrides the formula.

- When a node is wetted, every capillary channel at it reacts: a dry channel
  starts filling from it (or is `trapped` if its other end is already wet); a
  `pinnedOutlet` valve whose exit it is opens (a **trigger valve**,
  `triggered`); a channel whose meniscus was still advancing toward it is
  `trapped` — its gas can no longer escape (`airTrapped`).

Event times are interpolated inside the step. Steady solves use the initial
state, giving the instantaneous flow at that fill.

**Results.** `TransientResult.capillary` holds per-step `fill` (liquid
fraction), `status` and `fillEnd` for each channel, per-step `wet` for each
node it touches, and the time-ordered `events` log (`nodeWetted`, `pinned`,
`released`, `burst`, `triggered`, `airTrapped`). `SteadyResult.capillary` is
the same snapshot at one instant.

**Limitations.** Gas is incompressible and vented: a dead-end channel does not
fill, and a trapped bubble blocks its channel rather than compressing. Contact
angles are advancing and static (no hysteresis, no dynamic-angle correction).
Liquid wets one end of a channel at a time; isolated droplets, plugs, and
bubbles carried through the network are not tracked. Liquid inertia is
neglected.

## 4.4 Convection Correlations

The mass flux presented to a correlation follows the GFSSP convention in which
conductors attach to nodes:

$$G = \frac{\dot m_\text{node}}{A_\text{flow}}, \qquad \dot m_\text{node} = \frac12 \sum_\text{attached branches} \left|\dot m\right|$$

**Dittus–Boelter** (single-phase turbulent forced convection):

$$\mathrm{Nu} = 0.023\mathrm{Re}^{0.8}\mathrm{Pr}^{0.4}, \qquad h_c = \frac{\mathrm{Nu}k}{D}$$

The heating exponent 0.4 is used uniformly. Below $\mathrm{Re} = 2000$ the
laminar limit $\mathrm{Nu} = 3.66$ applies, and between $\mathrm{Re} = 2000$
and $4000$ the Nusselt number is blended linearly between the laminar and
turbulent values. (The convection transition band differs from the friction
band of section 4.3.1.)

**Miropolskii** (dispersed-flow film boiling):

$$\mathrm{Nu} = 0.023\left[\mathrm{Re}_g\left(x + \frac{\rho_g}{\rho_f}(1-x)\right)\right]^{0.8}\mathrm{Pr}_g^{0.4}Y, \qquad Y = 1 - 0.1\left(\frac{\rho_f}{\rho_g} - 1\right)^{0.4}(1-x)^{0.4}$$

with $h_c = \mathrm{Nu}k_g/D$, $\mathrm{Re}_g = GD/\mu_g$, and vapor properties
at saturation. Quality is clamped to $[0.01, 0.99]$ for stability at the dome
edges, and when a node is single-phase the model falls back to Dittus–Boelter on
that state — which is what makes it usable across a chilldown, where nodes pass
through the dome.

**Darr–Hartwig** implements the 2020 cryogenic flow-boiling set with a regime map
over film, nucleate, transition, and single-phase boiling and a rewet latch,
returning a secant effective coefficient. Its fitted envelope is liquid hydrogen
in vertical upward flow at 1 g; outside that envelope it is an extrapolation.

**TT-WF** is a research-status two-temperature / wetted-fraction chilldown
closure that reuses the Darr–Hartwig sub-correlations. It is transient-only and
**not validated**. See [`docs/fluid-front-transport.md`](fluid-front-transport.md).

**Custom** evaluates a user expression over the local flow state and is the only
correlation available on non-real fluids. In the property panel it is not a menu
entry; it is what the **Specified h** box stores when an equation is typed
instead of a number.

The coefficient is recomputed each outer iteration from the current node state
(in transients, optionally from the start-of-step fluid state, section 4.4.1)
and under-relaxed by a factor of 0.5 across outer loops, because an $h$ that
jumps between iterations destabilizes the coupled solve. The value published as
the `heatTransferCoeff` channel (and the `heatRate` derived from it) is
recomputed after the solve **without** that under-relaxation, so it can sit a
few percent above the coupling the Newton actually converged on. Solid
temperatures, node states, and branch flows remain consistent with the
converged coupling. The reconstructed coefficient is
$\dot Q_\text{series}/(A\Delta T_\text{solved})$ along a conduction path that
shares the same $\Delta T$, not the reported $h$. See
[`docs/solver-convergence.md`](solver-convergence.md) §4.

### 4.4.1 Closure Fluid State in Transients

In a transient step the outer coupling loop re-evaluates every correlation
$h$ from the step's own current iterate (`settings.closureFluidState:
"current"`, the default). When $h$ depends steeply on that iterate's fluid
state, the loop can feed back on itself. An example is a custom expression
with a dry-out taper such as `smoothstep(0.95, 1, quality)`: the node quality
sets $h$, $h$ sets the wall heat flux, and the heat flux moves the quality
across the taper. The iteration then swings between states instead of
settling, runs to the outer-iteration cap, and returns its lowest-residual
iterate.

With `closureFluidState: "lagged"` every convection correlation (named models
and custom expressions alike) reads its **fluid** inputs from the state at the
start of the step, the last accepted state:

- pressure and enthalpy, and everything derived from them: fluid temperature
  `Tf`, `quality`, phase, `rho`, `mu`, `k`, `cp`, `Pr` and the saturation
  properties a named model looks up;
- the branch flows, and with them the mass flux `G` and `Re`.

The **wall** temperature `Tw` stays the current iterate, so a regime switch
on wall superheat (film to nucleate boiling, a rewet latch) is still
implicit. Only the evaluation of $h$ changes. The conductor heat rate is
still $\dot Q = hA\,(T_\text{wall} - T_\text{fluid})$ with both temperatures
at the current iterate, exactly as in the default mode. For the Darr–Hartwig
and TT-WF models, which return a secant coefficient
$h = q(T_w, \text{fluid})/(T_w - T_f)$, the secant is formed with the
start-of-step fluid temperature and then applied to the current difference.
Within a step $h$ then depends only on the wall temperature, which removes
the feedback through the fluid state. The coefficient is still under-relaxed
between outer iterations and still frozen inside each inner Newton solve; no
derivative of $h$ enters the Jacobian in either mode.

The start-of-step state is the state the step's storage terms use: the
initial state for the first step, the start of each half step under adaptive
step doubling, and the same state for every retry of a step that does not
converge at first. The `heatTransferCoeff` and `heatRate` histories are
recorded with the same lagged fluid inputs. Steady solves ignore the setting.

The price is an $O(\Delta t)$ lag in the response of $h$ to the fluid state,
a first-order splitting error of the same order as the backward-Euler
time discretization, and it can be the larger of the two. On a 7 m LN₂
chilldown line (10 segments, a custom h with a dry-out taper) the
wall-temperature histories of the lagged run differ from the default mode by
0.53 K RMS at `dt` = 0.25 s and by 0.27 K at 0.125 s (largest 15 K and 7.2 K,
at the inlet wall as the quench front passes), while halving `dt` in the
default mode moves them by 0.09 K. Compare a lagged run at two step sizes
before relying on it. The setting is a modelling choice, not a convergence aid to switch on
by default: in the default mode a step that runs to the cap shows that the
closure feeds back on the iterate, and the lagged mode accepts the lag in
exchange for removing that feedback.

`settings.maxOuterIterations` (default 1000, a positive integer) caps the
outer coupling iterations of one step attempt. It is a safety net, not a
tuning knob: a step that reaches it returns its lowest-residual outer iterate
and is certified only if that iterate meets the convergence bar. Fixed-step
results report the outer iterations of every step in `stepOuterIterations`
(summed over the step's retry attempts, like `stepNewtonIterations`), and
every transient result reports in `outerCapSteps` how many steps (adaptive:
candidate solves) ran an attempt to the cap.

## 4.5 Transient Momentum and Trapped Gas

### 4.5.1 Fluid Inertia

Pipe branches may carry the unsteady inertia term:

$$\Delta P = \Delta P_\text{friction} + \frac{L}{A}\frac{d\dot m}{dt}$$

Enable it with `inertia: true` on a `pipe` component. Use it whenever mass flow
is expected to change appreciably within one time step — rapid valve closure,
pump trip, entrapped-air compression. For slow thermal transients over minutes or
hours, the quasi-steady default is sufficient and cheaper. This lumped term
captures bulk surge only; there is no distributed wave equation (section 1.7).

### 4.5.2 Trapped-Gas Cushion

An internal node may carry a `gasCushion` obeying

$$P V_g^{n} = \text{const}, \qquad V_g = V_\text{total} - V_w$$

where $V_\text{total}$ is the fixed node volume, $V_w$ the incompressible liquid
volume, and $n$ the polytropic index (typically $1.0 \le n \le 1.4$). The gas
volume is recovered from the solved node pressure each step, and the change in
liquid volume supplies the mass-storage term in the node balance.

Cushions are valid only for incompressible or expandable-liquid networks in
transient mode, which validation enforces. They model entrapped air at the end of
a run, liquid-filled accumulators, and cushion chambers.

![Cushion pressure rising under constant inflow, numerical solution overlaid on the analytical polytropic law](validation/figures/fluid-transient/fig07-cushion-compression.svg)

_Figure 4-1. Verification of the cushion formulation: quasi-static compression
under constant inflow against the analytical polytropic law. From
[`docs/validation/fluid-transient-report.md`](validation/fluid-transient-report.md)._

## 4.6 Solution Procedure

### 4.6.1 Steady State

1. **Unknowns** — pressure at every internal node and mass flow rate in every
   branch; real-fluid networks add nodal enthalpy.
2. **Residuals** — mass conservation at each internal node and the momentum
   relation for each branch, assembled into one coupled system.
3. **Jacobian** — by default **hybrid**. Where every contributing code path has
   a dual-number implementation — the analytic EOS models and components that
   support it (`pipe`, `orifice`, `resistance`, `valve`, `bend`,
   `areaChange`, `checkValve`, `dynamicCheckValve`, `rectChannel`,
   `capillaryChannel`) — derivatives are exact,
   computed by forward-mode dual numbers in a single residual evaluation per
   column. Note that `dynamicCheckValve`'s ODE state (`position`) is frozen for
   the whole Newton solve, so its `pressure_drop_dual` is exact with respect to
   $\dot m$ exactly like `valve`'s fixed-position case. Real-fluid networks
   are also analytic: cached $\partial(\rho,T)/\partial(P,h)$ partials are
   evaluated once per node per Jacobian build and chained through every column,
   so equation-of-state calls scale with the number of nodes rather than nodes × columns.
   Finite differences remain only where the residual is genuinely
   non-differentiable — `pump`, `regulator`, `reliefValve`,
   `orifice` (when $Y$ is active), `cavitatingVenturi`, and `heatedPipe` branch heat get
   per-entry patches — and the whole matrix falls back to finite differences for
   unsupported configurations: species transport, and real-fluid networks
   carrying a gas cushion. Setting `jacobian: 'fd'` forces the pure
   finite-difference path.
4. **Linear solve** — dense Gaussian elimination.
5. **Update** — $\mathbf{x}_{n+1} = \mathbf{x}_n + \omega\mathbf{J}^{-1}\mathbf{R}$.
6. **Zero-flow linearization** — for $|\dot m| < 10^{-7}$ the branch relation is
   linearized about the threshold to keep the Jacobian non-singular. Components
   that are already smooth at zero flow (`rectChannel`, `capillaryChannel`)
   are evaluated exactly instead.
7. **Convergence** — declared when the residual norm is below `tolerance`.
   The residual mixes mass rows [kg/s] with momentum rows [Pa], so when the
   largest warm-start flow $F$ is below $10^{-3}$ kg/s the mass-flow rows
   (nodal balances and imposed-flow branches) are weighted by
   $10^{-3}/F$ (at most $10^9$) in both the stopping test and the line-search
   merit, so mass imbalances are judged relative to the flows present. Without
   this, a microfluidic compliance transient met an absolute `tolerance` at its
   warm start and froze. At or above $10^{-3}$ kg/s the weight is 1 and nothing
   changes; if round-off keeps the weighted bar out of reach, the step is
   accepted on the unweighted norm after at most three further iterations.
8. **Globalization and PTC** — for real-fluid problems the default inner-loop
   strategy is a **trust-region dogleg** in scaled variable space, computing the
   Newton step, the Cauchy point, and their dogleg intersection, and accepting on
   the actual-to-predicted reduction ratio; the radius grows on good agreement
   and shrinks on poor, with at most two retries per iteration, falling back to
   backtracking line search if dogleg fails. Real-fluid steady solves add
   **pseudo-transient continuation**: the direct Newton step is tried first, and
   only if globalization rejects it does the solver take a strongly regularized
   pseudo-transient step, with switched-evolution relaxation growing the
   pseudo-time step as the residual falls so that exact Newton is recovered at
   convergence. Non-real-fluid problems use the direct step with line-search
   acceptance. `globalization: 'lineSearch'` forces the legacy path everywhere.

### 4.6.2 Transient — Fixed Step

Marching from $t = 0$ to `endTime` in uniform steps of `dt`, each step:

1. Applies boundary, ambient, valve, and flow-source schedules at the new time.
2. Solves a steady-like coupled Newton system with storage added to the mass
   residual,
   $$R_{\text{mass},i} = \sum \dot m + \frac{\left(\rho_i^{n+1} - \rho_i^{n}\right) V_i}{\Delta t},$$
   and internal-energy storage in the energy residual,
   $$\frac{(m^{n+1} c_v T^{n+1} - m^n c_v T^n)}{\Delta t} = \sum_{\text{in}} \dot{m} c_p T_{\text{upwind}} - \sum_{\text{out}} \dot{m} c_p T^{n+1} + \dot{Q}_{\text{in}}$$
   The $c_v$ on the storage side and $c_p$ on the flux side are the correct
   pairing, not an inconsistency: stored energy is internal energy while
   transported energy is enthalpy (section 4.1.3). For networks outside the
   coupled `[P, ṁ, h]` mode this row is resolved implicitly for $T^{n+1}$ by
   successive substitution once the mass-flow field has converged.
3. Runs logic rules and controllers on acceptance, then stores the converged
   state. A step is certified `converged` only when the row-floor-scaled
   residual of its best Newton iterate is below $10^{3}\,\text{tol}$ — the same
   bar for every fluid model (converged steps sit at $10^{-5}$–$10^{-4}$,
   stalled ones at $0.1$–$10$). Two further conditions withdraw certification
   regardless of the residual: a real-fluid property evaluation that fell
   through to the last-resort fabricated state, and a reaction sub-step whose
   stiff integration failed — a step built on either is not a solution of the
   equations. Every step is appended to the trajectory even
   if the Newton did not converge; those steps are flagged `converged: false`
   and the per-step residual series `stepResiduals` / `stepResidualsScaled`
   record the raw and scaled norm that was achieved; `stepNewtonIterations`
   records each step's inner Newton iterations (Jacobian evaluations) over
   all its outer iterations, and `stepOuterIterations` the outer coupling
   iterations themselves (section 4.4.1). Unlike adaptive stepping,
   fixed stepping never retries with a smaller $\Delta t$.

Fixed stepping allows at most 10,000,000 steps (`endTime / dt`). Validation
rejects a model that needs more, and a non-finite `endTime` or `dt`. Use
adaptive stepping (section 4.6.3) for longer runs.

### 4.6.3 Transient — Adaptive Step

Adaptive stepping uses step doubling for local error control. Each candidate step
takes one full backward-Euler step of size $\Delta t$ giving $y_1$, and two
half-steps giving $y_2$. The weighted RMS error runs over every dynamic state:
internal fluid-node pressures and temperatures (enthalpies for enthalpy-state
fluids), solid temperatures, the mass flow of branches with fluid inertia
(scaled by `absTolMdot`), and the integrated state of stateful components such
as a dynamic check valve's opening. Those components are advanced along both
candidate trajectories and rolled back when a candidate is rejected, so the
step is a transaction over the complete state. The norm is

$$\text{err} = \sqrt{\frac{1}{N}\sum\left(\frac{y_2 - y_1}{\text{absTol} + \text{relTol}|y_2|}\right)^{2}}$$

The step is accepted when $\text{err} \le 1$, and the next size is

$$\Delta t_\text{new} = \Delta t\cdot\text{clamp}\left(0.9\text{err}^{-1/2},0.2,5\right)$$

clamped to `[dtMin, dtMax]`. A rejected step is retried smaller; if `dtMin` is
reached the step is force-accepted and counted in `stats.dtAtMinCount`, which is
the record that the tolerance was not met. Event alignment truncates the
step so that every accepted step lands exactly on schedule breakpoints and on
`endTime`. Adaptive runs report `stats: { steps, rejectedSteps, minDt, maxDt, dtAtMinCount }`.

### 4.6.4 Convergence Diagnostics

Convergence is reported, never assumed. Each run records a bounded **solver
diary** built only from evidence that crossed the solver boundary — the throttled
progress stream and the final result — and classifies the outcome as converged,
not converged, stopped short, user-terminated, cancelled, or errored. Diaries
account explicitly for what was retained and what was dropped; a diary
synthesized from a bare final result is labeled `finalEvidenceOnly` rather than
inventing progress milestones. Stall warnings are phrased in progress _samples_,
not solver iterations, since that is what the evidence actually contains.

Known convergence behaviors, including coupled-residual certification and dome-edge
limit cycles in real-fluid problems, are catalogued in
[`docs/solver-convergence.md`](solver-convergence.md). Practical measures for a
difficult case, in the order worth trying: supply better initial pressures and
temperatures at internal nodes; reduce `relaxation`; increase `maxIterations`;
subdivide long branches; for a steady real-fluid case seed nodes near the state
you expect, including inside the dome if flashing is thermodynamically required;
and for a closed ideal-gas loop introduce a small leak (section 1.7).

Every steady result also reports its **energy closure** (`energyClosure`): the
net energy imbalance of the returned state over the internal fluid nodes
(`globalW`) and at the worst node (`worstNode`, `worstNodeW`), in watts and
relative to the network's energy throughput `scaleW` (the enthalpy rises of
the flows plus every heat rate). A converged result closes within `bound`
(1e-4); one that does not carries a warning, because it is not a steady
energy balance, for example a stagnant node fed heat it cannot reject
([`docs/solver-convergence.md`](solver-convergence.md) §3.4).

---

# 5. Program Structure

## 5.1 Modules

OpenFLUME is a Rust workspace. The solver is a library; the editor, the command
line and the Python package are front ends over it.

| Module             | Path                                  | Responsibility                                                                                          |
| ------------------ | ------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| Real-fluid backend | `crates/heos` (`openflume-heos`)      | Pure-Rust Helmholtz-energy equations of state and transport (CoolProp HEOS-compatible), fluid data embedded |
| Core               | `crates/core` (`openflume-core`)      | Schema, decoding, validation, EOS models, components, correlations, steady and transient solvers, user-code sandbox, variants |
| Text projection    | `crates/core/src/text`                | `.fn` text projection: serialize, parse, line mapping                                                   |
| Interface          | `crates/app` (`openflume-app`)        | Canvas, panels, run history, diary, solver runner; native desktop window and WebAssembly web build     |
| Solver runner      | `crates/app/src/state/solver_runner.rs` | Off-UI-thread solve execution: a worker thread natively, a Web Worker in the browser                  |
| Command line       | `crates/cli` (`openflume-cli`)        | `openflume solve`, `validate`, `convert`, `sweep`, `fluids`, `serve`; the library layer shared with Python |
| Python package     | `crates/python`, `python/`            | PyO3 extension `openflume._openflume` and the Python API                                                |
| Validation         | `crates/validation`, `validation/data` | Digitized experimental data, comparison metrics, and the report generators                              |

The core has no UI, CLI or Python dependency. Module boundaries, public versus
internal API, configuration lifecycle, and test tiers are described in
[`docs/architecture.md`](architecture.md).

## 5.2 Configuration Lifecycle

Every solve, whether from the interface, the command line, Python or a Rust
program, passes through the same pipeline:

```
untrusted input
  → decode_network_config          structural decode; version 2 only; unknown fields rejected
  → resolve_network_parameters     formula bindings resolved to numbers
  → validate_resolved_network      fluid, nodes, solids, species, settings,
                                   branches, conductors, logic, controllers,
                                   component library, closure parameters
  → solve_steady / solve_transient
```

There is no path that reaches a solver without decoding and validation.
Because the model is typed, structure that the types cannot represent (an
unknown field, a missing required field, a wrongly typed value, an unknown
component `type`) is a decode error that names the offending path, rather than
a validation message.

## 5.3 Solver Execution

A solve is a blocking call, so every front end runs it where blocking is
acceptable and keeps the same cancel and progress contract.

The desktop editor runs each solve on its own thread (64 MiB stack) and the UI
is woken on every event. Cancellation is cooperative: the solver checks a shared
cancel token once per Newton iteration and once per outer iteration or time step,
so a cancelled transient returns the partial trajectory computed so far, which
the interface labels as partial.

The web editor cannot suspend a solve either, so it runs the same solver
(compiled to WebAssembly) in a dedicated Web Worker. The page and the worker
exchange JSON messages (`NaN` crosses as `null` and reads back as `NaN`). The
solve loop cannot observe a posted cancel message mid-iteration without
`SharedArrayBuffer`, which the application avoids since it would require
cross-origin isolation headers, so cancellation terminates the worker and a fresh
one is created on the next run; the partial data is the last progress report the
page received. The worker is created lazily on the first run, so the first solve
of a page also pays the instantiation of the module.

Progress payloads are throttled to at most ten per second. A transient report
carries the trajectory so far, so the charts update live; `solve_transient`
emits every $\max(1, \lfloor \text{totalSteps}/200 \rfloor)$ steps by default.
The command line and the Python package call the solver directly; Ctrl-C trips
the same cancel token, and Python releases the GIL while a solve runs.

## 5.4 Real-Fluid Backend

When any fluid spec is `realFluid`, properties come from `openflume-heos`, a
pure-Rust implementation of CoolProp's Helmholtz-energy (HEOS) backend that
loads CoolProp's fluid data (embedded in the binary) and is verified against
reference tables generated from CoolProp (see the provenance section of
[`docs/architecture.md`](architecture.md)). There is no separate module to load
or initialise and nothing is fetched at run time, in the web build included.
Everything else — validation, all analytic EOS models, both solvers, and the
`.fn` format — is plain Rust with no external runtime. A real-fluid instance is
`Send + Sync`: its bounded caches are per instance and a pool of property states
serves concurrent flashes, so several threads can share one fluid.

Not every catalogue fluid has transport models. A real fluid without a
viscosity model runs frictionless (μ = 0). Without a conductivity model, its
convection correlations use k = 0, so h is not physical. The command line and
the readiness checklist show a warning for such a fluid (NitrousOxide, for
example). A network can declare `fluid.params.transport = "external"` and
supply its own transport through a custom convection expression; it then
needs imposed flows, because components that read viscosity are rejected
(the Shuttle radiator case of section 8.4 does this).

`fluid.params.backend` selects the property backend of a real fluid. The
only accepted value is `"heos"`, the `openflume-heos` Helmholtz-energy
equations of state, and it is also the default when `backend` is absent. Any
other value is a validation error.

## 5.5 Using the Core as a Library

From Python, `pip install openflume` provides the same core with no Rust
toolchain: the equivalent of the steady example below is
`openflume.load("network.fn").solve()` (see [Python package](python.md)). From a
shell, `openflume solve network.fn` does the same (see [Command line](cli.md)).
The rest of this section covers Rust.

The library is the `openflume-core` crate in `crates/core`. Depend on it from
this repository:

```toml
[dependencies]
openflume-core = { git = "https://github.com/OpenFLUME/OpenFLUME" } # or path = "…/OpenFLUME/crates/core"
serde_json = "1"
```

The snippets below are the files `crates/core/examples/library_steady.rs`,
`library_transient.rs` and `library_json_real_fluid.rs`, compiled by `cargo test`
(which builds every example) and run with
`cargo run --release -p openflume-core --example <name> -- <model.fn>`, so they
are checked rather than illustrative. The supported entry points are
`openflume_core::{text, config, validate, solver, transient, schema, variants}`;
the persisted types in `schema` serialize with camelCase field names (the
contract of §3), so `serde_json::to_string(&result)` gives the JSON the command
line prints.

Steady solve of a `.fn` file. `parse_text` runs syntax, structural decoding and
semantic validation; `config` is present only when there are no errors. A
`.json` model goes through `config::decode_and_validate_network` instead (third
example):

```rust
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::text::parse_text;
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::args()
        .nth(1)
        .expect("usage: library_steady MODEL.fn");
    let text = std::fs::read_to_string(&path).expect("model file is readable");

    // Syntax, structural decoding and semantic validation in one call.
    // `config` is `Some` only when `errors` is empty.
    let parsed = parse_text(&text);
    let Some(config) = parsed.config else {
        for e in &parsed.errors {
            match e.line {
                Some(line) => eprintln!("line {line}: {}", e.message),
                None => eprintln!("{}", e.message),
            }
        }
        return ExitCode::from(2);
    };

    let result = solve_steady(
        &config,
        SteadyOptions {
            on_progress: Some(Box::new(|p| {
                println!("iteration {}: residual = {:.3e}", p.iteration, p.residual)
            })),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");

    println!(
        "converged: {} in {} iterations",
        result.converged, result.iterations
    );
    for (id, b) in &result.branches {
        println!(
            "branch {id}: mdot = {:.6} kg/s, dP = {:.1} Pa",
            b.mdot, b.d_p
        );
    }
    if result.converged {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
```

Transient solve with progress and cooperative cancellation. `solve_transient`
returns a `TransientResult` whose `times` and per-node and per-branch vectors
hold one entry per recorded step; a cancelled run keeps the trajectory recorded
so far with `aborted: Some(true)`:

```rust
use openflume_core::solver::CancelToken;
use openflume_core::text::parse_text;
use openflume_core::transient::{TransientOptions, solve_transient};
use std::process::ExitCode;

fn main() -> ExitCode {
    let path = std::env::args()
        .nth(1)
        .expect("usage: library_transient MODEL.fn");
    let text = std::fs::read_to_string(&path).expect("model file is readable");
    let Some(config) = parse_text(&text).config else {
        eprintln!("{path} is not a valid model");
        return ExitCode::from(2);
    };

    let full = solve_transient(
        &config,
        TransientOptions {
            on_progress: Some(Box::new(|p| {
                println!("t = {:.3} / {} s (step {})", p.time, p.end_time, p.step)
            })),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");
    println!(
        "converged: {}, recorded steps: {}",
        full.converged,
        full.times.len()
    );
    if let Some(tank) = full.nodes.get("tank") {
        println!("tank pressure at the end: {:?} Pa", tank.pressure.last());
    }

    // Cooperative cancellation: the token is checked once per Newton iteration
    // and per time step. It can be tripped from any thread; here the progress
    // callback does it. The result keeps the trajectory recorded so far and is
    // flagged `aborted`, so a caller can tell a partial run from a finished one.
    let cancel = CancelToken::new();
    let trip = cancel.clone();
    let half = config.settings.end_time.unwrap_or(1.0) / 2.0;
    let partial = solve_transient(
        &config,
        TransientOptions {
            on_progress: Some(Box::new(move |p| {
                if p.time >= half {
                    trip.cancel();
                }
            })),
            cancel: Some(cancel),
            ..Default::default()
        },
    )
    .expect("the solver accepts a validated network");
    println!(
        "cancelled run: aborted = {:?}, last time = {:?} s",
        partial.aborted,
        partial.times.last()
    );

    if full.converged {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
```

A network built in code, with a real fluid. Real-fluid properties need no
initialisation step. `decode_and_validate_network` rejects unknown fields and
wrong types with a path (`Err`), and returns semantic problems as strings
(`errors`, empty means runnable):

```rust
use openflume_core::config::decode_and_validate_network;
use openflume_core::solver::{SteadyOptions, solve_steady};
use serde_json::json;

fn main() {
    let model = json!({
        "meta": { "version": 2, "name": "N2 orifice" },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "in",  "type": "boundary", "x": 0, "y": 0, "pressure": 1.0e6, "temperature": 300.0 },
            { "id": "out", "type": "boundary", "x": 200, "y": 0, "pressure": 0.8e6, "temperature": 300.0 }
        ],
        "branches": [
            { "id": "o", "from": "in", "to": "out",
              "component": { "type": "orifice", "area": 1.0e-4, "cd": 0.6 } }
        ]
    });

    // Rejects unknown fields and wrong types with a path (`Err`); semantic
    // problems come back as strings in `errors` (empty means runnable).
    let decoded = decode_and_validate_network(&model).expect("structurally valid");
    assert!(
        decoded.errors.is_empty(),
        "invalid network: {:?}",
        decoded.errors
    );

    let result = solve_steady(&decoded.config, SteadyOptions::default()).expect("solves");
    assert!(result.converged, "residual = {:e}", result.residual);
    println!("mdot = {:.5} kg/s", result.branches["o"].mdot);
    println!("density in = {:.3} kg/m3", result.nodes["in"].density);
}
```

Passing `should_abort` or `cancel` lets a caller stop a run early; the returned
result carries the partial trajectory with `aborted`. Always check
`result.converged` before using numbers — the solver returns its best state
either way, and it is the caller's job to notice. Solver failures that are not
"did not converge" (an invalid network, a user-code error) are `Err(SolverError)`.

## 5.6 User-Authored Components

Two extension routes require no code at all: `dpTable` for tabulated pressure
drop and `customResistance` for a constant or Reynolds-dependent loss
coefficient. Beyond those, a component may be authored as a [Rhai](https://rhai.rs)
script.

Local component files live under `library/components/` as `*.component.rhai`,
each a self-contained script with no imports or exports that declares a
`metadata` map and a `pressure_drop(args)` function (and optionally
`heat(args)`). The desktop application discovers them in its library directory
(`$LIBRARY_DIR`, the folder chosen in the library window, or
`library/components`), lists them under **Library components** in the
**Parts** panel, and lets branches reference them by name with declared
parameter defaults; the web build offers the four bundled components plus files
you import. **New component…** (beside that heading, or under **More canvas
tools**) opens an authoring form that
validates and previews the generated source and then creates the file; the
library never overwrites an existing one. Four worked templates ship in
[`library/`](../library/).

Alternatively, source may be embedded directly in the model under
`componentLibrary`, which keeps a model self-contained at the cost of carrying
executable code inside a data file. Loading a model with embedded code that does
not match a previously approved hash requires explicit consent.

**The sandbox.** Component scripts run in a restricted Rhai engine, not in a
general-purpose runtime: no file-system, network or module access (`import` and
`eval` are disabled), no clock or random source, `print` output discarded, and
every call is bounded (1,000,000 operations, call depth 32, strings of 4 KiB,
source of 256 KiB, and at most 10,000 fluid-property calls per script call, so
hoist repeated property calls out of loops). A script stops promptly when the
solve is cancelled. Rhai functions cannot see global variables, so a component
cannot keep state between calls. A component therefore cannot harm the machine,
but it decides the pressure drop it returns, so it still has to be reviewed like
any other model input; consent is by SHA-256 of the exact source. The complete
contract is in [`docs/usercode.md`](usercode.md) and the security statement in
[`SECURITY.md`](../SECURITY.md).

---

# 6. Graphical User Interface

This section describes the editor, which is one egui application that runs as a
native desktop program and in the browser. Where the text says "the browser" it
means the web build; the desktop build behaves the same unless noted. Its
behavior follows the specification the 0.4.1 web application established, with
these differences:

- **Parameter sweeps** (section 6.9) work as before in the **Sweep** tab, with linear
  ranges and option lists only (no log spacing, as in 0.4.1) and JSON export in
  addition to CSV. Sweeps from the command line ([`openflume sweep`](cli.md#sweep))
  and Python ([`openflume.sweep`](python.md#parallel-sweeps)) are also available,
  in parallel on all cores.
- **Charts** box-zoom with a primary-button drag and pan with Shift + drag;
  Ctrl + scroll zooms, and double-click or **Fit** returns to the full range. **PNG** chart export is not
  available (CSV and SVG are).
- **Formula fields** are a text edit with an autocomplete popup (Ctrl+Space,
  Tab or Enter accepts), a read-only chip strip and an `f(x)` browser window;
  there is no chip selection or chip-editing surface.
- **Units** are chosen per quantity in the preferences; there is no per-field
  unit select.
- **Cancel** is cooperative on the desktop (a cancelled transient keeps its
  partial trajectory) and terminates the worker in the browser (partial data is
  the last progress report).
- Some symbols the web application drew (`ṁ`, `✕`, `⧉`) are drawn as plain-text
  equivalents because egui's bundled fonts lack them.
- **Component library:** the desktop editor reads a directory of
  `*.component.rhai` files and needs no server; the web build offers the four
  bundled components plus files you import (section 5.6).

The screenshots in this manual predate the egui editor (they were captured from
the 0.4.1 web application) and will be replaced.

## 6.1 Workspace Tabs

Beneath the toolbar, a tab strip selects the workspace:

| Tab                 | Contents                                                                                                    |
| ------------------- | ----------------------------------------------------------------------------------------------------------- |
| **Model**           | The P&ID canvas — the default view                                                                          |
| _(subnetwork tabs)_ | One closable tab per opened group, showing only its members plus ghost ports for cross-boundary connections |
| **Setup**           | Everything global about the model: solver, physics, fluids, species, units, extensibility                   |
| **Sweep**           | Session-only parameter-sweep workspace (see section 6.9)                              |
| **Results**         | Channels explorer, result tables, run history, solver diary                                                 |

To the left, the **Project outline** lists the whole project — the active
variant's configuration and elements, plus every recorded run — and can be
hidden with `Ctrl`/`Cmd`+`\`. To the right, a docked **Properties** panel appears
whenever something is selected and gives its width back to the canvas
otherwise; drag its left edge to resize it. See §6.11 for the outline and
§6.12 for simulation variants.

## 6.2 Toolbar

The network name field doubles as the save-file name and shows a dot when there
are unsaved changes. **New**, **Save**, and **Load** handle `.fn` files;
**Undo** and **Redo** walk the history. **Load** opens any file the editor can
hold — including a half-finished model the solver would still reject (no
boundary node yet, a transient without volumes), whose remaining issues then
show in the health pill. Only files that are not a network at all, or whose
element references dangle, are refused. **Examples ▾** lists the fifteen shipped
models in four groups. **Units ▾** selects the display preset — **SI**, **Metric
engineering**, or **US customary** — and shows a disabled **Custom** entry when
preferences match no preset. **Commands** (or `Cmd`/`Ctrl`+`K`) opens the
command palette, which can run the model, place elements, switch views, and
jump to any element by id. The **Info** button opens the About box with the
version, licence and credits.

When a simulation variant other than **Base** is active, its name appears as a
pill beside the network name — so the variant you are editing stays visible
even with the project outline hidden.

**Run** starts a solve; while running the button becomes **Running…** with a
**Cancel** beside it, and live progress reads `Iter … · residual …` for steady
or `t = … s / … s · dt = … s` for transient.

A status pill to the right reports the current health of the model and the last
run. It follows the same rule as the canvas header's next-step pill (§6.3), so
the two always agree: while the model is not ready it names the next step
(**Add a part to start**, **Connect the nodes**, **Set the pressure and
temperature of …**, **Fix: …**) and a click does it; once the model is ready it
reads **Ready to solve**, **Solving…**, **Converged** or **Not converged** with
iteration count or step count, or **Cancelled**. A **stale** suffix means the
model has been edited since the displayed result was computed. **Run** on an
empty model opens the Parts panel and the pill reads **Nothing to solve yet**;
a run the pre-run checks refuse reads **Run blocked: …** with the first reason.

## 6.3 Canvas Tools

The canvas has no modes. A click selects, a drag on empty canvas draws a
selection box, a drag on an element moves it, and a drag from a node's port
connects. What you add comes from the **Parts** panel, and the view controls sit
in a small cluster at the bottom left.

**Canvas header.** A strip above the canvas carries the two settings every
model needs and says what to do next. **Fluid** is a chip naming the default
fluid; one click lists Water (incompressible), Air (ideal gas), Water,
expandable, Nitrogen (real fluid) and Propylene glycol 40 % (coolant), and
**More in Setup → Fluids…** opens the full fluid editor (section 6.6). **Mode**
switches between **Steady** and **Transient** (**Solver settings in Setup…**
for the time step and end time). Each change is one undo step. The **next-step
pill** beside them reads what stands between the model and a run, from the same
live validation as the toolbar's status pill: **Add a part to start** on an
empty canvas, **Connect the nodes: drag from a port**, **Add a boundary
condition**, **Set the pressure and temperature of B1**, or **Fix: …** with the
first validation message (and the number of others). Clicking it shows the Parts
panel, selects the element concerned or lists the issues. When validation finds
nothing it reads **Ready — Run**, and clicking it runs the model.

**Start card.** An empty canvas shows **Build a flow network**: **Open an
example** (every bundled example, by group), **Start from a template** (the
problem templates of **New**), and the three steps of drawing your own: drag a
Boundary from Parts onto the canvas, drag from its port into empty space, set
the boundary pressures and run. It goes away when the first element is placed.

**Parts panel.** The left dock has two tabs, **Parts** and **Outline**
(section 6.11). **Parts** opens for an empty model and **Outline** for a built
one; the choice is then kept for the session, and Ctrl/Cmd+\ hides the dock.
Parts are grouped as **Nodes** (Boundary, Volume node, Text note), **Pipes and
fittings**, **Valves and orifices**, **Pumps and turbomachinery**, **Thermal:
solids and conductors** (Solid node, Ambient, and the Conduction, Convection and
Radiation ties) and **Library components** (your local components, with **New
component…**, refresh and **Component library…** beside the heading). Each flow
section lists its common components and folds the advanced ones under
**+ N more**. **Search parts** (or `/`) filters every section at once by name
and by keyword: "valve" lists the valves, "elbow" finds Bend. A badge shows a
part's keyboard shortcut (section 6.13).

- **Nodes, solids, ambients and notes**: drag the part onto the canvas to place
  it at the pointer, or click it and then click the canvas. A clicked part
  follows the pointer until it is placed or Escape releases it.
- **Flow components and thermal ties**: click the part to arm it for
  click-then-click connecting (below); click it again, or press Escape, to
  release it. Dragging a flow part onto an existing branch changes that branch's
  type (a thermal tie retypes a conductor the same way).

**Navigating.** Two-finger scroll on a trackpad, or the mouse wheel, pans.
Space-drag and middle-drag also pan (so does right-drag). Pinch, or
Ctrl/Cmd + scroll, zooms about the pointer. **F** fits the model to the view.

**View cluster** (bottom left, icon-only, each with a tooltip): **Zoom out**,
the zoom level and **Zoom in** (hidden on a narrow canvas), **Fit to view**,
**3D view**, which projects the model onto its physical positions and adds the
**Iso** preset and the six side views in opposite pairs (**Front** / **Back**,
the −Y and +Y sides; **Top** / **Bottom**, +Z looking down and −Z looking up;
**Right** / **Left**, +X and −X), with drag to orbit (all the way under the
model, pitch −90° to +90°, yaw unlimited), right-drag to pan and an axis
triad that marks both ends of each axis (filled +X / +Y / +Z, ringed −X / −Y /
−Z, the end nearest you drawn on top), **Labels** (`Aa`, names and solved readouts on or off),
**Grid** (**G**, also in the command palette; remembered between sessions),
which shows or hides the background grid in 2D and the ground grid in 3D,
**View options**, which filters what is drawn (an eye per kind: fluid nodes,
thermal nodes, fluid branches, and conduction, convection or radiation ties,
each hidden or shown on its own; a hidden kind's name is dimmed) and is how
a large conjugate model becomes legible, **Global map**, an overview of the whole
network at the bottom right that is collapsed by default, and **More canvas
tools**, with **Text view** and **Table view** (section 6.10), **New
component…** and **Component library…**.

**Overlapping connections.** A branch or conductor is drawn as a straight
line unless that line would hide another one. Connections between the same
two nodes fan out into curves a fixed screen distance apart: with an odd
number, the middle one stays straight; with an even number, they sit evenly
on both sides. A connection that would run along another one, or pass
straight through a node it does not connect, curves around it. Each
connection keeps its side while you drag nodes, and one with nothing in its
way stays straight. The symbol, the label, the selection highlight and the
click target all follow the curve. A node's name sits under the node unless
one of the node's own connections leaves through it; then it moves above,
right or left of the node, to the first spot clear of connections and other
names. In the 3D view, only connections between
the same two nodes fan out; the others stay straight, because the camera
changes what lines up with what.

**Colour chips.** The right side of the canvas header picks the quantity
painted onto the diagram: **Pressure**, **Temperature**, **Mass flow** and
**ΔP**, plus **Quality** when the result is two-phase, and **More ▾** for every
other quantity a result can carry (the same channel registry that feeds the
plots and tables: **Density**, **Enthalpy**, **Internal energy**, **Entropy**,
**Specific heat**, **Viscosity**, **Thermal conductivity**, **Speed of sound**,
**Gas volume** and **Front fraction** for nodes; **Velocity**, **Volumetric
flow**, **Mass flux**, **Dynamic pressure**, **Reynolds** and **Mach** for
branches; **Heat rate**, **Heat flux**, **Heat transfer coeff** and **Wetted
fraction** for conductors) and **None**. Pressure and temperature colour the
nodes, mass flow and ΔP the branches; elements a quantity does not apply to are
muted. The legend sits inline beside the chips (minimum, the blue-to-red
colormap, maximum and unit). Its **⇔** toggle, or a click on the colormap,
opens the **colour range**: the quantity and unit (for example
**TEMPERATURE (K)**), one bar spanning the whole range of the values on the
diagram at the displayed time, with two knobs that set the minimum and
maximum of the colormap within it (drag them, or focus one and use the arrow
keys; they cannot cross), and below it the minimum, the midpoint and the
maximum, in your display units. Type a minimum or maximum to pin it exactly
(it may lie outside the data); a value that is not a number, or that would
put the minimum at or above the maximum, is rejected. Values outside the
pinned range are painted in the end colour (blue below, red above), and the
bar shows those parts in the end colours too. The pinned range belongs to
the quantity: it stays while you scrub through time and across runs for the
rest of the session, and the header readout turns blue while it is pinned.
**auto** (shown while a range is pinned) returns to the automatic range,
which follows the data at each time step. The legend always stays in the header, never
over the diagram: on a narrower canvas the gradient shortens, **More** shrinks
to **+**, the chips fold into one **Colour** picker, and when even that does not
fit beside Fluid and Mode the colour controls take a second header row.

**Run colours the network for you.** After a run the diagram is coloured by
pressure (by temperature when the result has no pressure variation, as in a
pure conduction model), and while you have not picked a chip the colour
follows the results dock's active view. Once you click a chip, that choice wins
for the rest of the session. Before a run, or when a result is stale, colours
show initial and boundary conditions; after a steady run they show the converged
field; after a transient run they follow the dock's time control.

![A conjugate model colored by temperature, with the colormap legend at top right](figures/user-manual/regen-cooling-canvas.png)

_Figure 6-1. A conjugate model coloured by temperature after a converged run,
with the colour chips and the inline legend on the right of the canvas
header._

## 6.4 Building a Circuit

**To place a node,** drag it from **Parts** onto the canvas, or click it in
**Parts** and then click the canvas; either way it lands at the pointer, snapped
to the grid. The keyboard shortcuts **B**, **N**, **S**, **A** and **T** place a
boundary, volume node, solid, ambient or note at the pointer (section 6.13).

**To create a branch or conductor,** drag from a node's port. Ports are the four
small circles around a node; they appear when the pointer comes within 24 px of
the node (and on the selected node), and a port grabs within 12 px. There is no
chooser:

- **Drop on another node** (or within 24 px of one) to join the two. Two fluid
  nodes get a branch of the **last-used component type**, a **Pipe** the first
  time. A fluid and a thermal node get a **Convection** tie, two thermal nodes a
  **Conduction** tie (the first tie the connection rules allow).
- **Drop on empty canvas** to add a new node there together with the
  connection, in one undo step: a volume node and a branch from a fluid node, a
  solid node and a conduction tie from a thermal node. A label beside the
  pointer says what releasing will create. Chaining drags from each new node's
  port draws a line of pipes. (In the 3D view a drop must land on a node.)
- **Escape** during the drag cancels it.

The new connection is selected and carries a **type chip** ("Pipe ▾") just above
its midpoint. One click on the chip lists the five most common types (Pipe,
Valve, Orifice, Pump, Check Valve) with a search field (type to filter all
types, Enter takes the first match) and **All N components…**; picking one
changes the type in place, keeping the endpoints, the label and the parameters
the two types share, as one undo step. The chosen type becomes the one the next
port drag creates. For a conductor the chip lists the tie kinds the two
endpoints allow. The chip fades out once you select something else. To change a
type later, click the connection and use the type button that leads the bar
above it (for example **Orifice ▾**), which opens the same list; or
right-click it and choose **Change type…**, double-click it, or use
**Component Type** in the property panel.

**Click, then click.** Arm a component (click it in **Parts**, or press **P**,
**V** or **O** for a pipe, valve or orifice), then click a source node and click
a target node; the connection is created immediately with the armed component's
defaults, and the tool stays armed for the next one. A hint banner at the bottom
of the canvas reads first _click a source node, then click a target node to
connect_ and then, once a source is taken, _now click the target node_, so the
pending endpoint is always visible. Clicking the armed source node a second time
releases it. A port drag while a tool is armed creates that tool's component.

While a tool is armed, the connection handles on **eligible** nodes only — not
every node — grow from 5 px to 7 px and take a gold outline (`--select`,
`#c99a43`), which is the same colour the interface uses for selection. Before a
source is picked, eligible means "can start this kind of connection"; after
one is picked, it means "is a legal partner for that source". Ineligible nodes
are left alone, so the highlight is a live map of where the connection may go.

**Escape** unwinds one level at a time, in order: an open type list, then a
member picker, then a context menu, then a part waiting to be placed, then the
pending source node, then the armed tool itself. Clicking empty canvas also
drops a pending source (and clears the selection) but leaves the tool armed.

Connection rules are enforced on creation, with a red banner explaining any
rejection: fluid branches join only fluid nodes; conduction and radiation
conductors join only thermal nodes; a convection conductor requires exactly one
fluid endpoint and one thermal endpoint. The banner does not auto-dismiss; the
next interaction clears it.

Dropping or clicking a connection onto a group container prompts with **Select
member node** when more than one member qualifies, and connects straight
through when exactly one does.

**To select,** click an element; the property panel shows it at once, and after
a converged run its solved values head the panel (section 6.5). A drag on empty
canvas draws a selection box around the nodes it touches. Shift-click toggles an
element in or out of the selection and Shift-drag adds a box to it; clicking
empty canvas clears it. A small bar just above the selection offers, for a
single connection, its type (**Pipe ▾**: change it in place), then
**Duplicate** (Ctrl/Cmd+D: one copy of the selection, offset beside it) and
**Delete**, and **More selection actions** holds **Repeat as chain…** (chain the
selected unit into N series instances — section 3.13), **Split…**
(divide a selected pipe or heated pipe into N equal series segments — section
3.13) and **Create subnetwork**. Right-clicking an element opens the same
actions, with **Change type…** first on a connection.

**Groups.** Select two or more nodes and create a subnetwork; a colored container
appears. Double-click the container — or use **Open Tab** in its property panel —
to open its tab and work on members in isolation, with ghost ports standing in
for cross-boundary connections, which are drawn dashed on the main canvas.
**Ungroup** returns members to the main canvas with positions preserved. Groups
never affect results.

**Notes.** Place the note tool and type. Double-click to edit in place — Escape
discards, Cmd/Ctrl+Enter commits. A note grows with its text until the corner
handle is dragged, which pins an explicit box that the text then scrolls inside;
clearing **Width** or **Height** in the panel returns to fitting the text. Notes
inside a subnetwork tab stay pinned there.

## 6.5 Property Panel

With nothing selected the panel reads _Select a node, branch, or group to edit
properties._ Otherwise it is titled for the selection — **Node**, **Solid Node**,
**Branch**, **Conductor**, **Subnetwork**, **Note**, or **N selected**.

**Results.** After a converged steady run, or a transient run with at least two
time steps, a **Results (N)** section opens at the top of the panel with every
solved value of the selection (for a multi-selection, of each element in it): a
node's pressure, temperature, density and the other node quantities, a branch's
mass flow, pressure drop, velocity, Reynolds number and so on, in your display
units. For a transient result the values are those at the results dock's time step.
A result computed before the model was last edited is marked **stale**.

**Fluid node.** **Label**, **Type** (Internal / Boundary), **Subnetwork**,
**Fluid** when named fluids exist, **Position (m)** as **X**/**Y**/**Z**, then
conditions: **Pressure**, **Temperature**, **Volume** for internal nodes,
**Trapped gas cushion** with **Initial Gas Volume** and **Polytropic Index
(1.0–1.4)**, and **Heat Input**. Boundary nodes add **Pressure Schedule** and
**Temperature Schedule** tables. Diagram **X**/**Y** are separate from physical
**Position (m)**.

Real-fluid nodes add a **State variable** selector of **Temperature** or
**Vapour quality**. The two are mutually exclusive (section 3.4), so choosing one
replaces the other's field and clears its value; quality is not offered for the
analytic fluid models, which have no saturation dome. When some convection
conductor opts into cryogenic front transport, boundary nodes also gain
**Cryogenic front inlet** on [0,1] — 1 marks a cryogenic inlet, blank or 0 a warm
boundary. When the network declares species, every node gains a **Composition**
group of one mass fraction per species with a running sum and a **Normalize to
1** action; partial entry is allowed, and the sum has to reach 1 to solve.

An internal node also exposes **Reacting junction (combustor)**. Enabling it
selects the CEA propellant pair and efficiency, the named ideal-gas product
fluid, and the oxidizer/fuel role of each inbound branch. Validation enforces
the `kineticEnergy` (and, in transient mode, positive-`volume`) restrictions
described in section 3.9.2.

**Solid node.** **Label**, **Type** (Solid / Ambient), **Subnetwork**,
**Position (m)**, **Temperature**, **Mass** and **cp** for solids, and **Heat
Input**. Ambient nodes add **Temperature Schedule**. The **cp** field exposes all
five specific-heat modes, showing the source and validity range inline for
catalogue materials.

**Branch.** **Label**, **From**, **To**, **Initial flow guess**, and **Component
Type** grouped as **Common**, **Advanced**, and **Custom**, followed by the
parameters for the chosen type (Appendix A). **From** and **To** are dropdowns,
not labels: selecting a different node retargets that endpoint in place, keeping
the branch's id, label, and component parameters. The list is organized by
subnetwork, so an endpoint can be moved **across a group boundary** — into a
group, out of one, or between two — without deleting and redrawing the branch.
Conductors expose the same retargeting on their own **From** and **To**, filtered
to endpoints legal for the conductor kind. **Initial flow guess** is the
Newton warm start `initialMdot`; left blank it reads _Auto (0.1 kg/s)_ and never
constrains the converged solution — with one exception: a transient pipe with
**Fluid inertia** enabled uses it as the actual ṁ at t = 0 in its
(L/A)·dṁ/dt term, so there it is an initial condition and should be set to the
real starting flow (0 for fluid at rest behind a closed valve).

Pipes carry a **Friction** selector of **Correlation (Swamee–Jain)** or
**Constant f**. The constant form is a separate mode rather than a bare number
because absent and zero mean different things: `frictionFactor: 0` is a
frictionless pipe, so an emptied field must not read as one. A **Tapered
outlet** checkbox reveals **Outlet Diameter** (`diameterOut`); friction uses the
mean diameter, and the hint says whether the endpoint areas are currently
feeding the acceleration and kinetic-energy terms. Heated pipes add a **Boiling
model** selector of **UA·ΔT only** or **Miropolskii film boiling**. Splitting a
pipe or heated pipe into segments is an action, not a property: select the
branch and choose **Split…** from the canvas selection-actions menu — length,
elevation change, and $UA$ are divided across the segments rather than
duplicated (section 3.13).

A `customResistance` branch edits its K(Re) curve in place, as a Reynolds/K
point grid beside a readout of the point count, the Reynolds span, and the K the
last solve interpolated. A constant K can be promoted with **Make K depend on
Reynolds** — seeded flat, so promotion changes the shape of the closure without
changing K — and a table collapsed back with **Replace with constant K**. Only
the table form needs **Diameter** (that is what makes Reynolds computable), so a
constant-K branch offers **+ Add diameter** instead.

**Conductor.** **Label**, **From**, **To**, and **Kind**, then kind-specific
parameters. Convection conductors expose a heat-transfer-model editor with
per-model inputs and suitability warnings.

**Subnetwork.** **Label**, position, member count, **Open Tab**, **Ungroup**.

**Note.** **Text**, **X**, **Y**, **Width**, **Height**, **Delete note**.

**Multi-selection** groups the selection by kind and bulk-edits shared numeric
fields, marking differing values **Mixed**. Labels, endpoints, schedules, gas
cushions, property specs, convection models, and physical positions are excluded
from bulk editing.

After a run, a results block reports the solved values for the selection —
every quantity the result carries for that element, as listed in section 6.8 —
tagged **stale** if the model has since changed.

Formula-capable fields carry the **f(x)** button described in
section 3.10.

## 6.6 Setup

The **Setup** tab holds everything global about the model — everything
that is not the network itself — in six sections: **Solver**, **Physics**,
**Fluids**, **Species**, **Units**, **Extensibility**. It always opens on
**Solver**, and leaving the tab returns it there, so the basics are one click
away and the advanced surfaces stay out of the way until you want them. Rows in
the project outline's **Setup** section open this tab directly on the
section they name.

These settings belong to the **active variant** (§6.12): editing them while a
variant is active records the change into that variant, exactly as editing an
element does.

Every section is laid out the same way: a row per setting with its label on
the left, the control on the right and a line of help under the control (on a
narrow window the label sits above the control). A setting the current
configuration ignores stays visible but disabled, with **No effect now:** and
the reason in place of its help, so you can find it and see what would bring
it into play. Settings most models never change sit in collapsed **Advanced**
groups whose header says **Defaults** (or **All published values**) or how many
of their settings you have changed; a group with a change opens by itself.

**Solver** opens with a one-line summary of the configuration (mode, stepping,
step count, globalization; tolerance, iterations, relaxation) and, when the
model calls for it, a **Suggested for this model** box: the advisor's
recommendations with their reasons and one **Apply suggestions** button (the
flux-term suggestions appear on Physics instead). **Mode and time** holds
**Mode** (Steady / Transient), **End time**, **Stepping** (**Fixed dt** or
**Adaptive**) and **Time step**, or for adaptive stepping **Initial dt**, **Min
dt**, **Max dt** and **Relative tolerance**; times use your time unit. In steady
mode these rows are dimmed under one note: steady solves have no time axis.
**Convergence** holds **Tolerance**, **Max iterations** and **Relaxation** (empty
means 1, full Newton steps; new models start at 0.9). Two Advanced groups
follow: **Error control** (adaptive only: **Safety factor** and the
**Pressure floor** and **Temperature floor** that scale each state's error as
abs + rel·|y|) and **Newton strategy**: **Steady solver** (pseudo-transient
continuation or direct Newton, steady mode only), **Globalization** (trust
region or line search), **Jacobian** (hybrid analytic/FD or finite difference)
and the experimental **Re-certify after coupling** (transient only). The
defaults suit every shipped example; reach for these only when a solve will not
converge.

**Physics** opens with the formulation the flags select, named in a summary
box, so the interaction between them is visible rather than inferred.
**Momentum and energy** holds **Momentum flux** (the convective-acceleration term
ΔP = (ṁ/A)²·(1/ρ_out − 1/ρ_in)) and **Kinetic energy** (branches transport
ṁ·(h + V²/2)); together they make the network quasi-1-D. **Transonic handling**
holds the **Flux scheme** (limited upwind or central), which has no effect until
momentum flux is on, and the **Second-law audit**, on by default, which applies
only to steady solves with momentum flux and the central scheme. The Advanced
**Closure calibration** group exposes the empirical constants of the
Dittus–Boelter, Miropolskii and Swamee–Jain correlations, each with its formula,
plus the `solidCpScale` material multiplier. Each field shows its published
value as a placeholder; clearing a field returns the network to the published
value rather than writing it in, and a changed field names the published value
beside it. Solver numerics are structurally unreachable from that surface (see
`crates/core/src/closure_params.rs`).

**Fluids** lists the default fluid first (nodes with no fluid assignment), then
each named fluid with its **Name** and a **Delete fluid** action; **Add fluid**
appends another isolated continuum. Every fluid offers the same editor: a
**Model** of **Incompressible**, **Ideal Gas**, **Expandable Liquid**, **Real
fluid (CoolProp)** or **Incompressible coolant (CoolProp INCOMP)**, then either a
preset (**Water**, **Air**, **Water Expandable**, its constants shown read-only
with their SI units) or **Custom**, which seeds the preset's constants into
editable fields. Real fluids replace the preset with a searchable 124-fluid
catalogue (favorites first, then search by name, alias or CAS; fluids without a
transport model are marked and offer **transport: external**) and the
**Property backend**; coolants with a searchable list and their concentration.

**Species** turns multi-species transport on and off. The **Roster** is one
table of species names and molecular weights, with a column for each optional
property you switch on (specific heat, formation enthalpy, viscosity: whole
columns, because the solver rejects a ragged set). **Reactions** lists the
Arrhenius reactions, each headed by its equation; stoichiometry is entered per
declared species, so a reaction can never name a species the roster does not
have. Renaming a species renames it in the reactions; removing one removes it
from them, and a reaction left with an empty side goes too. Removing the last
species removes the block, and node mass fractions that named a departed
species go with it. Species transport requires a single ideal-gas continuum;
the section says so when the network cannot support it.

**Units** selects the display preset and per-quantity units. **Extensibility**
holds the registers, logic-rules and controllers JSON editors; each is applied
as a whole, and JSON that does not parse or does not fit the schema is reported
and changes nothing.

![The Setup tab on its Solver section](figures/user-manual/configuration-view.png)

_Figure 6-2. The Setup tab on its Solver section: the section tabs across the
top, the summary of the solver configuration, a suggestion for this model, the
time rows dimmed because the model is steady, and the convergence settings with
their help, above the collapsed Newton strategy group._

## 6.7 Running a Model

Click **Run**. Validation runs first, and a model with issues will not solve —
the status pill shows the count and opens a list in which each issue selects the
offending element on the canvas. Progress appears in the toolbar. You stay on
the **Model** tab: the **results dock** opens under the canvas (unless you
collapsed it earlier in the session), and a transient's plot fills in live as
steps complete. **Cancel** terminates the run and keeps the partial trajectory,
labeled as partial.

## 6.8 Analysis (Results Dock and Results Tab)

### The results dock

Every Run opens the **results dock** under the canvas, at about a third of its
height on a tall window and at least tall enough for a readable chart on a
short one (the canvas keeps a usable height); drag its top edge to resize it. **▾** collapses it to a one-line strip
with the run's outcome and **Show results**, and the dock then stays collapsed
for every later run of the session until you expand it. **⤢** opens the
**Results** tab, which is the maximised dock. The header names the displayed
run with its outcome (and **stale** when the model changed after it), and
**⚠ N findings** when the result has something to report: readings of the
*solved result* (near-sonic flow, a dominant loss, reverse flow). Its tooltip
names each finding; a click lists them, and **Select** shows the element on
the diagram. The status bar's **issues** count is the *model*'s live check,
a different thing: findings belong to a run, issues to the model.

- **Steady runs** open on compact **Nodes** and **Branches** tables (plus
  **Solid Nodes** and **Conductors** when present): pressure, temperature,
  density (and quality) per node; mass flow, velocity, ΔP and Reynolds number
  per branch, in your display units, with Δ columns against a pinned baseline.
  Click a header to sort; click a row to select that element on the diagram.
  **Tables CSV** downloads them. **Profile** swaps the tables for the
  quantity along the main flow path (below). These two views are the steady
  happy path; a free-form plot is **⋯ → New custom view** on the profile.
- **Transient runs** open on a plot, with the **time control** in the header.

### One time control

A transient result has exactly one time: the **time control** in the dock
header (play / pause, step back, the slider, step forward, and
**t = … / end**). Play replays the whole run in about six seconds; **Space**
plays or pauses while the pointer is over the dock. The canvas colours and
labels, the property panel's values, the result tables at that step and the
plot's cursor all read the same time, so scrubbing one moves them all. On the
plot, click to move the cursor, drag the cursor line to scrub, or press
**←**/**→**/**Home**/**End** while the pointer is over the chart.

### Views

Instead of numbered plot tabs, results are read through **views**, one chip
each:

| View                   | What it draws                                                          |
| ---------------------- | ---------------------------------------------------------------------- |
| **Pressure**           | Node pressure against time (transient)                                 |
| **Temperature**        | Fluid and wall temperature against time (transient)                    |
| **Mass flow**          | Branch mass flow against time (transient)                              |
| **Quality**            | Vapour quality against time (only for a two-phase result)              |
| **Profile**            | Pressure, temperature, mass flow or quality (its chips) along the main flow path |
| **Custom**             | Any channels on any axis (**+ New view** creates one on a transient result, **⋯ → New custom view** on a steady one) |

The active custom view has one **⋯** with **Rename** (or double-click its
tab), **Duplicate** and **Close view**. A custom view with no series shows
one line and an **Add series** button that opens the channel picker; a steady
custom view starts on the main path's pressures.

A quantity view never opens empty. Its series are chosen by the
**default-series rule**; the **ⓘ** after the view chips shows the rule as
applied ("Auto: …") when you point at it:

1. Elements whose value does not change during the run are never series; a
   constant boundary (a fixed-pressure reservoir, an ambient sink) is a
   **boundary reference** instead (at most two): a thin dashed line labelled
   with its name and value at the right edge, drawn only when it lies inside
   the plotted series' range, so it never stretches the axis and is never a
   legend item. **⋯ → Boundary values** hides them.
2. **Anchors first**, at most three: storage nodes (internal nodes at least ten
   times the median internal-node volume: tanks, plenums, chambers) and
   boundaries whose value moves (a schedule or a controller). One anchor per
   place: an anchor named like an earlier one (ignoring a trailing
   parenthetical, so "Chamber" and "Chamber (reacting junction)" match) or at
   the same physical position is skipped for the next distinct one.
3. **Long chains are sampled**: when the flow path with the most stations
   holds eight or more candidates, five stations evenly spaced along it are
   plotted. For temperature, the walls tied to those stations are sampled, so
   the 20-segment chilldown shows walls 1, 6, 11, 15 and 20.
4. **Otherwise the largest ranges** over the run fill the view, up to six
   series in all.

A transient opens on **Pressure**, or on **Temperature** for a thermal
transient with walls whose temperatures swing more than its pressures (a
chilldown). Each view keeps its own series, so switching back and forth never
loses a choice. Removing or adding a series hands the view to you; **Reset to
auto** gives it back to the rule.

**The legend** is one row above the plot. It starts with the read-out time
(**t = 42 s**: the time cursor, or the sample under the pointer while you
hover the plot), then one item per series: its colour, its name and its value
there, in your display units and precision, so scrubbing reads every series
at once. Click an item to hide or show its line, **Alt**-click to show only
that series (Alt-click again for all), hover it to highlight the line and to
show its **×**, which removes the series. Items that do not fit go under
**+N more**. **Add series**, **Fit** (while zoomed) and **⋯** sit at the
right of the row.

**Plotting from the canvas.** Select an element on the diagram and the active
view previews its series as a white dashed line (white is never a series
colour), shown last in the legend as _Preview: …_ with **Keep**: Keep pins
it, and selecting something else simply moves the preview. **Add series**
opens the channel picker: a search box, an element-type filter, a quantity / element sort, whole
sets (every node pressure, every branch mass flow, …) and the full channel list
with each channel's value; a row adds or removes its channel, and **Clear**
empties the view.

### Custom views and x axes

A **Custom** view is a free-form plot: an **x axis** and a list of channels, as
every plot was before views. Plots carried over from an older session or file
open as Custom views, unchanged.

| Axis                   | What runs along the bottom                            |
| ---------------------- | ----------------------------------------------------- |
| **Time**               | The transient sample axis (transient results only)    |
| **Station along path** | Distance through the network along a chosen flow path |
| **Position X / Y / Z** | The element's physical coordinate in metres           |
| **Element order**      | Position in the model — the axis that always exists   |

On **Time**, a channel is a _series_: three node pressures draw three lines,
each tracing one element through the run. On every other axis, a channel is a
_point_: three node pressures draw one line across the network, grouped into a
line per quantity so pressure and temperature sit on their own scales.

Plotting node pressures against **Station along path** is the hydraulic grade
line — the **Profile** view does it for you, on the **main flow path**: the
one with the most throughput, then the most stations, walked downstream from
where mass enters. The path is named above the plot (**Path: LOX source →
Exhaust**) and becomes a selector when the solved flow offers more than one
route (one per outlet of a
tee, one per stream of a counterflow pair, or a closed loop). Flow direction is
not declared in the model: OpenFLUME orients the network by the solved
mass-flow signs and walks it downstream from wherever mass enters, so reverse
flow is drawn the right way round. Quantities that belong to a _span_ — a
branch's mass flow or pressure drop — are drawn as stairs on a spatial axis.
**Station** is a real distance when every component on the path carries a
length (or its endpoints carry physical positions), and a station index that
says so otherwise; an element with no coordinate on the chosen axis is left out
and named, never placed at zero.

### Working with a plot

The plot fills the dock, and on the Results tab the page down to its
collapsed sections. A time axis spans the run exactly; the grid has one line
per labelled tick, at 1-2-5 steps that never crowd at any width. The time
cursor is a thin accent line under the series with a handle at the top; drag
it (or click the plot) to scrub. The plot has no tool modes. **Drag** to zoom
into a box, **Shift + drag** to pan, **Ctrl/Cmd + scroll** or pinch to zoom;
**Fit** appears while zoomed, and a double-click does the same. Hovering
shows the nearest sample of every series with its value and unit, in a
tooltip and in the legend. Everything else is in the **⋯** menu:

- **Compare runs**: overlay up to four other recorded runs. Each overlaid run
  takes its own dash (dashed, dotted, short, long dashes) and keeps the colour
  of the channel it mirrors; a **Runs** key above the legend shows each run's
  line, and every series is named "element · run"; each is resolved against its
  own captured model and interpolated onto the plot's axis, so runs on
  different timesteps line up, and where an overlay has no data the line stops
  (nothing is extrapolated). A pinned baseline run (§6.12) is overlaid on every
  view the same way.
- **Export this view**: **Copy CSV**, **CSV** and **SVG** (dark or light) of
  the visible series, with the run's provenance; the SVG is the view on
  screen (its zoom, its log scale, the same ticks); **Channels CSV (this view)**
  and **Channels CSV (all)** write the channel tables with provenance. A
  transient channel export is a plottable table — time first, one column per
  channel, blank cells where a channel has no finite sample. (PNG export is not
  available in 0.5.0.)
- **Plot options**: log scale (for quantities that stay positive), sample
  markers, grid, boundary values, legend, show / hide all, line width and
  plot height.

### The Results tab

The **Results** tab is the maximised dock. **Its title is the run selector**:
it names the displayed run and switches between **Latest run** and each
historical run, with the outcome badge, the run's evidence (iterations or
accepted steps), any **partial** or baseline pill and the same time control.
Banners announce a failed run, a stale result — _Results are from an earlier
model state. Rerun before using these values for a design decision._ — or a
cancelled partial. Below the views and the plot: the **findings**
(deterministic readings of the result — the component that dominates the
pressure drop, branches running backwards, near-sonic or sonic flow, mass that
does not balance at a steady junction, solver advisories — each selecting the
element it is about), then the collapsible **Run details**, **Result tables**,
**Solver diary** and **Run history**.

## 6.9 Parameter Sweeps

> **Status in 0.5.0.** The Sweep tab behaves as described below. For larger
> studies, `openflume sweep model.fn --param 'branches[o].component.cd=0.55,0.60,0.65'`
> (see [Command line](cli.md#sweep)) and Python (`openflume.sweep`, see
> [Python package](python.md#parallel-sweeps)) run in parallel on all cores and
> take any number of parameters addressed by path into the model.

The **Sweep** tab explores one scalar parameter at a time and is deliberately
session-only: jobs are never written to the model file or to browser storage.

Under **Define a sweep**, pick a **Sweep target** from the grouped list of
settings, fluid node, solid node, branch, and conductor fields — with a filter
box for large models — then set **Start**, **End**, and **Variants** (1 to 25,
inclusive linear spacing). Values are entered in config-native SI units
regardless of display preset. **Run Sweep** creates and starts the job;
**Create** defines it without running; **New sweep** resets the form.

Variants solve strictly sequentially, one solve at a time, on the editor's solver runner. A failed variant is
recorded and the sweep continues. Each job solves a frozen, hashed snapshot of
the model, so later edits raise a staleness banner rather than silently changing
what is being compared, and a sweep never touches the model, the text buffer,
undo history, or autosave. Per-job controls include **Start**, **Cancel**,
**Rerun incomplete**, **Rerun all**, **Discard**, and **Export CSV**.

The variant table reports value, status, convergence, solve detail, diary event
count, peak absolute mass flow, pressure and temperature ranges, and duration.
**Promote** on a completed row creates a saved simulation variant named after
the swept value, with the swept field as its patch and the promoted run filed
under it — how a sweep finding becomes something that survives the session.

## 6.10 Model Text and Model Table

**Text view** opens **Model Text**, a full-workspace source editor over the same
lossless text projection used by `.fn` files. Keystrokes stay local until
**Apply** (Cmd/Ctrl+Enter), which commits valid text as exactly one undoable
history entry; invalid text is kept with line-level diagnostics in a **Text
problems** region and never reaches the model. Selection syncs with the diagram
in both directions.

![The Model Text dialog showing the lossless text projection of the spacecraft radiator panel model](figures/user-manual/model-text-view.png)

_Figure 6-3. Model Text over the spacecraft radiator panel example: the
same lossless text projection used by `.fn` files, with **Apply** and
**Revert** in the header and an up-to-date status pill._

**Table view** opens **Model Table**, a tabular listing of every element,
including a searchable **Notes** table, with a validation summary pill.

## 6.11 Project Outline

The **Outline** tab of the left dock (beside **Parts**, section 6.3) is a
searchable tree over the whole project. `Ctrl`/`Cmd`+`\` hides and shows the
dock; a filter box narrows every section at once.

At the top sits the **variant picker** (§6.12), which both switches the active
variant and labels everything below it as belonging to that variant. Beneath
it:

- **Setup** — Solver, Physics, Fluids (with one child row per named
  fluid), Species, Units and Extensibility, each annotated with its current
  value. Clicking a row opens the Setup tab on that section.
- **Element sections** — fluid nodes, branches, solid nodes, conductors,
  subnetworks and notes. Each row carries the same symbol the canvas draws:
  a circle for an internal node, a rounded square for a boundary, a diamond
  for a solid (dashed when ambient), and the component's P&ID glyph for
  branches and conductors. Clicking a row selects the element and brings it
  into view on the canvas.
- **Results** — every recorded run, newest first, tagged with the variant that
  produced it (§6.12).

Hovering any element row opens an instant summary card: what the element is,
its endpoints, the two or three parameters that define it, and — when a run is
displayed — its solved values.

A row that needs attention carries an icon at its right edge: an amber
triangle when a readiness check flags it, a red circle when a validation error
names the element. Healthy rows carry nothing — fine is the default state, so
the panel reads as a quiet list with the problems standing out of it. A
collapsed section shows the worst icon among its rows, so a problem is never
hidden by collapsing.

Elements can be **dragged into a different order** within their own section.
Ordering is presentation: it round-trips through the `.fn` file and is
undoable, but it never marks results stale, because listing the same network
in a different order does not change the network. Reordering is disabled while
the filter is active, since the visible rows are then not the full list.

## 6.12 Simulation Variants

A model file can carry named **variants** — alternative versions of the same
network, differing in solver settings, parameters, or topology. The file body
is the implicit **Base** variant; each additional variant is stored as a sparse
patch recording only what it changes, so edits to the base flow through to
every variant that does not override them.

The variant picker at the top of the outline switches between them and offers
**New variant from current**, plus rename, duplicate and delete on each row.
Creating a variant while another is active branches from that one.

While a variant is active, every edit is recorded into its patch and the base
network is left untouched — every edit except the model **name**, which
identifies the file rather than the network and always edits the base. Rows the variant overrides are marked **M**, with
the base value in their hover card, and the picker shows how many changes the
variant carries. Because the variant name also appears in the toolbar, the
variant you are editing is visible whether or not the outline is open.

Variants are saved inside the `.fn` file, so they travel with the model.

**Runs and comparison.** Each run is filed under the variant that was active
when it _started_ (switching variants while the solver is busy does not move
it) and shown in the outline's **Results** list with that variant's name. Click a run
to display it; click the star beside another run to pin it as the comparison
baseline, and that star stays gold for as long as the pin holds. The baseline
may come from a _different_ variant, which is how variants are compared: the
delta columns and the dashed chart overlay then show one variant against the
other.

Loading a different model clears the run list — results belong to the model
that produced them.

**Saving results.** Results are not stored in the `.fn` file — that file stays a
model description. They are mirrored into browser storage so an ordinary reload
keeps them — editing the model in between does not lose them; restored runs
whose model has since changed simply show as stale — and they are written to a
portable `<model>.runs.json` sidecar beside the model. **Save** in the toolbar writes both files whenever there are
runs to save, so one action captures the whole session; **Save** in the Results
section header writes the sidecar alone. Loading a `.runs.json` through **Load**
reattaches its runs to the open model. Saving always writes the whole file — the
base network and every variant — not only the variant currently on the canvas.

**Discarding results.** Click the **×** beside a run to discard that one, or
**Discard** in the Results section header to drop the whole list. Both ask for
confirmation first, naming what will go, because discarding is permanent: it is
not covered by Undo, and it clears the browser-storage copy too, so a reload
will not bring the runs back. Save the sidecar first if the results matter. The
model itself is never touched.

**Promoting a sweep point.** **Promote** in the Sweep workspace (§6.9) turns an
interesting sweep variant into a saved simulation variant named after the swept
value, with the swept field as its patch, and files the run under it.

## 6.13 Keyboard Shortcuts

| Shortcut           | Scope         | Action                                               |
| ------------------ | ------------- | ---------------------------------------------------- |
| Ctrl/Cmd+Z         | Global        | Undo                                                 |
| Ctrl/Cmd+Shift+Z   | Global        | Redo                                                 |
| Ctrl/Cmd+D         | Global        | Duplicate selection                                  |
| Ctrl/Cmd+K         | Global        | Open the command palette                             |
| Ctrl/Cmd+\         | Global        | Show or hide the left dock (Parts and Outline)       |
| Ctrl/Cmd+Enter     | Canvas        | Run                                                  |
| B / N / S / A / T  | Canvas        | Place a boundary, volume node, solid, ambient or note at the pointer |
| P / V / O          | Canvas        | Arm a pipe, valve or orifice for click-then-click connecting |
| /                  | Canvas        | Search the Parts panel                               |
| F                  | Canvas        | Fit the model to the view                            |
| Space + drag       | Canvas        | Pan                                                  |
| Ctrl/Cmd + scroll  | Canvas        | Zoom about the pointer (pinch zooms too)             |
| Ctrl/Cmd+G         | Canvas        | Create subnetwork from selection                     |
| Delete / Backspace | Canvas        | Delete selection                                     |
| Escape             | Canvas        | Unwind one level: type list, picker, part to place, pending source, armed tool; cancel a port drag |
| Escape             | Dialogs       | Close dialog                                         |
| Ctrl/Cmd+Enter     | Model Text    | Apply edits                                          |
| Arrow keys         | Focused chart | Step the chart cursor                                |

The canvas shortcuts act only while no text field has keyboard focus and no
dialog or the command palette is open, so typing a name or a value never places
a part. They are listed in the tooltips of the Parts panel and the view
cluster, and in the command palette beside the matching commands (**Place
boundary node**, **Add part…**, **Connect with a pipe**, **Fit the canvas to
the model** and so on).

Within a text field, Ctrl/Cmd+Z applies to that field rather than to model
history.

## 6.14 Validation Messages

Validation runs continuously, debounced, on every model change, and again before
any solve. Issues surface in four places: the toolbar status pill, whose popover
lists each issue and selects the offending element when clicked; the **Model
Table** summary pill; line-level diagnostics in **Model Text**; and transient red
banners on the canvas for rejected connection attempts. A solver failure that is
not a model defect (for example a user component that raises an error) is
reported as the run's error with the solver's message.

---

# 7. Example Problems

Fifteen models ship with the program, reachable from **Examples ▾**. They are
grouped by intent: _Verify-by-inspection_ cases whose answers can be checked by
hand, _Applications_ showing engineering use, _Benchmarks_ reproducing published
results, and _Extensibility_ cases exercising logic, registers, and controllers.

Loading an example replaces the current network, so save any work first. Every
example is a plain `NetworkConfig`, so the productive way to start a model of
your own is to load the nearest example and edit it.

## 7.1 Sanity: Orifice Hand-Calc

_Verify-by-inspection · steady · incompressible_

**Problem.** Water at constant density flows between two fixed-pressure
boundaries through a single orifice.

**Model.** Two boundary nodes, one `orifice` branch. The expected answer is
written on the canvas as a note.

**Check.** The solved mass flow must match $C_d A \sqrt{2\rho\Delta P} \approx
0.8485$ kg/s within 0.5 %. This is the smallest case that exercises the whole
chain — decode, validate, assemble, Newton solve, report — so it is the right
first thing to run after any change to an installation.

## 7.2 Three-Pipe Junction

_Applications · steady · incompressible water_

**Problem.** The classic split-flow problem: one inlet at 300 kPa feeds a
junction that discharges through two pipes to two lower-pressure outlets.

**Model.** Four fluid nodes — one inlet boundary, one internal junction, two
outlet boundaries — joined by three `pipe` branches of differing length and
diameter. Tolerance 1×10⁻⁹, 500 maximum iterations, relaxation 0.9.

**Check.** Inflow must equal the sum of the two outflows to solver tolerance, and
the junction pressure must lie between the inlet and outlet pressures. The
smaller-diameter leg must carry less flow. This is the case to modify first when
learning the program: change a diameter and watch the split move.

## 7.3 Tank Blowdown

_Applications · transient · ideal-gas air_

**Problem.** A 0.1 m³ tank of air, initially at 500 kPa and 300 K, vents to
atmosphere through an orifice over 5 s.

**Model.** One internal node with volume, one ambient boundary node, one orifice
branch. Fixed step of 0.01 s.

**Check.** Tank pressure decays monotonically toward 101 325 Pa. Tank temperature
must fall substantially below 300 K, because the internal-energy storage
formulation captures adiabatic expansion cooling — for an ideal gas,
$T \propto m^{\gamma-1}$. A model that holds the tank at 300 K throughout has
lost the flow-work term. Discharged mass agrees with a Runge–Kutta reference to
0.5 %.

![Tank pressure during adiabatic choked blowdown, numerical solution against the Runge–Kutta reference](validation/figures/tank/fig03-blowdown-pressure.svg)

![Tank temperature during adiabatic choked blowdown, numerical solution against the Runge–Kutta reference](validation/figures/tank/fig04-blowdown-temperature.svg)

_Figure 7-1 (top) and 7-2 (bottom). The adiabatic choked-blowdown verification
case from
[`docs/validation/tank-transient-report.md`](validation/tank-transient-report.md):
tank pressure and temperature against the Runge–Kutta reference. The
temperature trace is the signature of the internal-energy formulation — an
isothermal model would be a horizontal line._

## 7.4 Water Distribution Network

_Applications · steady · incompressible water_

**Problem.** A pumped distribution tree serves three demand legs at different
elevations.

**Model.** Eleven fluid nodes and twelve branches combining a `pump`, pipes, and
elevation changes.

**Check.** The pump operates at the intersection of its curve and the system
resistance, total delivered flow equals the sum of the legs, and the highest leg
sees the lowest pressure. Raising one leg's elevation must reduce its flow. This
example is the natural place to see how `elevationChange` sign conventions work
in practice.

## 7.5 Heated Pipe with Radiating Wall

_Applications · steady · incompressible water, conjugate_

**Problem.** Water flows through a pipe whose wall is resolved as solid thermal
mass. Each of two wall segments carries a 5 kW heat source, convects to the
water inside it, conducts axially to the other segment, and radiates to a
300 K ambient.

**Model.** Four fluid nodes (two boundaries, two internal), two solid wall
nodes and one ambient node, three branches (two pipes and an outlet orifice),
and five conductors spanning all three mechanisms: two convection, one
conduction, and two radiation.

**Check.** The global energy balance closes: the 10 kW of wall heat leaves as
about 9.2 kW convected into the water and about 0.8 kW radiated to ambient.
The water warms along the flow (300 K to about 302.6 K), so the downstream
wall runs slightly hotter than the upstream one (about 400.0 K against
399.4 K) and a small conduction flow, about 15 W, passes from Wall 2 back to
Wall 1. This is the smallest model that exercises conduction, convection, and
radiation together, and it is the recommended template for a first conjugate
model.

## 7.6 Spacecraft Radiator Panel (Ammonia Loop Heat Pipe)

_Applications · steady · real-fluid ammonia, conjugate_

**Problem.** An ammonia loop heat pipe rejects 350 W of avionics heat through a
four-pass flat radiator panel to deep space.

**Model.** Twenty fluid nodes (the compensation chamber as a saturated-liquid
boundary at 306 K, nineteen internal), twenty-three solid nodes (twenty-two
walls and fins plus the deep-space sink), twenty branches, and sixty
conductors (thirteen convection, twenty-six conduction, twenty-one
radiation). The wicked evaporator is a `flowSource` that passes the liquid the
heat load can boil, ṁ = 1.02·Q/h_fg ≈ 0.315 g/s, rather than a pump curve: a
loop heat pipe's circulation is evaporation-limited, and the wick then raises
whatever capillary head the loop needs (about 68 Pa here). The face sheet
carries genuine two-dimensional in-plane conduction, and the panel is laid
out in the x–y plane so the 3-D view is meaningful.

**Check.** The panel radiates about 360 W at steady state: the 350 W boiled in
the evaporator plus about 10 W that the compensation-chamber boundary adds by
re-saturating the subcooled returning liquid. The vapor leaves the evaporator
at quality about 0.98, condenses at a nearly constant 306 K along the first
passes, and the last strip subcools the liquid by about 6.6 K. The
two-dimensional conduction network spreads heat between passes, so face-sheet
temperature varies in both directions — visible immediately with the **Temperature**
colour chip. This example also demonstrates using **View options**
to hide the sixty conductors while working on the flow path.

## 7.7 LOX/RP-1 Thruster (Combustor)

_Applications · steady · mixed EOS, reacting junction, compressible duct, conjugate_

**Problem.** A small regeneratively cooled LOX/RP-1 thruster: oxidizer and fuel
feeds meet at a chamber, burn, and expand through a choked converging–diverging
nozzle. Chamber pressure, mixture ratio, and product-gas properties are
_solved_, not prescribed.

**Model.** Three circuits couple at a reacting junction (`config.junctions`;
see [`combustion.md`](combustion.md)):

- **LOX feed** — tank → injector orifice → chamber;
- **RP-1 feed** — tank → 42-station counterflow regenerative jacket → injector
  orifice → chamber;
- **hot gas** — chamber → 42-station choked CD nozzle → exhaust, with
  `momentumFlux` and `kineticEnergy` on. The `exhaust` boundary is authored
  at the matched-expansion pressure, not an ambient pressure: a boundary node
  imposes a static pressure, and at a supersonic outlet any other value
  back-propagates into the last interior station.

The chamber energy row is the CEA closure $h = \eta\cdot h(T_0(P_c, O/F))$
with $\eta = 0.9409$. Every gas station carries a three-layer wall stack
(inner liner, fins, outer shell) with film coefficients into its own RP-1
coolant node. Product-gas $R$, $\gamma$, $\mu$, and $c_p$ refresh from the
same CEA lookup between outer Picard iterations.

**Check.** After **Run**, the chamber closes on $T = \eta\cdot T_0$ exactly.
Injector mass flows match the orifice closed form against the solved chamber
pressure. The nozzle chokes and the profile is monotone through the throat
(the default limited-upwind faces, section 4.1.2). The three-layer wall
stack matches the series–parallel resistance network. Full numbers and
figures are in [`docs/validation/combustion-report.md`](validation/combustion-report.md).
The formula-coupled twin (same feed/nozzle/jacket plumbing, but the chamber
is an ordinary node fed by an imposed total mass flow instead of a
reacting junction, and the coupling closes through an outer iteration
instead of the monolithic Newton system) lands within about 1–2% on $P_c$
and the feed flows even when given the identical CEA-matched gas
properties — the residual isolates the coupling architecture and
discretization, not a mismatched gas assumption. See
[`docs/validation/combustion-report.md`](validation/combustion-report.md)
for current numbers.

**Scope.** Requires `kineticEnergy`; frozen composition downstream of
the chamber; standard-state reactant injection. The nozzle is perfectly
expanded by construction — there is no shock capture (section 1.7). This
example runs in steady mode; section 7.8 runs the same reacting junction
transiently.

## 7.8 LOX/RP-1 Thruster (Transient Startup)

_Applications · transient · mixed EOS, reacting junction, compressible duct_

**Problem.** The same thruster as section 7.7, started up: LOX and RP-1 feed
pressure ramps from 100 psi to 1000 psi over the first second and holds there
for a second more (2 s total), while chamber pressure, mixture ratio, and
product-gas properties evolve as the reacting junction fills.

**Model.** Reuses the geometry and thermal model of section 7.7's
`config.junctions` chamber, feed lines, and 42-station regenerative jacket,
with two changes: every fluid node (gas-path and coolant) is given a
`volume` so its mass balance can integrate $d(\rho V)/dt$, and the LOX/RP-1
tank nodes carry a `pressureSchedule` ramp instead of a fixed pressure. The
`exhaust` boundary is fixed at 30 kPa (a plausible high-altitude ambient)
rather than sea-level, because at the low end of the ramp a sea-level
boundary over-expands the nozzle enough to back-propagate an unphysical
recompression kink into the last interior station; 30 kPa keeps the profile
monotone at both ends of the ramp. `settings.tolerance` is relaxed to
`1e-7` from the steady example's `1e-8`, because the extra mass-storage row
raises the raw residual's noise floor enough that the tighter bar is
reachable only by grinding many extra inner-Newton iterations for no
accuracy gain (outer-loop convergence is certified separately). See
[`combustion.md`](combustion.md#transient-reacting-junctions) for the full
rationale.

**Check.** Chamber pressure rises monotonically during the ramp, lagging the
feed-pressure schedule (the mass row's fill dynamic), then settles to a
near-constant value during the hold (spread &lt;0.01%). At every instant the
chamber's temperature-vs-$P_c$ relationship still sits on the same steady CEA
curve the energy closure enforces in section 7.7 — the energy row itself
carries no storage term. The final held state matches a steady solve at the
fully-ramped feed pressure to within 2% on $P_c$, $T_0$, and O/F. Full
numbers and a figure of the pressure ramp are in
[`docs/validation/combustion-report.md`](validation/combustion-report.md).
The property panel's junction summary (Pc, O/F, mass flows, product-gas
state) is indexed by the results timeline for this example, the same way it
is scalar for section 7.7's steady run.

**Scope.** Same as section 7.7, plus: transient reacting junctions require a
positive `volume` on the chamber node; the exhaust boundary is a fixed
pressure chosen for this ramp's range rather than a matched-expansion value.

## 7.9 Water-Water Counterflow Heat Exchanger

_Benchmarks · steady · incompressible water, conjugate_

**Problem.** The counterflow heat exchanger of Example 5 in the GFSSP version 5
manual.

**Model.** Twenty-eight fluid nodes, twelve solid nodes, twenty-six branches, and
twenty-four conductors, discretized at twelve passes.

**Check.** Published outlet temperatures are reproduced to 0.44 K on the hot side
and 0.19 K on the cold side, with duty near 25.6 kW. This is the program's
primary conjugate-heat-transfer benchmark against an independent code.

![Axial temperature profiles of both streams and the wall in a segmented counterflow heat exchanger](validation/figures/thermal/fig07-hx-profiles.svg)

_Figure 7-3. Axial temperature profiles from the thermal validation suite's
counterflow heat-exchanger case, which mirrors the architecture of this
example: per-segment wall solid nodes convecting to both streams. From
[`docs/validation/thermal-network-report.md`](validation/thermal-network-report.md)._

## 7.10 Entrapped-Air Line

_Benchmarks · transient · incompressible water with gas cushion_

**Problem.** The entrapped-air problem of Lee & Martin, reproduced as Figure 10
of the GFSSP manual: a water line closed by a pocket of trapped air oscillates
after a valve operation.

**Model.** Twelve fluid nodes and eleven branches, with fluid inertia enabled on
every pipe segment and a polytropic gas cushion on the downstream node.

**Check.** The first pressure peak is near 1.90 MPa, the oscillation period falls
between 0.55 and 0.65 s, successive peaks decay, and the late-time mean
approaches the reservoir pressure. The trace agrees with an independent
fourth-order Runge–Kutta rigid-column reference to 8 % at a refined time step.
This case is the joint test of `inertia` and `gasCushion`; disabling either one
destroys the oscillation, which makes it a good demonstration of what those
options actually do.

## 7.11 Cryogenic Line Cooldown

_Benchmarks · transient · real-fluid hydrogen, conjugate_

**Problem.** The C&R Technologies validation case drawn from NBS Report 9264,
Figure 2 (Brennan et al., 1966): saturated liquid hydrogen at 75 psia is admitted
to a 61 m copper line of 15.9 mm inside diameter, initially at 300 K, venting to
0.82 atm.

**Model.** Twenty axial segments — twenty-two fluid nodes, twenty solid nodes,
twenty-one branches, and twenty convection conductors. Each segment carries a
copper wall thermal mass with temperature-dependent NIST OFHC-copper specific
heat and Miropolskii film-boiling convection. Fixed 1 s step.

**Check.** Walls chill sequentially from inlet to outlet — segment 1 well before
segment 20 — and the first segment ends below 50 K. The NBS 9264 validation of
section 8.4 compares chilldown times at the instrumented station with the
experiment and with GFSSP's predictions using a separate, coarser two-phase
line model (`buildChilldownTwoPhase`), not this example.

This is the most demanding shipped example: real-fluid two-phase flow, a moving
front, temperature-dependent solid properties, and film boiling at once. It is
also the clearest illustration of why axial discretization matters — a coarse
version cannot resolve the front at all.

## 7.12 Extension: Cryo Tank Vent Control

_Extensibility · transient · real-fluid nitrogen_

**Problem.** A pressurized liquid-nitrogen ullage at about 3.2 bar takes a 400 W
parasitic heat leak. A vent valve must hold pressure inside a band.

**Model.** Two fluid nodes and one branch, with logic rules opening and closing
the vent on a 5 psi hysteresis band between `P_high` and `P_low`, while registers
track `ventOpen`, peak pressure, and a vent-event count.

**Check.** Pressure cycles within the band, the valve state toggles at the
thresholds, and the final register values report the peak pressure and number of
vent events. This is the reference example for registers, logic rules, and
hysteresis — the smallest complete demonstration of control without writing
component code.

## 7.13 LH₂ Tank No-Vent Fill

_Extensibility · transient · real-fluid parahydrogen, conjugate_

**Problem.** SINDA/FLUINT Sample Problem F, model `TVS`: a half-full, saturated
42-inch liquid-hydrogen tank is filled from a colder 60 psia source while a
thermodynamic vent system continuously bleeds liquid.

**Model.** Four fluid nodes, thirty-eight solid nodes, three branches, and
sixty-nine conductors. FLUINT's _twinned tanks_ and _moveable ties_ have no
schema equivalent here, so both are **emulated** from registers, logic rules, and
register controllers: the liquid and vapor control volumes are boundary nodes
whose pressure and temperature are integrated in logic and imposed each step,
with densities and enthalpies read back from CoolProp parahydrogen, and nine wall
ties reattach between the twins as the liquid level moves. The ullage is free to
superheat, and a condensing film on each subcooled dry wall segment sets the
condensation rate.

**Check.** At 15 minutes the model reproduces the reference deck within about
2 %: fill fraction 73.3 % against 73.9, pressure 59.52 psia against 59.72, vapor
temperature 47.8 R against 47.4, liquid temperature 38.9 R against 38.1, and
thermodynamic-vent flow 0.0512 lbm/hr against 0.0522
(`crates/core/tests/lh2_storage_tank.rs` prints and gates these).

**Caveat.** The vapor-cooled shield and internal heat exchanger are carried as
solid thermal mass but are not resolved as flow paths — their ducts run at
NTU ≈ 29 per node, beyond what the segregated solid-fluid coupling can solve. The
note on the example's canvas (`examples/lh2-tank-no-vent-fill.fn`) records the
accounting: both are worth about 1 % of the fill energy budget over 900 s, and the
thermodynamic vent is retained as a sized orifice. Read it before treating this
example as a template.

## 7.14 Capillary Circuit (Stop + Trigger Valve)

_Applications · transient · incompressible water, capillary channels_

**Problem.** A capillary-driven ("capillaric") circuit with no pump: a sample
wicks from a loaded inlet into a short channel A and a longer delay channel B
that rejoin at a junction J, then through an outlet channel into a capillary
pump that vents to atmosphere.

**Model.** Five nodes and five `capillaryChannel` branches (§4.3.19), all
100 µm × 50 µm except the pump. Channel A has 80° walls and a stop valve where
it opens into J; B has 30° walls and twice A's length. The pump is a 1 mm-wide
region represented by a 4 kPa `capillaryPressure` override. Only `inlet` is
`initiallyWet`.

**Check.** The event log shows A's meniscus pinning at J (its Cho burst
pressure is about 0.9 kPa and nothing supplies it), B wetting J about 45 ms
later, and A being `triggered` at that same instant without bursting. The
merged liquid then wets the pump inlet and the pump keeps wicking. All four
circuit channels end `full`, with no `airTrapped` event.

**Caveat.** At the very start A briefly pins at its own entrance: B's faster
front pushes air into J, and that gas back-pressure exceeds A's weak capillary
pull for one step. This is real behaviour of a vented gas network, not an
artefact.

## 7.15 Glycol Coolant Loop

_Applications · steady · `incompCoolant` (INCOMP::MPG[0.4])_

**Problem.** A pumped single-phase loop of 40 % (mass) propylene glycol–water,
which freezes at 252.6 K, cools a 5 kW cold plate and rejects the heat through
a radiator to a 290 K sink.

**Model.** An expansion-tank boundary (150 kPa, 300 K) 0.5 m above the pump
suction, a `pump` (40 kPa shut-off, 0.9 L/s free delivery), 19 mm drawn tubing
(roughness 1.5 µm, 9.5 m in all), a cold-plate node fed by a solid with a 5 kW
`heatInput` through h·A = 3000 W/(m²·K) × 0.15 m², and a `heatedPipe` radiator
with UA = 400 W/K against a 290 K wall. The fluid is §3.9's `incompCoolant`
model; ρ, cp and μ are the CoolProp fits at each node's (P, T).

**Check.** `crates/core/tests/incomp_coolant_network.rs` asserts, from the
INCOMP library directly: one loop flow (0.540 kg/s) and a stagnant tank line;
ṁ·Δh = 5 kW on the cold plate and −5 kW on the radiator to 1e-5; ṁ·cp·ΔT
(2.48 K rise, cp at the mean temperature) within 0.2 % of 5 kW; the radiator's
ε-NTU duty within 0.2 %; supply and return ΔP (8.38 kPa each, Re ≈ 11,400)
against Darcy–Weisbach with Swamee–Jain and the fitted viscosity to 1e-7; and
the tank-to-suction hydrostatic head ρ̄·g·0.5 m to 1e-7.

## 7.16 Additional Configurations

Further networks are kept as test fixtures and golden configurations
(`crates/core/tests/golden/builders/*.fn`, `crates/core/tests/fixtures/`) and are
deliberately kept out of the menu, because they exist to be asserted on rather
than explored: additional
hand-checkable sanity cases (hydrostatic column, 50/50 flow split, equal-temperature
mixing, tank equalization, conduction ladder with lumped cooldown), a pump-startup
transient, a passive gas-cooled reactor loop, further GFSSP benchmark cases,
single-phase and two-phase chilldown builders, and a nitrous-oxide cavitating
venturi in steady and transient form. They are consumed by the validation suites
in section 8 and by the research examples under [`crates/validation/examples/`](../crates/validation/examples/).

---

# 8. Verification and Validation

## 8.1 Approach

Verification here means three distinct things, and the distinction matters when
citing a result. **Analytic verification** compares against a closed-form
solution — the program should reproduce it to near machine precision, and any
error is a code defect. **Code-to-code benchmarking** compares against another
established program's published output; agreement supports the implementation but
inherits the other code's assumptions. **Validation against experiment** compares
against measured data; disagreement may be the model, the closure correlation, the
discretization, or the experiment.

Cases in the following sections are labeled accordingly. Where a correlation is
research-status or unvalidated, this manual says so rather than reporting an
agreement figure.

## 8.2 Analytic Verification

| Case                                    | Reference                                                                                                                                                                                                                                                                                                                    | Tolerance                                                                                                                                                                                                                                                                                                     |
| --------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Hydrostatic column                      | $P = P_\text{top} + \rho g h$                                                                                                                                                                                                                                                                                                | 10 Pa; zero flow                                                                                                                                                                                                                                                                                              |
| 50/50 flow split                        | Half the source rate in each leg                                                                                                                                                                                                                                                                                             | 0.001 kg/s                                                                                                                                                                                                                                                                                                    |
| Orifice hand-calc                       | $C_d A\sqrt{2\rho\Delta P}$                                                                                                                                                                                                                                                                                                  | 0.5 %                                                                                                                                                                                                                                                                                                         |
| Equal-temperature mixing                | Flow-weighted mean temperature                                                                                                                                                                                                                                                                                               | 0.05 K                                                                                                                                                                                                                                                                                                        |
| Tank equalization                       | Volume-weighted mean pressure; mass conservation                                                                                                                                                                                                                                                                             | 300 Pa; 0.1 % mass                                                                                                                                                                                                                                                                                            |
| Conduction ladder and lumped cooldown   | Linear profile; $\exp(-t/\tau)$                                                                                                                                                                                                                                                                                              | 0.01 K; $\tau$ within 1 %                                                                                                                                                                                                                                                                                     |
| Multi-loop water network                | Independent nodal Newton solution                                                                                                                                                                                                                                                                                            | 0.5 % on branch flows                                                                                                                                                                                                                                                                                         |
| Pump-valve operating point              | Bisection on the intersection                                                                                                                                                                                                                                                                                                | 0.5 %                                                                                                                                                                                                                                                                                                         |
| Coupled tank equalization               | Runge–Kutta mass and energy integration                                                                                                                                                                                                                                                                                      | 0.5 % pressure; 2 % trajectory                                                                                                                                                                                                                                                                                |
| Heated-pipe temperature rise            | Analytical cumulative heating                                                                                                                                                                                                                                                                                                | 0.2 %                                                                                                                                                                                                                                                                                                         |
| Transient conjugate chilldown of a tube | Anzelius–Schumann closed form $\theta_w = J(\tau, \zeta)$ for constant $h$ and constant mass flow, Cross et al. 2002 tube geometry, wall temperature at three stations (case 6 of [`docs/validation/thermal-network-report.md`](validation/thermal-network-report.md); `crates/validation/tests/schumann_conjugate.rs`) | At $N = 20$, $\Delta t = 0.25$ s: error within 1.07e-2 ($b = 0.94$ 1/m) and 3.2e-2 ($b = 4$ 1/m) of the initial wall–inlet difference (1.5 times the measured 7.1e-3 and 2.1e-2); observed order 0.8 to 1.2 under joint refinement; closed form held to $10^{-10}$ relative against an independent evaluation |
| Tank blowdown                           | Runge–Kutta reference                                                                                                                                                                                                                                                                                                        | 2 % final pressure; 0.5 % discharged mass                                                                                                                                                                                                                                                                     |
| Isentropic blowdown                     | $T/T_0 = (m/m_0)^{\gamma-1}$                                                                                                                                                                                                                                                                                                 | 1 %                                                                                                                                                                                                                                                                                                           |
| Choked orifice                          | Analytical choked mass flux                                                                                                                                                                                                                                                                                                  | 0.5 %                                                                                                                                                                                                                                                                                                         |
| Species decay                           | Exponential analytical solution                                                                                                                                                                                                                                                                                              | 1 %                                                                                                                                                                                                                                                                                                           |
| Adaptive stepping                       | Runge–Kutta reference on blowdown                                                                                                                                                                                                                                                                                            | 2 %                                                                                                                                                                                                                                                                                                           |
| Compressible duct flow, 5 cases         | GFSSP TFAWS-2007 paper (NTRS 20070036728): Runge–Kutta integration of the generalized 1-D ODE; Fanno/Rayleigh closed forms. Full report with the paper's sixteen figures: [`docs/validation/compressible-report.md`](validation/compressible-report.md)                                                                      | Mass flow within 1 % (`central` scheme) / 0.4–3.5 % (default `upwind`); P, T, Mach profiles within 2–6 % (the paper's own 5 % band)                                                                                                                                                                           |
| Real-fluid transonic CD nozzle          | Analytic ideal-gas twin (same grid and scheme, N₂'s R and γ) plus the ideal choking relation; CoolProp nitrogen at 5 bar / 300 K (`crates/core/tests/real_fluid_transonic.rs`)                                                                                                                                           | Mass flow within 0.17 % of the twin; chokes within the upwind margin; same root from a flat cold start                                                                                                                                                                                                        |
| Reacting-junction LOX/RP-1 thruster     | CEA identities; chamber and injector closed forms; quasi-1-D RK4 nozzle ODE; exact wall resistance network. Full report: [`docs/validation/combustion-report.md`](validation/combustion-report.md)                                                                                                                           | Chamber closure to machine precision; injector error ≤0.18 %; local nozzle profile error ≤4.87 %; wall temperatures to machine precision                                                                                                                                                                      |
| Two-phase HEM path                      | Nitrogen boiling and condensation staircases across the dome, and saturated LN₂ blowdown against a Runge–Kutta reference (`crates/core/tests/two_phase_flow.rs`); the experimental leg is the NBS/GFSSP two-phase chilldown benchmark (section 8.4)                                                                      | $T$ tracks $T_\text{sat}(P(t))$ within 0.5 K; pressure within 3 %; mass conserved to 0.5 %; latent-heat and flow-boiling energy balances within 1 %                                                                                                                                                           |

![Mach number along the converging-diverging nozzle, friction-only and friction-plus-heat cases against the analytical reference](validation/figures/compressible/fig14-nozzle-mach.svg)

_Figure 8-1. One of the sixteen figures from the compressible-duct validation
report: Mach number along the TFAWS-2007 converging–diverging nozzle,
friction-only and friction-plus-heat cases against the Runge–Kutta reference._

The remaining analytic families have their own generated reports, each
regenerated from a live solve: incompressible hydraulics
([`docs/validation/incompressible-hydraulics-report.md`](validation/incompressible-hydraulics-report.md)),
transient tanks
([`docs/validation/tank-transient-report.md`](validation/tank-transient-report.md)),
conjugate thermal networks
([`docs/validation/thermal-network-report.md`](validation/thermal-network-report.md)),
rigid-column fluid transients
([`docs/validation/fluid-transient-report.md`](validation/fluid-transient-report.md)),
and reacting-junction combustion
([`docs/validation/combustion-report.md`](validation/combustion-report.md)).

The thermal report includes a transient conjugate case with an exact solution,
the Anzelius–Schumann chilldown of an aluminum tube chilled by a constant cold
flow. It verifies the advective wall–fluid coupling, the time integration and
the upwind discretization, and the error falls at the first order of the scheme
under joint refinement of segments and time step. It does not test any boiling
closure, because the film coefficient is a constant.

## 8.3 Code-to-Code Benchmarks

The [benchmarks report](validation/benchmarks-report.md) is generated from
live solves (`openflume-report run benchmarks`) and gives, for every gated
quantity, the reference, its type, the error achieved by the current solver,
and the CI gate. The gates are pass bands; the achieved values are the
agreement. Not every reference is another code's output:

| Benchmark                                        | Reference (type)                                                                                                                                | Achieved                                                                                                                       | Gate                       |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------ | -------------------------- |
| GFSSP Example 13, conduction rod with convection | NASA/TM-2013-217492 §6.13 (Example 11, §5.11 of the v5 Educational manual): the analytic fin solution (analytic verification, not code-to-code) | Solid temperatures within 2.59 K; end heat flows −4.4 % and −5.6 %; energy balance 0.31 %                                      | 3.0 K; 7 %; 0.5 %          |
| N₂–N₂ counterflow heat exchanger                 | JANNAF 2024, Majumdar & LeClair: duty against ε-NTU (analytic); outlet temperatures against GFSSP output                                        | Duty −0.84 %; outlets −0.38 K of 390.3 K and +0.33 K of 298.2 K                                                                | 5 %; 2.5 K                 |
| GFSSP Example 5, water-water heat exchanger      | GFSSP v5 manual (GFSSP output)                                                                                                                  | Hot outlet +0.44 K of 295.67 K; cold outlet +0.19 K of 290.94 K; duty −2.8 % of 25.6 kW                                        | 1.0 K; 0.5 K; 3 %          |
| Lee & Martin entrapped air                       | GFSSP Figure 10 (GFSSP output); independent Runge–Kutta rigid column                                                                            | First peak 1.69 MPa (−11 % of ≈1.90 MPa); period 0.50–0.51 s; against Runge–Kutta −6.1 % (peak), +0.1 % (time), 0.0 % (period) | ±15 %; 0.5–0.65 s; 8 %     |
| SINDA/FLUINT Sample F, LH₂ no-vent fill          | C&R Technologies sample deck (SINDA/FLUINT output); emulated with logic rules (section 3.8)                                                     | At 15 min: fill fraction −0.8 %, pressure −0.3 %, vapor temperature +0.8 %, liquid temperature +2.1 %, vent flow −1.9 %        | ±5 % each; ±0.5 % pressure |
| NURETH-16 gas-cooled reactor loop                | NURETH-16 paper 13066                                                                                                                           | Published _trends_ only; geometry is representative                                                                            | Qualitative                |

The Lee & Martin gas-cushion polytropic index (1.03) was chosen to recover the
published first peak and period at the default step, so its GFSSP-figure rows
are partly calibrated; the Runge–Kutta rows are not. Sample F is reproduced
only through an emulation of FLUINT's twinned tanks and moveable ties built
from registers, logic rules, and boundary-node controllers
(the example's canvas note lists what is emulated); it does not show that
the core formulation represents a non-equilibrium no-vent fill (section 8.4).

## 8.4 Validation Against Experiment

The cryogenic chilldown corpus derives from NBS Report 9264. Table 6 of the
GFSSP Version 6 paper (Majumdar et al., AIAA 2015-3850) tabulates eighteen
chilldown times from that report for saturated and subcooled liquid hydrogen
and nitrogen, with GFSSP's predictions alongside, and eleven digitized
oscillograph figures of the report supply forty-four station traces totaling
10 195 samples, loaded from the source CSVs in `validation/data/digitized` (`openflume_validation::data::nbs_trace`, with a source hash pinned by `tests/nbs_trace_corpus.rs`).

Trust levels are assigned from the experimental record alone, never from the
model's error. A digitized run is **diagnostic only** when its record is
compromised as a whole: the cold tails of several stations overlap so that
they cannot be assigned to stations, or the valve opened before the chart's
zero time. That applies to four subcooled hydrogen runs (Figs. 3, 4, 6 and
7). The other seven runs, twenty-eight traces, saturated and subcooled, are
**trusted**; per-trace QC flags (curve crossings, truncated cold tails, an
oscillatory segment) restrict which features of a trusted trace may be
compared. A Table-6 row inherits the trust level of the digitized run of the
same test, which makes fourteen rows trusted and four diagnostic only. Every
row is solved and reported, with its energy closure. The 0.4.1 test suite also
gated the computed chilldown time at the instrumented station to within a factor
of 1.6 of experiment, with a mean absolute error under 25 % across a four-case
slow suite; those solver-driven gates have not been ported to 0.5.0. What now
guards the chilldown numbers against drift is `openflume-report check`, which
regenerates the report and compares it with the committed text, number by number,
within a stated tolerance; that is a regression check, not an agreement criterion.

Single-phase chilldown surrogates reproduce the qualitative
plateau-then-plunge structure of the published figures but are **not** comparable
on absolute times, and are asserted as trends only.

The [chilldown report](validation/chilldown-report.md) tabulates all eighteen
Table-6 cases three ways: experiment, GFSSP's published prediction, and
OpenFLUME, with the copper wall's temperature-dependent OFHC specific heat and
conductivity. The line follows GFSSP's layout (AIAA 2015-3850 §4.3): N pipe
segments between N + 1 internal fluid nodes, each with its own wall node, the
dewar and the outlet as boundary nodes on short branches (`endNodeLayout:
"internal"`), so every wall node convects to a solved fluid node at its own
position and the total wall mass, wetted area and fluid volume are the line's;
N = 30 is GFSSP's 30 segments. One knee definition serves the model and the
data: the first crossing of T_sat at the station's late-time pressure plus 15 K,
with the same threshold applied to the digitized trace of the run. Each solve
starts from the measured initial wall temperature of its run (the first samples
of the digitized traces, 271–307 K, mean 288 K), not 300 K.

All eighteen rows are solved at the 3-segment configuration, with the
longitudinal inertia term of GFSSP's chilldown formulation (Cross et al. 2002,
Eq. 17; without it the outlet flow is supersonic) and a K = 2 inlet restriction
for the dewar valve and entrance (GFSSP's coefficient is not published; K = 1
and 5 are the sensitivity). The mean absolute error is 19.8 % for OpenFLUME
(signed mean +5.1 %, 5 of 18 late) against 7.6 % for GFSSP (+7.3 %, 16 late);
the correlation of the two sets of errors is −0.03. Saturated nitrogen is early
by 4–14 %, saturated hydrogen early by 6–20 %, subcooled hydrogen early by
2–18 %, and subcooled nitrogen late by 29–57 % (see the caveat below); no row accepted unconverged
steps, so none is flagged. Without the subcooled nitrogen rows the mean absolute
error is 10.2 % over 13 rows (GFSSP 8.3 %). The subcooled nitrogen time depends
on when the outlet node turns liquid, which depends on the outlet pressure and
on GFSSP's exit restriction, whose coefficient is not published; the outlet is
at 101 325 Pa, and at the documented 12.05 psia the outlet node stays two-phase
and the 61.74 psia knee moves from +49 % to +100 %. A representative subset
(saturated and subcooled LN₂ at 86.73 and 61.74 psia, saturated LH₂ at 74.97
psia and subcooled LH₂ at 86.73 psia) is also solved at 6, 12 and 30 segments:
its mean absolute error is 22.6 % at 3 segments and 25.1 % over the four cases
at 30, against 5.6 % for GFSSP; saturated nitrogen at 30 segments is +8.1 %
(GFSSP +7.7 %) and the hydrogen cases are 16–17 % early. The subcooled nitrogen
solve at 30 segments is +60.0 % late (GFSSP +8.5 %) and accepts one stalled
step, so it is flagged. The digitized traces of the seven trusted runs show the
station-4 knee 10 s early to 57 s late where both knees exist (6 segments) and
the model's quench front 3–4.3 times broader than the measured one.

**Caveat on the subcooled liquid-nitrogen rows.** Treat these rows as
sensitive, not as point values, and do not read them as agreement. They depend
on the unpublished exit restriction described above, and they are numerically
chaotic. The outlet wall sits on a film-boiling shelf at near-zero quality until
the outlet node turns liquid. At that handoff a round-off-level choice between
unsettled outer iterates puts the solve on one of several branches. The
sensitivity belongs to the solver, the TypeScript one included: a relative
perturbation of 10⁻¹⁵ to 10⁻⁴ of the initial wall temperature spreads the
3-segment knee by a standard deviation of 6–19 s in either implementation. The
0.4.1 TypeScript implementation reported +48.6 % at 3 segments, +61.6 % at 30
segments (one stalled step) and +174 % at the 12.05 psia outlet. The Rust
implementation reports +48.8 %, +60.0 % (one stalled step) and +100 %. Both are
draws from the same spread: the two ensembles show no detectable difference
(two-sample KS, p ≥ 0.89), although equivalence within ±0.8 s is not shown. The
report's section "Numerical reproducibility of the subcooled-LN₂ rows" and
[Chilldown changes in the Rust port](validation/chilldown-port-changes.md) give
the details. Saturated nitrogen and saturated hydrogen rows agree between the two
implementations to the printed digit, and so does subcooled hydrogen except one
6-segment cell (86.73 psia, −16.8 % → −18.6 %), which is branch-sensitive in the
same way.

The [choked-flow report](validation/choked-flow-report.md) compares the
restriction closures with 326 nozzle and 26 sharp-edged-orifice measurements of
the maximum mass flux of nitrogen and methane (NASA TP-1484, TM X-71760),
segmented by inlet regime. With C_d = 1 the `cavitatingVenturi` closure is
within −3.4 % to +17.1 % (median +4.5 %) for subcooled liquid nozzle inlets
(P₀ ≥ 2P_v), and the `orifice` closure within −5.6 % to +4.7 % for gaseous
inlets. Near-saturated liquid inlets are under-predicted (thermal
non-equilibrium, which neither closure represents), and dense supercritical
inlets are over-predicted by the `orifice` closure (median +30 %), whose
isentropic exponent is frozen at the inlet state. The same report checks the
venturi closure's throat pressure against Hord's liquid-hydrogen cavity data
(NASA CR-2054): the measured leading-edge cavity pressure lies 6–55 % below
P_v(T₀), so for choked hydrogen venturis near the normal boiling point the
closure under-predicts flow by 10–41 %.

The [tank self-pressurization report](validation/tank-self-pressurization-report.md)
heats a lumped 4.89 m³ liquid-hydrogen tank at the three wall heat fluxes of
NASA TM-103804. The lumped tank matches an analytic homogeneous calculation to
0.15 % and the paper's homogeneous model to −3.9 % to +5.6 %; the measured rise
is 1.07, 2.47 and 3.05 times faster, because the real tank stratifies.

The [Shuttle radiator report](validation/mrs-report.md) is a small system-level
check of the thermal network. It recreates two measured series chains of the
1973 Modular Radiator System thermal-vacuum test (LTV T169-28, NASA CR-140269)
with a resolved panel model built before the run, with the Freon-21 coolant
declared `transport = "external"` so that its viscosity and conductivity come
from the model rather than from the fluid library. Panel outlet temperatures are
compared with the test, the 1973 model's tabulated predictions and an
independent hand calculation. The case verifies conduction, radiation,
convection to the fluid and the series and parallel bookkeeping of imposed
flows. It does not verify hydraulics, and the flows are imposed.

The [A-1 engine balance report](validation/engine-balance-report.md) is a basic
code-to-code check against a published design example, the 750 klbf LOX/RP-1
gas-generator-cycle A-1 stage engine of NASA SP-125 (Table 3-2). The network has
square-law feed-line restrictions sized from the printed pressure drops, two
pumps with a stated head-flow shape, a reacting junction chamber with a choked
throat and a choked turbine orifice with the book's gas state. OpenFLUME has no
turbine component and no shaft speed unknown, so the turbine power, pump powers
and balance residual are post-processed and the power balance is closed by a
script-level iteration on the shaft speed. The case is nested, not a
simultaneous solve. The flows and station pressures at the design point are
reproduced largely by the sizing of effective areas, so the case verifies the
bookkeeping of the pressure budgets and the post-processed power balance. It
does not verify turbomachinery physics, the gas generator thermochemistry (the
CEA tables do not reach its mixture ratio) or any measured engine behavior.

## 8.5 Correlation Status

| Correlation              | Source                                                     | Status                                                                                                                      |
| ------------------------ | ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| Swamee–Jain friction     | Swamee & Jain (1976)                                       | Standard explicit approximation                                                                                             |
| Dittus–Boelter           | Dittus & Boelter (1930)                                    | Standard; conductivity spot-checked against CoolProp within 3 %                                                             |
| Miropolskii film boiling | Miropolskii (1963) via Cross, Majumdar et al. (2002)       | As used by GFSSP for chilldown; single-phase fallback to Dittus–Boelter                                                     |
| Darr–Hartwig             | Darr & Hartwig (2020), NTRS 20190029114                    | Verified structurally against the published equations; fitted envelope is LH₂, vertical upflow, 1 g                         |
| TT-WF                    | In-tree design                                             | **Research status, not validated**; transient-only                                                                          |
| Custom expression        | User-supplied                                              | No published range; the user owns its validity                                                                              |
| Solid property catalogue | NIST cryogenic, ANL-75-55, NASA/CR-2000-210055, and others | Per-material validity ranges with end-value clamping; see [`docs/solid-properties-results.md`](solid-properties-results.md) |

## 8.6 Test Tiers

| Command                                                                 | Scope                                                                                      |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `cargo test`                                                            | Fast pull-request tier; excludes expensive scientific suites                               |
| `cargo test --workspace --features scientific`                          | Adds the scientific, benchmark and real-fluid suites                                       |
| `cargo test --workspace --features scientific -- --include-ignored`     | Adds the slow sweeps and convergence studies                                               |
| `cargo run -p openflume-validation --bin openflume-report -- check`     | Regenerates every validation report from live solves and compares it with `docs/validation` (`--quick` skips the slow ones) |

Tier composition and the rationale for each opt-in block are documented in
[`docs/testing-slow.md`](testing-slow.md).

## 8.7 Result Provenance

Every run hashes the configuration that produced it. Results computed from a
model that has since been edited are marked **stale** beside the run title, in
the property panel, and on the canvas, and the interface says plainly that a stale
number should be rerun before it informs a decision. Sweep jobs freeze and hash
their snapshot at creation, so a later edit raises a staleness banner instead of
silently changing the basis of a comparison. Channel exports, table exports,
sweep CSVs, and solver diaries all carry the model name, a solver-settings
summary, and the config hash.

Notes are excluded from the hash by design, so documenting a model never
invalidates a run.

---

# Appendix A — Branch Component Quick Reference

Interface labels are grouped **Common**, **Advanced**, and **Custom** in the
**Component Type** selector. All areas are m², lengths m, pressures Pa.

| `type`              | Label               | Parameters                                                                                           | Relation | Restrictions                                                   |
| ------------------- | ------------------- | ---------------------------------------------------------------------------------------------------- | -------- | -------------------------------------------------------------- |
| `pipe`              | Pipe                | `length`, `diameter`, `roughness`, `elevationChange?`, `inertia?`, `frictionFactor?`, `diameterOut?` | §4.3.1   | `inertia` transient-only                                       |
| `valve`             | Valve               | `area`, `cd`, `position`, `positionSchedule?`                                                        | §4.3.6   | `position` on [0,1]                                            |
| `orifice`           | Orifice             | `area`, `cd`                                                                                         | §4.3.2   | $Y(r,\kappa)$ from the branch fluid; chokes when $r < r_*$     |
| `pump`              | Pump                | `curve` as $(Q,\Delta P_\text{rise})$ pairs                                                          | §4.3.10  | rise must decrease monotonically                               |
| `checkValve`        | Check Valve         | `area`, `cd`                                                                                         | §4.3.7   | —                                                              |
| `dynamicCheckValve` | Dynamic Check Valve | `area`, `cd`, `discArea?`, `mass`, `springRate`, `preload`, `damping`, `stroke`, `initialPosition?`  | §4.3.8   | `mass`, `springRate`, `stroke` > 0; `initialPosition` on [0,1] |
| `reliefValve`       | Relief Valve        | `crackPressure`, `fullOpenPressure`, `area`, `cd`                                                    | §4.3.9   | full-open > crack                                              |
| `flowSource`        | Flow Source         | `massFlow`, `massFlowSchedule?`                                                                      | §4.3.13  | —                                                              |
| `cavitatingVenturi` | Cavitating Venturi  | `throatArea`, `cd`, `recoveryFactor?`                                                                | §4.3.3   | requires `realFluid`                                           |
| `resistance`        | Resistance          | `k`, `area`                                                                                          | §4.3.5   | $k \ge 0$                                                      |
| `bend`              | Bend                | `diameter`, `angle`, `rOverD`, `roughness?`                                                          | §4.3.11  | angle on (0,180]                                               |
| `areaChange`        | Area Change         | `areaIn`, `areaOut`                                                                                  | §4.3.12  | both positive                                                  |
| `regulator`         | Regulator           | `setPressure`, `maxCdA`                                                                              | §4.3.14  | both positive                                                  |
| `heatedPipe`        | Heated Pipe         | pipe fields plus `ua`, `wallTemperature`, `boilingModel?`                                            | §4.3.15  | $UA \ge 0$                                                     |
| `dpTable`           | Pressure Drop Table | `points`, `extrapolate?`                                                                             | §4.3.16  | ≥2 points, $\dot m$ increasing                                 |
| `customResistance`  | Custom Resistance   | `k` or `{kTable}`, `area`, `diameter?`                                                               | §4.3.5   | `kTable` requires `diameter`                                   |
| `rectChannel`       | Rectangular Channel | `width`, `height`, `length`, `roughness?`, `elevationChange?`                                        | §4.3.18  | dimensions positive                                            |
| `capillaryChannel`  | Capillary Channel   | rect fields, `contactAngle` (+ per-wall), `surfaceTension?`, `stopValve?`, `initialFill?`, …         | §4.3.19  | incompressible fluid; angles on [0,180]                        |
| `userComponent`     | Local Component     | `component`, `params?`, `area?`                                                                      | §4.3.17  | must exist in the library                                      |

# Appendix B — Conductor Quick Reference

| `kind`       | Label      | Parameters                         | Relation                                     | Endpoints              |
| ------------ | ---------- | ---------------------------------- | -------------------------------------------- | ---------------------- |
| `conduction` | Conduction | `k`, `area`, `length`              | $\dot Q = \dfrac{kA}{L}\Delta T$             | both thermal           |
| `convection` | Convection | `area`, `h` or `correlation`       | $\dot Q = h_c A \Delta T$                    | one fluid, one thermal |
| `radiation`  | Radiation  | `emissivity`, `area`, `viewFactor` | $\dot Q = \varepsilon\sigma A F \Delta(T^4)$ | both thermal           |

Convection `correlation.model` accepts `dittusBoelter`, `miropolskii`,
`darrHartwig` (needs `axialPosition`), `ttWf` (needs `axialPosition` and
`segmentLength`; transient-only), or `custom` (needs `expression`). All named
models require `realFluid`.

# Appendix C — The `.fn` File Format

A saved model is a line-oriented text projection of the canonical
`NetworkConfig`, not JSON, though the same schema is accepted as JSON internally
for browser autosave. The projection is lossless and includes `groups`, `notes`,
`variants`, and node group membership. A file with no variants serializes
identically to one written before the field existed.

```
header       ::= "// Fluid Network config v2"
networkLine  ::= "network " jsonString " {"
nodeRec      ::= "node " jsonString " " nodeType
                 " @ (" num ", " num [", " (num | "null")] ") data: " jsonObject
branchRec    ::= "branch " jsonString ": " jsonString " -> " jsonString
                 " " componentType " data: " jsonObject
conductorRec ::= "conductor " jsonString ": " jsonString " -> " jsonString
                 " " conductorKind " data: " jsonObject
```

One record per line with LF newlines. Values are read and written with
`JSON.parse` and `JSON.stringify` only — never evaluated. Numbers are always SI;
a unit preset may appear but is ignored on load. Empty optional collections are
written explicitly so that a round trip is byte-stable.

A record's `data` object carries every field not already on the record line. For
a branch that is `{ label?, initialMdot?, ...component fields except type }`, so
the Newton mass-flow warm start that central-scheme near-choked compressible
ducts require (and that remains a useful convenience under the default upwind
scheme) survives a save/load cycle along with the model geometry.

Parsing does not panic on malformed input. It returns diagnostics with line numbers, and a file that
fails to parse never replaces the current network. After parsing, the result goes
through the same decode and validation pipeline as any other input (section 5.2).
The implementation is
`openflume_core::text` ([`crates/core/src/text/`](../crates/core/src/text/)).

# Appendix D — Glossary

**Adaptive stepping** — Time-step control by local error estimation through step
doubling.

**Ambient node** — Fixed-temperature thermal reservoir of unbounded capacity.

**Boundary node** — Fluid node with imposed pressure and temperature; an infinite
reservoir that anchors the network's pressure level.

**Branch** — Directed connection between two fluid nodes carrying one mass flow
unknown.

**Channel** — A named scalar time series or steady value in a result, the unit of
selection and export in the Results view.

**Conductor** — Directed thermal link carrying heat by conduction, convection, or
radiation.

**Config hash** — Fingerprint of the model that produced a result, used to detect
staleness. Excludes notes.

**Conjugate heat transfer** — Simultaneous solution of fluid and solid energy
with implicit coupling at their interface.

**Gas cushion** — Trapped compressible gas volume in a liquid node, obeying
$PV_g^n = \text{const}$.

**Globalization** — Strategy ensuring a Newton step reduces the residual;
trust-region dogleg or backtracking line search.

**HEM** — Homogeneous equilibrium model; two-phase mixture treated as a single
fluid in thermodynamic equilibrium.

**Internal node** — Fluid node whose pressure and temperature are solved.

**Momentum flux** — Optional convective acceleration term in branch momentum.

**PTC** — Pseudo-transient continuation; regularization of a steady Newton solve
by an artificial time term that vanishes at convergence.

**Solid node** — Lumped thermal mass with finite capacity $m c_p$.

**Solver diary** — Bounded, provenance-carrying record of a run's convergence
history.

**Stale result** — A result whose model has been edited since the run.

**Subnetwork (group)** — Visual container with no effect on results.

**Upwinding** — Taking a convected property from the upstream node according to
the sign of the mass flow.

**Variant** — A named sparse patch over the base network, stored in the `.fn`
file as `config.variants`. The solver never sees variants; the editor resolves
the active one first. Runs are filed under the variant that produced them.

# Appendix E — References

1. Majumdar, A. K., LeClair, A. C., Moore, R., and Schallhorn, P. A.,
   _Generalized Fluid System Simulation Program, Version 6.0_,
   NASA/TM-2013-217492, Marshall Space Flight Center, October 2013.
   [https://ntrs.nasa.gov/citations/20140003178](https://ntrs.nasa.gov/citations/20140003178)
2. _Generalized Fluid System Simulation Program (GFSSP), Supplementary
   Documentation for Version 701_, NASA, 2024.
3. Majumdar, A. K., and LeClair, A. C., conjugate heat-exchanger modeling with
   GFSSP, JANNAF, 2024.
4. Brennan, J. A., et al., _Cooldown of Cryogenic Transfer Lines_, NBS Report
   9264, National Bureau of Standards, 1966.
5. Cross, M. F., Majumdar, A. K., et al., "Modeling of Chill Down in Cryogenic
   Transfer Lines," _Journal of Spacecraft and Rockets_, Vol. 39, No. 2, 2002.
6. Darr, S. R., and Hartwig, J. W., "Two-phase convection heat transfer
   correlations for liquid hydrogen pipe chilldown," _Cryogenics_, Vol. 105,
   102999, 2020.
   NTRS 20190029114.
7. Dittus, F. W., and Boelter, L. M. K., _University of California Publications
   in Engineering_, Vol. 2, 1930, p. 443.
8. Miropolskii, Z. L., "Heat transfer in film boiling of a steam-water mixture in
   steam-generating tubes," _Teploenergetika_, Vol. 10, No. 5, 1963.
9. Swamee, P. K., and Jain, A. K., "Explicit equations for pipe-flow problems,"
   _Journal of the Hydraulics Division_, ASCE, Vol. 102, No. 5, 1976.
10. Ellis, D. L., _Thermophysical Properties of GRCop-84_,
    NASA/CR-2000-210055, 2000. [https://ntrs.nasa.gov/citations/20000064095](https://ntrs.nasa.gov/citations/20000064095)
11. Idelchik, I. E., _Handbook of Hydraulic Resistance_, 3rd ed., 1994.
12. Crane Co., _Flow of Fluids Through Valves, Fittings, and Pipe_, Technical
    Paper No. 410.
13. Bell, I. H., Wronski, J., Quoilin, S., and Lemort, V., "Pure and
    Pseudo-pure Fluid Thermophysical Property Evaluation and the Open-Source
    Thermophysical Property Library CoolProp," _Industrial & Engineering
    Chemistry Research_, Vol. 53, No. 6, 2014, pp. 2498–2508.
14. _SINDA/FLUINT User's Manual_, C&R Technologies.
15. Bandyopadhyay, A., and Majumdar, A., "Modeling of Compressible Flow with
    Friction and Heat Transfer using the Generalized Fluid System Simulation
    Program (GFSSP)," TFAWS 2007, MSFC-464, NTRS 20070036728.
    [https://ntrs.nasa.gov/citations/20070036728](https://ntrs.nasa.gov/citations/20070036728)

## Companion Documentation

| Document                                                                                 | Contents                                                                                                               |
| ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| [`README`](../README.md)                                                                 | Project overview, quick start, and documentation index                                                                 |
| [`Architecture`](architecture.md)                                                        | Module boundaries, APIs, configuration lifecycle                                                                       |
| [`User extensibility`](usercode.md)                                                      | User components, registers, logic, controllers, trust model                                                            |
| [`Parameter bindings`](parameter-bindings.md)                                            | Formula-bound fields, convection models, solid property models                                                         |
| [`Solver convergence`](solver-convergence.md)                                            | Known convergence behavior                                                                                             |
| [`Real-fluid performance`](real-fluid-performance.md)                                    | Derivatives and performance (a TypeScript-era study and the current Rust numbers)                                      |
| [`Fluid catalogue`](fluid-catalogue.md)                                                  | 124-fluid CoolProp HEOS catalogue and the pure-Rust backend                                                            |
| [`Solid properties`](solid-properties-results.md)                                        | Material catalogue sources and validation                                                                              |
| [`Fluid-front transport`](fluid-front-transport.md)                                      | Front transport model and verification                                                                                 |
| [`Combustion`](combustion.md)                                                            | CEA-coupled reacting junctions, table generation, and model limitations                                                |
| [`Testing tiers`](testing-slow.md)                                                       | Fast, scientific, and slow test tiers and validation commands                                                          |
| [`Command line`](cli.md)                                                                 | `openflume solve`, `validate`, `convert`, `sweep`, `fluids`, `serve`                                                   |
| [`Python package`](python.md)                                                            | `pip install openflume`: API, sweeps, results                                                                          |
| [`Compressible duct-flow validation`](validation/compressible-report.md)                 | NASA GFSSP TFAWS-2007 recreation: five cases, sixteen figures                                                          |
| [`Combustion validation`](validation/combustion-report.md)                               | CEA identities, chamber/injector closure, nozzle profiles, and regenerative wall stack                                 |
| [`Incompressible hydraulics validation`](validation/incompressible-hydraulics-report.md) | Closed-form pipe hydraulics: Hagen–Poiseuille, Darcy–Weisbach, Hardy-Cross, hydrostatics, pump operating point         |
| [`Transient tank validation`](validation/tank-transient-report.md)                       | Lumped tank gas dynamics: blowdown, equalization, fill heating                                                         |
| [`Thermal network validation`](validation/thermal-network-report.md)                     | Composite wall, radiation–convection equilibrium, lumped cooldown, heated pipe, ε–NTU HEX, Anzelius–Schumann chilldown |
| [`Rigid-column fluid-transient validation`](validation/fluid-transient-report.md)        | Lumped inertia and gas cushion vs rigid-column surge theory                                                            |
| [`Microfluidics validation`](validation/microfluidics-report.md)                         | Rectangular-duct and capillary closures vs exact solutions; six published microfluidic networks                        |
