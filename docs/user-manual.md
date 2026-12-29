<p align="center">
  <img src="./public/logo.svg" alt="OpenFLUME" width="320" />
</p>

# OpenFLUME user's manual

_Open FLUid Model Environment_, version 0.5.2

John Rising

Where this manual and the code disagree, the persisted types in
[`crates/core/src/schema/`](../crates/core/src/schema/) and the validator in
[`crates/core/src/validate/`](../crates/core/src/validate/) are authoritative.

**How to cite.** See [CITATION.cff](../CITATION.cff), or:

> Rising, J. (2026). _OpenFLUME: Open FLUid Model Environment_ (v0.5.2).
> [https://github.com/OpenFLUME/OpenFLUME](https://github.com/OpenFLUME/OpenFLUME)

## Preface

NASA's GFSSP and C&R Technologies' SINDA/FLUINT solve thermo-fluid networks
well and are validated, but they are hard to extend and automate, and most
students and small teams have no license. Many organizations write their own
network solver instead, and each one repeats the same benchmarks.

OpenFLUME solves the same class of problem with the same finite-volume network
formulation, and it is open source. The solver is a Rust library with no
user-interface dependency. The visual editor, the command line and the Python
package are front ends over it, so a model built in the editor runs unchanged in
a script or a research pipeline.

An engineer with an undergraduate background in fluid mechanics and heat
transfer should be able to build a defensible model from this manual. Section
1.8 says what to read first.

## Executive summary

OpenFLUME (Open FLUid Model Environment) is a general-purpose finite-volume
program for steady and transient thermo-fluid networks. A system is discretized
into **fluid nodes**, **branches**, **solid nodes** and **conductors**. Pressure,
temperature, density, enthalpy, quality and species composition are computed at
nodes, mass flow rates in branches and heat transfer rates in conductors.

The program is written in Rust and runs on your machine, as a native desktop
application or as a WebAssembly build in a web browser. The solver runs on a
separate thread (a Web Worker in the browser), so long runs do not block the
editor. Models are saved as `.fn` text files and autosaved locally. Nothing is
sent to a server. The same solver is available as a command line (`openflume`)
and as a Python package.

There are six fluid models: constant-density liquid, ideal gas with settable
constants, thermal-expansion liquid for buoyancy-driven loops, real fluid
through a pure-Rust implementation of CoolProp's Helmholtz-energy equations of
state, CoolProp's incompressible coolant fits, and a thermally perfect gas
(air or Jet-A combustion products, cp(T) from the NASA polynomials). Nineteen branch components
model momentum sources and sinks: pipe, orifice, cavitating venturi, resistance,
valve, check valve, dynamic check valve, relief valve, pump, bend, area change,
flow source, pressure regulator, heated pipe, tabulated pressure drop,
Reynolds-dependent resistance, rectangular channel, capillary channel and
user-authored components. Solid lumped masses and ambient reservoirs couple to
the fluid through conduction, convection and radiation conductors, with a
temperature-dependent material catalog and five convection models, two of them
cryogenic chilldown correlations. CEA-coupled reacting junctions model LOX/RP-1
and LOX/methane combustors in steady and transient runs. A separate
species-transport path handles transient ideal-gas chemistry.

The steady solver is a coupled Newton–Raphson method on mass and momentum
residuals, with an analytic Jacobian from forward-mode automatic
differentiation, trust-region dogleg globalization and pseudo-transient
continuation. Transients use fully implicit backward Euler with fixed or
adaptive steps. Optional features include lumped fluid inertia, trapped-gas
cushions, multi-species advection with stiff Arrhenius kinetics, declarative
logic, PID control and parameter sweeps.

Twenty-three example problems ship with the program: hand-checkable sanity cases,
engineering applications and published benchmarks.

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

**Subscripts.** `from`, `to`: branch or conductor endpoints in declared
orientation. `up`, `down`/`dn`: upstream, downstream by the sign of $\dot m$.
`f`, `g`: saturated liquid, saturated vapor; `g` is also the cushion gas
volume $V_g$. `w`: wall; also the incompressible liquid volume $V_w$ in a
cushion. `sat`: saturation. `0`: stagnation or EOS reference.
`src`: source. `c`: component drop $\Delta P_c$, or chamber ($P_c$).
`disc`, `stroke`, `preload`, `crack`, `full`: dynamic and relief-valve geometry
and set points. `in`, `out`: area-change ports. `set`: regulator set pressure.
`top`: free surface of a hydrostatic column. `arc`: bend centerline arc.

**Superscripts.** $n$, $n+1$: time level. $\|\mathbf{R}\|_\infty$: infinity
norm of the residual.

**Abbreviations.**

| Abbreviation | Meaning                                      |
| :----------- | :------------------------------------------- |
| AD           | Automatic differentiation                    |
| BDF1         | First-order backward differentiation formula |
| CEA          | Chemical Equilibrium with Applications       |
| CFD          | Computational fluid dynamics                 |
| DAE          | Differential-algebraic equation              |
| EOS          | Equation of state                            |
| FD           | Finite difference                            |
| HEM          | Homogeneous equilibrium model                |
| HEOS         | Helmholtz-energy equation of state           |
| HEX          | Heat exchanger                               |
| LHP          | Loop heat pipe                               |
| NTU          | Number of transfer units                     |
| ODE          | Ordinary differential equation               |
| P&ID         | Piping and instrumentation diagram           |
| PID          | Proportional–integral–derivative             |
| PTC          | Pseudo-transient continuation                |
| TVS          | Thermodynamic vent system                    |

## 1. Introduction

### 1.1 Purpose and scope

OpenFLUME computes pressure, temperature, density and mass flow in a network of
pipes and components, and the temperatures of solid structure thermally coupled
to that fluid. It answers system questions: how much flow each leg of a manifold
takes, how fast a tank blows down, how hot a cooling-channel wall runs, when a
cryogenic line finishes chilling. The flow field inside a single component is a
CFD problem and out of scope.

Typical applications are propellant feed and pressurization systems, vent and
relief circuits, regenerative cooling jackets, water and process distribution,
cryogenic transfer lines, passive circulation loops and spacecraft thermal
control loops.

### 1.2 Network flow analysis

The system is a directed graph. Control volumes sit at **nodes**, which store
the fluid state and enforce conservation of mass and energy. **Branches**
connect pairs of nodes. Each branch carries one unknown, its mass flow rate,
set by a momentum relation between the pressures at its two ends.

This staggered arrangement is standard in thermo-fluid network codes. A node can
join any number of branches without deciding which pipe owns the junction
volume, and storing mass and momentum at different locations avoids the
odd-even decoupling that a collocated scheme suffers.

![Schematic of a multi-loop water network with two pressure boundaries and twelve square-law branches](validation/figures/hydraulics/fig01-network-schematic.svg)

_Figure 1-1. A network with two pressure boundaries, six internal nodes and
twelve branches forming interconnected loops: the multi-loop verification case
of
[`docs/validation/incompressible-hydraulics-report.md`](validation/incompressible-hydraulics-report.md)._

Two consequences shape every model.

**You set the spatial resolution.** A 100 m pipe drawn as one branch has one
flow rate and no interior temperature profile. Drawn as twenty branches and
nineteen interior nodes, it has an axial temperature profile and a distributed
friction gradient. Subdivide a line wherever a gradient matters to the result.
The cryogenic line cooldown example (section 7.11) uses twenty segments for a
61 m line, and the **Repeat as chain** and **Split** commands (section 3.13)
build such lines.

**Node volume sets storage.** Steady runs ignore volume. In a transient, an
interior node stores mass and energy in proportion to its volume, so every
interior node needs a positive volume, and how you distribute it sets the
system's dynamics.

#### 1.2.1 Network definitions

**Fluid node.** A control volume holding fluid state. An **internal** node has
unknown pressure and temperature. A **boundary** node has imposed pressure and
temperature, constant or scheduled, and is an infinite reservoir. Every
network needs at least one boundary node to fix its pressure level.

**Branch.** A directed connection between two fluid nodes carrying a mass flow
rate. Its **component** sets the momentum relation: pipe friction, an orifice, a
pump curve. Both ends must be fluid nodes of the same named fluid, and a branch
cannot connect a node to itself.

**Solid node.** A lumped thermal mass with a temperature, a mass and a specific
heat. It holds no fluid.

**Ambient node.** A fixed-temperature thermal reservoir of unbounded capacity,
optionally scheduled. It is to the thermal network what a boundary node is to
the fluid network.

**Conductor.** A directed thermal link carrying heat by conduction, convection
or radiation. Conduction and radiation join two thermal (solid or ambient)
nodes. Convection couples fluid to solid: one end is a fluid node, the other a
solid or ambient node.

**Group (subnetwork).** A visual container for organizing a large diagram. The
solver ignores groups.

**Note.** A text annotation on the canvas. The solver never reads notes and the
provenance hash excludes them, so annotating a model never invalidates its
results.

### 1.3 Units

All quantities in a model are SI. The solver, the `.fn` file and the scripting
interfaces use SI only and carry no unit metadata.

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

The editor displays and accepts other units. The **Units** menu in the status
bar offers three presets, **SI**, **Metric engineering** and **US customary**,
including °F, °R and psi; **Setup → Units** sets units per quantity. Conversion
happens only at entry and display, and the stored model stays SI. Values typed
into the Sweep tab and into **Model text** are SI whatever the display units.

### 1.4 Sign conventions

Sign errors are the most common cause of a model that converges to a physically
wrong answer.

**Mass flow.** A branch is declared `from` one node `to` another. Positive mass
flow runs `from` → `to`. A negative $\dot m$ means the fluid runs against the
drawn direction, which is normal for legs whose direction you did not know in
advance.

**Pressure drop.** $\Delta P \equiv P_\text{from} - P_\text{to}$. A component
returns a positive value for a loss, so a pump returns a negative pressure drop.

**Elevation.** `elevationChange` on a pipe is $z_\text{to} - z_\text{from}$ in
meters, positive when the `to` end is higher. The hydrostatic term is
$\Delta P_\text{elev} = \rho g\Delta z$ with $g = 9.80665$ m/s², so lifting
fluid costs pressure. Elevation can also come from physical node coordinates
(section 3.10). `settings.gravity` is a vector in the schema, but hydrostatics
use the fixed scalar $g$ above.

**Heat.** A conductor's heat rate is positive from its `from` end to its `to`
end. A `heatInput` on any node is positive when heat is added to the node. In a
fluid node's energy balance, convective heat arriving from a wall is positive.

### 1.5 Capability summary

| Category                | Available                                                                                                               |
| ----------------------- | ----------------------------------------------------------------------------------------------------------------------- |
| Solution modes          | Steady state; transient with fixed or adaptive time step                                                                |
| Equations of state      | Incompressible liquid, ideal gas, thermal-expansion liquid, real fluid (CoolProp HEOS data, 124-fluid catalog), incompressible coolant (CoolProp INCOMP), thermally perfect gas (NASA polynomials; air and Jet-A products) |
| Two-phase               | Homogeneous-equilibrium model for real fluids                                                                           |
| Compressible duct flow  | Opt-in quasi-1-D (`momentumFlux` + `kineticEnergy`, any fluid model): Fanno/Rayleigh choking, seeded supersonic nozzles |
| Branch components       | 24 types (Appendix A)                                                                                                   |
| Conjugate heat transfer | Solid and ambient nodes; conduction, convection, radiation, heat-pipe and thermoelectric conductors; phase-change solid nodes |
| Convection models       | Specified $h$ or expression, Dittus–Boelter, Miropolskii, Darr–Hartwig, TT-WF                                           |
| Solid properties        | Constant, sourced material catalog, table, equation, time table                                                         |
| Transient momentum      | Optional lumped fluid inertia; trapped-gas cushions                                                                     |
| Moving boundaries       | Piston, bellows and diaphragm interfaces between two fluid nodes; compliant node walls (section 4.5.3)                  |
| Species                 | Multi-species advective transport, steady and transient; Arrhenius chemistry in transients (ideal gas)                  |
| Combustion              | CEA-coupled reacting junctions (steady or transient, with `kineticEnergy`; LOX/RP-1 and LOX/CH₄); fuel–air burners on the thermally perfect gas |
| Control and logic       | Registers, declarative logic rules, stop rules, transient PID controllers                                               |
| Multi-fluid             | Named isolated fluid continua, mixed EOS classes allowed (wall-coupled only)                                            |
| Extensibility           | Tabulated $\Delta P$, $K(\mathrm{Re})$ resistances, user-authored sandboxed Rhai components                             |
| Exploration             | Parameter sweeps in the editor's Sweep tab; parallel sweeps from the command line and Python (any number of parameters) |
| Persistence             | `.fn` text save and load, local autosave, 30 shipped examples                                                           |

### 1.6 Program structure

The program is a Rust workspace. The core library (`crates/core`) holds the
schema, validation, equations of state, components, the `.fn` text format and
both solvers, and has no user-interface dependency. The real-fluid backend
(`crates/heos`) implements CoolProp's Helmholtz-energy equations of state with
the fluid data embedded. The editor (`crates/app`), the command line
(`crates/cli`) and the Python package (`crates/python`) are front ends over the
core. Section 5 gives the details.

### 1.7 Scope boundaries

These limits are structural. They follow from the lumped-parameter formulation,
and no mesh refinement or tolerance setting removes them. Read this list before
a result supports a decision.

**No shocks.** With `settings.momentumFlux` and `settings.kineticEnergy` both
on, the solver handles quasi-1-D compressible duct flow: Fanno friction
choking, Rayleigh thermal choking, and converging–diverging nozzles built from
tapered pipe, including the smoothly expanding supersonic branch. With the
default limited-upwind momentum faces (`settings.momentumFluxScheme: "upwind"`,
section 4.1.2), entropy-violating roots do not satisfy the discrete equations,
so even a flat cold start converges to the physical branch. The `"central"`
scheme is a few percent more accurate at the choke, but it must be seeded on the
physical branch (`initialMdot` near the choked value and a falling nodal $P$
and $T$ guess), and the second-law audit (`settings.transonicAdmissibility`)
checks its root.

There is no shock capture: no Rankine–Hugoniot jump condition and no way to
locate a normal shock. Separated nozzle flow, shock position, and any flow that
must pass from supersonic to subsonic inside a duct cannot be modeled. The
lumped `nozzle` component (section 4.3.22) computes thrust and specific
impulse of an ideal rocket nozzle, including over-expanded operation with the
shock system outside the exit; with a normal shock inside it, it reports no
thrust. Point choking at restrictions is available separately
through `orifice` (expansibility $Y(r,\kappa)$, any gas-capable fluid) and
`cavitatingVenturi` (choked liquid). With the flags off, which is the default,
branch momentum is the algebraic relation $\Delta P(\dot m)$ with no Mach number
in it, and a long gas line driven toward sonic velocity returns unphysical
answers instead of friction-choking.

**Kinetic energy transport is opt-in.** By default nodes flux static enthalpy
and carry no $\tfrac12 v^2$ term, so there is no stagnation/static distinction,
and recovery temperature and diffuser heating are not modeled.
`settings.kineticEnergy` switches the energy equation to stagnation enthalpy for
any fluid model and solves pressure, mass flow and enthalpy in one Newton system
(`[P, ṁ, h]`), which holds near-sonic states. Steady and transient solves both
use it. Species-transport networks keep a segregated stagnation-enthalpy update,
because composition is not a coupled unknown, and that path does not track
choking fronts.

**No distributed acoustic waves.** Optional lumped fluid inertia
$(L/A)\,d\dot m/dt$ captures bulk surge, but there is no distributed wave
equation or method of characteristics. A line split into inertial segments
whose nodes carry a wall `compliance` is a lumped ladder of masses and springs.
It carries a pressure wave at the Korteweg speed and reproduces the Joukowsky
surge of a fast valve closure (section 7.24), but it smears the wave front over
several segments and adds dispersion that a method-of-characteristics code does
not have.

**Moving boundaries are rigid and adiabatic.** An interface (section 4.5.3)
carries no heat and no mass between its two chambers, and its stops are
inelastic. A node's formula-bound `volume` resolves once, before the solve, so a
volume that varies in time comes only from `compliance` and interfaces. The
boundary work $-P\,dV/dt$ enters the energy balance of ideal-gas and real-fluid
nodes. The analytic liquid models set $h = u$, so their energy balance omits it;
the work is $P\,\Delta V$, small against the stored $\rho c_p V T$ of a liquid.

**Cavitation only at the venturi.** There is no cavitation-inception check on
pumps, valves or low-pressure liquid nodes. The venturi closure puts the choked
throat at the vapor pressure of the inlet liquid and has no thermodynamic
suppression term. In liquid hydrogen near its normal boiling point the measured
cavity pressure is well below that value (section 8.4).

**Turbomachinery is lumped.** Turbines and compressors are map or
single-characteristic machines (sections 4.3.23 and 4.3.24) with no stage
stacking, blade-row model, tip clearance, heat soak or rotating stall. A
compressor beyond its surge line is flagged, not modeled: there is no surge
cycle. The shaft speed is not part of the Newton system (section 4.5.4).
Pumps are pump curves with a single efficiency: there is no cavitation,
NPSH or efficiency map, and their shaft work enters the fluid as one
lumped term (section 4.3.10).

**Unlike fluids mix only as a declared mixture.** Real fluids meet at a node
whose fluid is a `realMixture` of them (section 3.9.3): helium entering a
nitrous-oxide tank, or a purge into a nitrogen-filled line. The mixture is
Dalton's law at partial density with no cross terms between components. At
50–60 bar of helium over nitrous oxide the error of that rule cannot be
bounded against a reference. A mixture of two analytic models, or of an
analytic model and a real fluid, does not exist; couple those thermally through
a solid wall or a `heatExchanger` (section 4.3.20). Helium solubility in the
liquid is not modeled. Mixture nodes carry no kinetic energy or momentum flux,
no phase draw, no convection correlation, and no pump, turbine, compressor,
venturi, injector, nozzle, heated pipe, heat exchanger or capillary channel. A
flow from a mixture into an internal node of one of its pure components stops
the solve. The other exception is a declared reacting junction: oxidizer and
fuel inlet branches end at a chamber node, which produces one named ideal-gas
stream under the CEA closure. Different EOS classes can share a network, for
example an ideal-gas hot side and a real-fluid coolant, because the wall or
the exchanger is their only coupling.

**Two-phase flow is homogeneous-equilibrium.** HEM suits dispersed, well-mixed
or low-quality flow. At high void fraction it under-predicts pressure drop
against separated-flow correlations such as Lockhart–Martinelli, which are not
implemented. Flowing two-phase mixtures are in thermal equilibrium. Choked flow of a liquid near
saturation, which stays metastable below its vapor pressure, is under-predicted.
A lumped tank cannot stratify, so the self-pressurization of a heated tank in
gravity is under-predicted (section 8.4). A branch end with a `draw` takes
one saturated phase from a lumped tank (section 4.1.7); the tank itself stays
one mixture at one temperature. A two-zone tank (section 3.16) holds a
subcooled liquid and a superheated ullage at one pressure, each uniform, with
constant surface coefficients and a single-component ullage.

**Reacting flow has two separate models.** Species transport is
ideal-gas-only, and its Arrhenius chemistry runs only in a transient. CEA-coupled reacting junctions
run steady and transient (in a transient the chamber's mass row stores mass and
its energy row stays quasi-steady), require `kineticEnergy`, freeze product
composition downstream and ship tables for LOX/RP-1 and LOX/CH₄. You can
generate tables for other pairs; see [`combustion.md`](combustion.md).

**User code is sandboxed, but its physics is yours.** Embedded and local
components are [Rhai](https://rhai.rs) scripts in a restricted engine: no file
system, network or clock, and every call bounded in operations, depth and size
(section 5.6). A component cannot harm the machine, but it can return any
pressure drop it likes. Review component files like any other model input.

**A sealed section needs a pressure anchor in steady state.** In a closed
loop no boundary fixes the pressure level, and for an ideal gas the Jacobian is
singular. A section that closed valves cut off from every boundary has no
steady pressure at all, and a steady solve refuses it (section 4.3.6). Connect
a boundary node to the section, or run the model as a transient, where the
initial state anchors it.

### 1.8 How to read this manual

New users: read section 1.4 (sign conventions), work through section 2, then
open the example in section 7 closest to your problem and modify it. Sections 3
and 4 are reference material. Read them once you have built a model and want to
know exactly what the solver does. Before you publish a result or use it for an
engineering decision, read section 1.7 (scope boundaries) and section 8
(verification and validation) in full.

## 2. Installation and first run

### 2.1 Prerequisites

The editor runs as a native desktop program or in a browser. Building from
source needs a stable Rust toolchain, 1.95 or newer ([rustup](https://rustup.rs)).
The web build also needs the `wasm32-unknown-unknown` target and
[trunk](https://trunkrs.dev), and a current Chromium-, Firefox- or WebKit-based
browser. The Python package needs Python 3.10 or newer and no toolchain. Nothing
else is required: no license, no service and no network access. Real-fluid
data is built in.

### 2.2 Installation

The [latest release](https://github.com/OpenFLUME/OpenFLUME/releases/latest)
has the desktop editor for each platform. Each package also installs the
`openflume` command line ([Command line](cli.md)).

| Platform | Download | The `openflume` command |
| --- | --- | --- |
| macOS, Apple silicon | `OpenFLUME-<version>-aarch64.dmg` | **Install command-line tool** in the command palette or the About box |
| macOS, Intel | `OpenFLUME-<version>-x86_64.dmg` | the same |
| Windows x86_64 | `OpenFLUME-<version>-x86_64.msi` | on your PATH after installation |
| Linux x86_64 | `openflume_<version>_amd64.deb` | installed as `/usr/bin/openflume` |
| Linux x86_64 | `OpenFLUME-<version>-x86_64.AppImage` | not included; use the `openflume` archive |

On a Mac, open the disk image and drag OpenFLUME to Applications. The app is
not notarized by Apple yet, so macOS blocks its first start. On macOS 15 and
later, open **System Settings → Privacy & Security** and click **Open
Anyway**; on earlier versions, right-click OpenFLUME in Applications and
choose **Open**. **Install command-line tool** links `/usr/local/bin/openflume`
to the command line inside the app and asks for your password when that folder
is protected. **Uninstall command-line tool** removes the link. Run both from
the copy in Applications, not from the disk image.

The Mac app, the Windows installer and the .deb register OpenFLUME for `.fn`
files, so a double-click opens a model in the editor; on a Mac, OpenFLUME is
also listed under **Open With**. The editor holds one model: if you open
several files at once, it opens the first and names the others. With unsaved
changes it asks first. `openflume-app model.fn` opens a model from a terminal.

To build from source instead:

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

`trunk build --release` writes a static site to `crates/app/dist`.
`cargo install --path crates/cli` installs the `openflume` binary
([Command line](cli.md)), and `pip install openflume` installs the Python
package ([Python package](python.md)). Wheels exist for Linux x86_64 and
aarch64 (glibc and musl), macOS arm64 and x86_64, and Windows x86_64. On other
platforms pip finds no matching distribution.

The editor opens with an empty canvas, or with your last network restored from
autosave. `cargo run -p openflume-app --release -- --example tank-blowdown`
opens a shipped example directly, and so does `#example=tank-blowdown` in the
web address. If a model is already open, the editor asks first.

### 2.3 First simulation

Run a case whose answer is known in closed form.

1. Open **Examples** in the toolbar and choose **Sanity: orifice hand-calc**
   under _Verify-by-inspection_. Two boundary nodes appear, joined by one
   orifice branch, with the expected answer in a note on the canvas.
2. Click **Run**. The status bar reports **Converged** with the iteration count
   and final residual.
3. Select the orifice branch. The **Results** section at the top of the
   property panel shows the mass flow. It should agree with
   $C_d A\sqrt{2\rho\Delta P} \approx 0.8485$ kg/s to within 0.5 %.

![The orifice sanity check after a converged run, with the orifice branch selected and the property panel showing the solved results](figures/user-manual/first-run-orifice.png)

_Figure 2-1. The orifice sanity check after a converged run. The status bar
reports the iteration count and final residual. The property panel's
**Results** section and the dock's **Branches** table give the solved mass
flow, 848.5 g/s, against the hand-calculated 0.849 kg/s._

Then run a transient:

1. Choose **Tank blowdown** under _Fluid systems_: a 0.1 m³ air tank at 500 kPa
   and 300 K venting through an orifice to atmosphere over 5 s.
2. Click **Run**. The status bar reports **Converged** with the accepted step
   count. You stay on the **Model** tab. The network is colored by pressure, and
   the results dock opens under the canvas on the **Pressure** view, plotting
   the tank (section 6.8 explains how series are picked). Tank pressure decays
   monotonically toward the 101 325 Pa ambient. Click **Temperature** in the
   dock: the tank temperature falls well below 300 K, because the expansion is
   adiabatic.
3. Press play in the dock header, or drag its time slider. The canvas colors,
   the element labels and the plot cursor all follow the same time.

![The Model tab after the tank blowdown transient: the canvas colored by pressure and the results dock plotting tank pressure versus time](figures/user-manual/tank-blowdown-results.png)

_Figure 2-2. The **Model** tab after the tank-blowdown transient, with no
further clicks: the network colored by pressure, and the dock's **Pressure**
view plotting the tank over the 5 s run, with its value at the cursor in the
legend._

![The Results tab after the transient run: the maximized dock with the time control, views and plot](figures/user-manual/tank-blowdown-scrubber.png)

_Figure 2-3. The **Results** tab is the maximized dock: the same time control,
views and plot, with run details, tables, the solver diary and the run history
below._

If both cases converge, the installation works.

### 2.4 Command line and local server

The editor needs neither. The `openflume` binary runs models on its own
(`openflume solve model.fn`, [Command line](cli.md)). `openflume serve` serves
a built web build and a component-library directory on the same origin:

```bash
openflume serve                              # crates/app/dist and library/components on http://127.0.0.1:4174
openflume serve --dir crates/app/dist --library ~/my-components --port 8080
```

The server reads `PORT`, `OPENFLUME_HOST`, `DIST_DIR`, `LIBRARY_DIR` (default
`library/components`) and `ALLOW_REMOTE_WRITES`, and ignores `HOST`. On a
loopback bind it answers 403 to requests whose `Host` header is not
`localhost`, 127.0.0.0/8 or `[::1]`, which blocks DNS rebinding. Without
`--dir` it serves `crates/app/dist` of the enclosing checkout. Component
creation over HTTP works only from localhost and never overwrites a file. The
desktop editor reads its component directory itself (section 5.6).

### 2.5 Files read and written

| Artifact                            | Direction                  | Notes                                                                                |
| ----------------------------------- | -------------------------- | ------------------------------------------------------------------------------------ |
| `.fn` model file                    | Save / Load                | Line-oriented lossless text format (Appendix C)                                      |
| Autosave                            | Write on every edit        | Desktop: a configuration directory (`$OPENFLUME_CONFIG_DIR` overrides it). Web: browser `localStorage`. Holds the last network, unit preferences and the session's run history |
| `library/components/*.component.rhai` | Read (and optional create) | User components; the desktop editor reads the directory, the web build uses bundled and imported components |
| `<model>.runs.json`                 | Write / Load               | Optional run-history sidecar beside a saved model                                    |
| CSV exports                         | Write                      | Channel data, result tables, transient time series, run comparisons                  |
| Solver diary JSON / text            | Write                      | Convergence record with config-hash provenance                                       |

To run the test suites and regenerate the validation reports, see section 8.6.

## 3. Data structure

A model is one `NetworkConfig` object. The Rust declarations are in
[`crates/core/src/schema/`](../crates/core/src/schema/), persisted with the
camelCase field names used below. The constraints quoted here are enforced by
[`crates/core/src/validate/`](../crates/core/src/validate/) before any solve,
and fields the types do not declare are rejected when a model is decoded.

### 3.0 A complete model

The listing is the shipped **Three-pipe junction** example (section 7.2) in
full: a steady incompressible case with an inlet boundary, a junction node, an
outlet boundary and two pipes. It shows every required structure: `meta`,
`settings`, `fluid`, `nodes` and `branches`.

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

`x` and `y` are diagram pixels and never reach the solver. The junction carries
a `volume` although the case is steady and ignores it, so the model also runs as
a transient. `elevationChange` is given on the first pipe and omitted on the
second; an omitted optional field takes its default. `solidNodes`,
`conductors`, `groups` and `notes` are optional and absent.

The `.fn` format is a line-oriented projection of this same object (Appendix C).

### 3.1 Top-level structure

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
| `interfaces`       | no       | Moving boundaries between two fluid nodes (section 3.14)        |
| `shafts`           | no       | Rotors linking pump, turbine and compressor branches (3.15)     |
| `tanks`            | no       | Two-zone tanks over pairs of internal nodes (3.16)              |
| `species`          | no       | Species list and Arrhenius reactions (ideal gas)                |
| `junctions`        | no       | Reacting junctions: CEA chambers and fuel–air burners (3.9.2)   |
| `registers`        | no       | Named numeric state for logic and expressions                   |
| `logic`            | no       | Declarative event rules and stop rules                          |
| `controllers`      | no       | Transient PID controllers                                       |
| `componentLibrary` | no       | Embedded user-component source                                  |
| `closureParams`    | no       | Overrides for correlation constants                             |
| `groups`           | no       | Visual subnetwork containers                                    |
| `notes`            | no       | Text annotations (inert)                                        |

Only schema version `2` is accepted. Decoding rejects unknown structure, and
validation runs before every solve.

A `realFluid` spec, in `fluid`, in `fluids` or in a variant's fluid
replacement, may carry `params.backend` to choose how its properties are
evaluated: `"tabular"`, the default, or `"heos"` (section 4.2). Without the key
the default applies. In a `.fn` file the key sits in the fluid line, for example
`fluid: {"model":"realFluid","params":{"fluidName":"Nitrogen","backend":"heos"}}`.

### 3.2 Fluid node properties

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
| `compliance`          | number                  | m³/Pa | no                           | Internal only; wall compliance $dV/dP$ (section 4.5.3) |
| `massFractions`       | map                     | —     | no                           | Species or mixture composition; omitted entries are 0  |
| `partialPressures`    | map                     | Pa    | no                           | Internal `realMixture` node: initial composition       |
| `fluidFrontInlet`     | number on [0,1]         | —     | no                           | Boundary only; cryogenic front inlet                   |
| `initiallyWet`        | boolean                 | —     | no                           | Capillary networks: liquid present at $t=0$ (§4.3.19)  |

A boundary node requires `pressure`, and either `temperature` or `quality` but
not both. `quality` is accepted only when the node's fluid is `realFluid`.

A node of a `realMixture` fluid gives its composition as `massFractions` keyed
by component name, normalized to sum 1. An internal one may give
`partialPressures` with `temperature` instead: its pressure is their sum, so
`pressure` must be absent. A boundary of the mixture keeps its composition for
the whole solve. Section 3.9.3 has the rules.

An internal node in a transient requires a positive `volume`, plus `pressure`
and either `temperature` or `quality` as its initial condition. In steady state
an internal node needs neither. Its pressure and temperature are unknowns, and
supplied values only seed the iteration. A good initial guess is still the
most effective help for a difficult steady case.

`x`, `y` place the symbol on the diagram. `position` holds physical coordinates
in meters, which feed physics: derived pipe elevation change and derived
convection axial stations.

### 3.3 Branch properties

Every branch carries `id`, an optional `label`, `from`, `to` and a `component`
object whose `type` selects the momentum relation. Both ends must be fluid
nodes of the same named fluid, and they must differ. A branch may also join a
`realMixture` node and a node of one of the mixture's components
(section 3.9.3).

The twenty-four component types are `pipe`, `orifice`, `cavitatingVenturi`,
`resistance`, `valve`, `checkValve`, `dynamicCheckValve`, `reliefValve`,
`pump`, `bend`, `areaChange`, `flowSource`, `regulator`, `heatedPipe`,
`dpTable`, `customResistance`, `rectChannel`, `capillaryChannel`,
`heatExchanger`, `userComponent`, `injector`, `nozzle`, `turbine` and
`compressor`. Appendix A lists their parameters, constraints and editor
labels; section 4.3 gives the equations.

An optional `draw` makes an end take one phase from a two-phase node:
`"draw": { "from": "liquid" }` feeds the branch saturated liquid from its
`from` node, and `"to": "vapor"` saturated vapor from its `to` node when the
flow runs to → from. Use it for a tank outlet below the liquid level or a vent
above it. The end must sit at an internal `realFluid` node. The component
must be a `pipe`, `orifice`, `resistance`, `valve`, `checkValve`,
`dynamicCheckValve`, `reliefValve`, `bend`, `areaChange`, `flowSource`,
`dpTable`, `customResistance`, `rectChannel`, `injector` or `nozzle`, and
the branch cannot be a heat exchanger's other stream. Section 4.1.7 gives the
rules.

### 3.4 Solid node properties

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
| `phaseChange`         | object              | —        | no               | Solid only; melting of the node (section 4.3.27) |

A **solid** node has a finite capacity $m c_p$ and so a thermal time constant.
In steady state its temperature floats to satisfy its heat balance, and it needs
neither `mass` nor `cp`. An **ambient** node is a fixed-temperature reservoir of
unbounded capacity: a room, deep space, a controlled bath.

`cp` takes five forms: a constant; `{ material }`, an entry in the sourced
catalog (OFHC copper, GRCop-84, aluminum 6061-T6, stainless 304 and 316,
Inconel 718, PTFE, anisotropic G-10 CR, each with a validity range and
end-value clamping); `{ table }` of temperature–value pairs;
`{ expression, tRange }`; or `{ timeTable }`, transient only. Sources and
validity ranges are in
[`docs/solid-properties-results.md`](solid-properties-results.md).

`phaseChange` makes a solid node a phase-change material. It holds
`meltingTemperature` (K), `latentHeat` (J/kg) and `meltingRange` (K, positive),
the width over which the node melts. The node reports a `meltFraction` from 0
(solid) to 1 (liquid). A solid without `phaseChange` solves exactly as before.

### 3.5 Conductor properties

Every conductor carries `id`, an optional `label`, `from`, `to` and a `type`
object discriminated by `kind`.

| `kind`       | Endpoints                       | Parameters                                                                     |
| ------------ | ------------------------------- | ------------------------------------------------------------------------------ |
| `conduction` | both thermal (solid or ambient) | `k` (W/(m·K), constant, spec object, or expression), `area` (m²), `length` (m) |
| `convection` | exactly one fluid, one thermal  | `area` (m²), and either `h` (W/(m²·K)) or a `correlation` block                |
| `radiation`  | both thermal                    | `emissivity`, `area` (m²), `viewFactor`                                        |
| `heatPipe`   | both thermal                    | `fluid`, `wickType`, lengths, diameters, wall and wick properties (section 4.3.25) |
| `thermoelectric` | both thermal; `from` is the cold side | `current` (A), and `seebeck`, `resistance`, `conductance` or the four ratings (section 4.3.26) |

The convection conductor is the only coupling between fluid and solid. It is
implicit: the fluid node's and the solid node's energy residuals carry the same
heat rate with opposite signs. The solid temperatures are solved in their own
Newton iteration, and each fluid energy balance reads a tied solid node through
the solid's linear response to the fluid temperatures. A step is accepted only
when the heat the fluid received and the conductor heat agree within
`tolerance`·10⁷ W per fluid node (10 W at 10⁻⁶). With a constant `h`, a
constant `cp` and only conduction and convection between the solid nodes, they
agree to rounding at any hA.

A `correlation` block computes $h$ from the local flow state. Its `model` is
`dittusBoelter`, `miropolskii`, `darrHartwig` (also needs `axialPosition`),
`ttWf` (also needs `axialPosition` and `segmentLength`; transient only) or
`custom` (needs an `expression`). `diameter` must be positive; `flowArea`
defaults to $\pi D^2/4$. The named models require `realFluid`; `custom` does
not. With a correlation, `h` is optional, and a floor of 5 W/(m²·K) prevents
zero conductance. Section 4.4 gives the correlations.

A `heatPipe` carries heat from `from` (the evaporator) to `to` (the
condenser). Its fields are `fluid` (`water`, `ammonia`, `methanol`, `ethanol`
or `propane`), `wickType` (`screen`, `sinteredPowder` or `custom`),
`evaporatorLength`, `adiabaticLength`, `condenserLength`, `outerDiameter`,
`wallThickness`, `wallConductivity` and `wickThickness`. A screen wick needs
`meshNumber` (1/m), `wireDiameter` and `wickSolidConductivity`. A sintered
wick needs `particleDiameter`, `porosity` and `wickSolidConductivity`. A
custom wick takes measured `permeability` (m²), `poreRadius` and
`wickEffectiveConductivity`. Optional fields are `tiltAngle` (degrees,
positive with the evaporator above the condenser, default 0),
`nucleationRadius` (m, default 2.54e-7) and `count` (parallel pipes, default 1).
Results add a `heatPipe` block: the five limits, the `governingLimit`, its
`limitHeatRate`, `limitMargin`, `atLimit`, the `conductance` and the
`vaporTemperature`.

A `thermoelectric` module pumps heat from `from` (the cold side) to `to` (the
hot side). Give either the lumped `seebeck` (V/K), `resistance` (Ω) and
`conductance` (W/K), or the vendor ratings `imax` (A), `vmax` (V),
`deltaTmax` (K) and `ratedHotTemperature` (K). `current` (A) is required and
formula-bindable. In a transient, `currentSchedule` (`[[t, I], …]`) overrides
it. `count` sets the number of modules wired alike (default 1). The conductor
`heatRate` is the heat absorbed at the cold side. Results add a
`thermoelectric` block with `current`, `heatRejected`, `power`, `voltage` and
`cop`.

A conjugate fragment: a heated wall lump tied to a fluid node by convection and
to cold surroundings by radiation. In a network that already declares a fluid
node `fluid1`, these two arrays are the whole thermal side.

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

`wall` carries `mass` and `cp` because it is a lumped capacity; `amb` is a
reservoir and carries neither. `c1` has exactly one fluid end, which makes it a
legal convection tie.

### 3.6 Ambient nodes and boundary thermal conditions

To impose a wall temperature, connect the wall's solid node to an ambient node
through a conductor sized for the physics: a large-conductance conduction or
convection tie holds the wall near the ambient temperature, and a radiation
tie to a 4 K ambient represents deep space. The same approach makes a gas tank
nearly isothermal. A convection conductor with $hA \gg 10^4$ W/K between the
tank node and an ambient node keeps the tank within about 1 K of the set
point, a useful control case against the adiabatic default.

### 3.7 Schedules

A schedule is an array of `[time, value]` pairs, time in seconds and the value
in SI. Values between knots are linearly interpolated, and values outside the
range clamp to the first or last entry. Schedules exist for boundary
`pressureSchedule` and `temperatureSchedule`, ambient `temperatureSchedule`,
valve `positionSchedule` and flow-source `massFlowSchedule`.

Adaptive stepping lands every accepted step on the schedule breakpoints, so a
discontinuity is never straddled and smeared.

### 3.8 Registers, logic and controllers

`registers` are named numbers that persist through a transient and are returned
with the results. `logic` rules fire on lifecycle events, test a condition,
assign registers atomically and can stop the run with a reason. That covers
hysteresis bands, latches, event counters and termination criteria without
code. `controllers` are PID controllers that run on accepted transient steps
and actuate valves, flow sources, boundary conditions or heat inputs on the next
step.

Controllers are transient-only and have no anti-windup. They act on the step
after the one that measured the error, unless `initialOutput` seeds the first
step. Logic can write registers and stop a solve, but cannot change component
settings directly. The full contract is in [`docs/usercode.md`](usercode.md).

### 3.9 Multiple fluids and species

A network has one default `fluid` and may declare named extras in `fluids`. A
node owns its fluid. A branch inherits it from its ends and is rejected unless
both resolve to the same named fluid, or one end is a `realMixture` that lists
the other end's fluid as a component (section 3.9.3). Other unlike fluids
couple only through heat across a solid wall, with convection conductors on
both faces. EOS classes may differ between continua, for example an `idealGas`
hot side and a `realFluid` coolant in a regenerative cooling model.

Each spec is the `{ model, preset?, params? }` object of section 4.2, written as
the same JSON in a `.fn` file, for example
`fluid: {"model":"incompCoolant","params":{"fluidName":"MPG","concentration":0.4}}`
for 40 % propylene glycol–water. Decoding rejects unknown fields of the spec
and unknown `model` names.

`species` turns on multi-species advective transport with optional Arrhenius
chemistry. It requires the `idealGas` model and transient mode, and it is
rejected when named fluids are present. Chemistry is integrated node by node
with a first-order backward-difference method and adaptive sub-stepping
(section 4.1.6).

#### 3.9.1 Species configuration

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

The array fields are positional: `molecularWeights[k]`, `cp[k]`,
`formationEnthalpy[k]` and `viscosity[k]` describe `names[k]`, so every
supplied array has the length of `names`. Composition is set per node, as
`nodes[].massFractions` (section 3.2), for boundary values and internal-node
initial conditions alike. The map gives each species its mass fraction on
[0, 1], the fractions sum to 1 within 1e-6, and a species the map leaves out
has mass fraction 0. A node without `massFractions` is the first species of
`names` alone.

The reaction rate is the modified Arrhenius form
$k = A\,T^{b}\exp\left(-E_a/(R_u T)\right)$ with $R_u$ the universal gas
constant, which is why `Ea` is per mole and `heatOfReaction` per kilogram of
mixture. Without `reactions`, species are only advected.

#### 3.9.2 Reacting junctions

`junctions` declares combustion at an internal chamber node, in steady or
transient mode. Each entry names the chamber `node`, one or more inlet branches
with the role `oxidizer` or `fuel`, a `model` of type `ceaTable`, and a named
`productFluid`. The shipped tables cover `propellants: "lox-rp1"` and
`"lox-ch4"` over chamber pressure 0.2–30 MPa and O/F 1–5; requests outside the
range clamp to the table edge. `model.efficiency` must lie in (0, 1].

The product fluid and the chamber node must use the same named `idealGas`
entry. Every inlet branch ends at the chamber, and at least one other branch
carries products away. A `ceaTable` junction requires `settings.kineticEnergy`.
No junction can be combined with `species`. In a transient the chamber also needs a positive
`volume`. Its mass balance then integrates a `d(ρV)/dt` storage term, so `Pc(t)`
fills and drains with the feed pressure, while the energy closure stays
quasi-steady, because combustion residence time is far shorter than any
boundary ramp. The chamber closure is part of the coupled Newton system, and
product-gas properties are updated between outer iterations. Composition is
frozen downstream, and the tables assume standard-state reactant injection. The
full contract is in [`combustion.md`](combustion.md).

A `fuelAir` junction is a gas-turbine burner. Its inlets have the role `air`
and carry a `thermallyPerfectGas` fluid: dry air, or lean products from an
upstream burner. Its node and `productFluid` are a named `thermallyPerfectGas`
entry. The fuel enters the node as a source of mass and of enthalpy, and the
node keeps its ordinary mass and energy equations:

$$\sum_\text{in} \dot m - \sum_\text{out} \dot m + \dot m_f = 0, \qquad
\sum_\text{in} \dot m\,h - \sum_\text{out} \dot m\,h + \dot m_f\,(\eta\,\text{LHV} + h_f) + Q = 0,$$

with every $h$ the sensible enthalpy of section 4.2 (zero at 298.15 K, so the
fuel's chemical energy is its heating value). Mass and energy close to
rounding. The product fluid's `fuelAirRatio` is set between outer iterations
from the solved flows,
$f = \left(\sum \dot m_i f_i/(1+f_i) + \dot m_f\right) / \sum \dot m_i/(1+f_i)$,
and certifies once it moves by less than $10^{-6}$ relative. A mixture richer
than stoichiometric is held at stoichiometric and reported as `clampedOf`.

| `model` field       | Type   | Unit | Required | Meaning                                                    |
| ------------------- | ------ | ---- | -------- | ---------------------------------------------------------- |
| `type`              | string | —    | yes      | `"fuelAir"`                                                |
| `fuelFlow`          | number | kg/s | yes      | Fuel mass flow $\dot m_f \ge 0$ (formula-bindable)         |
| `lowerHeatingValue` | number | J/kg | yes      | Lower heating value at 298.15 K, > 0                       |
| `efficiency`        | number | —    | no       | Fraction $\eta \in (0, 1]$ of the heating value released; 1 |
| `fuelEnthalpy`      | number | J/kg | no       | Fuel sensible enthalpy above 298.15 K, $h_f$; 0             |

A burner does not need `kineticEnergy`. The junction summary reports the
air and fuel flows, the products' `fuelAirRatio` and their properties at the
solved temperature.

#### 3.9.3 Real-fluid mixtures

A named fluid of model `realMixture` mixes named `realFluid` entries:

```json
"fluids": {
  "he":      { "model": "realFluid", "params": { "fluidName": "Helium" } },
  "n2o":     { "model": "realFluid", "params": { "fluidName": "NitrousOxide" } },
  "tankMix": { "model": "realMixture", "params": { "components": ["he", "n2o"] } }
}
```

| `params` field | Type       | Required | Meaning                                                     |
| -------------- | ---------- | -------- | ----------------------------------------------------------- |
| `components`   | `string[]` | yes      | Two or more named `realFluid` entries, each listed once      |
| `mixingRule`   | string     | no       | `"dalton"`, the only rule and the default                   |

A mixture is always a named fluid, never the default `fluid`. Its properties
are Dalton's law at partial density on HEOS (section 4.2), whatever backend the
component entries name. A pure node of a component keeps its own backend, so a
tabular helium supply and the helium in a mixture differ by the tables' error,
about 1e-7 relative in enthalpy.

Every node of a mixture states its composition. `massFractions` is keyed by
component name, and the fractions are normalized to sum 1. An internal node may
give `partialPressures` and `temperature` instead, and no `pressure`: the
pressure is their sum, and each mass fraction is the component's density at
its partial pressure over the sum of those densities. A component inside its
dome at the node's temperature is fog: its liquid share is reported, and it
stays in the mixture's state.

A branch may join two nodes of the same mixture, or a mixture node and a node
of one of its components. Flow from a component into the mixture carries the
pure component. A boundary of a component absorbs flow from the mixture. Flow
from a mixture into an internal node of a pure component would lose the
species the mixture carries, so the solve stops with an error naming the
branch and the node. Give that node the mixture fluid instead.

A mixture node takes `pipe`, `orifice`, `resistance`, `valve`, `checkValve`,
`dynamicCheckValve`, `reliefValve`, `bend`, `areaChange`, `flowSource`,
`regulator`, `dpTable`, `customResistance`, `rectChannel`, `userComponent`,
`heatedPipe`, `heatExchanger`, `nozzle`, `turbine`, `pump`, `cavitatingVenturi`
and `injector` branches. Each reads the mixture at the upstream node's current
composition. At a mass fraction of 0 for every component but one, each gives
the result of that component alone.

A mixture state with a condensed phase next to a gas phase is two-phase: a
component inside its dome, or a liquid component next to a gas. Its `phase`
is `twoPhase` and its `quality` is the mass fraction in the gas phase. A
liquid that carries any trace of helium is therefore two-phase, at a quality
equal to the helium's mass fraction, where the liquid alone is `liquid`. As
for a two-phase real fluid, the node reports no conductivity or speed of
sound, its branches no Mach number, and the node no $c_p$ while a component
is inside its dome.

A mixture in one phase is `supercritical` only when every component it holds
is above its critical point: above its critical temperature at a mixture
pressure above its critical pressure, or at a partial pressure at or above
its critical pressure, which a pure fluid reports as `supercritical` at any
temperature. A gas that holds a component below its critical point is
`vapor`, because that component can still condense. Helium with N₂O vapor at
288 K and 60 bar is `vapor`: helium alone is supercritical there, and N₂O is
below its critical temperature of 309.5 K. With more N₂O the same state is
`twoPhase`.

A heated pipe and a heat exchanger heat the stream by its own $c_p$ and
outlet temperature at that composition. A heated pipe at a mixture node
takes no `boilingModel`: its boiling correlations are for one substance on
its own saturation curve. A heated pipe whose upstream mixture has a single
present component follows that component's saturation dome, as the pure
real fluid does: the stream boils, dries out or condenses along the pipe
(section 4.3.15). With one condensable component and gases that cannot
condense, such as nitrogen with helium, the path has the mixture's bubble and
dew edges at the stream's pressure and composition: the states where the
condensable is a saturated liquid and a saturated vapor at its partial
density. Below the bubble edge the stream heats at its $c_p$, between the
edges its temperature rises linearly in enthalpy from the bubble to the dew
temperature, and above the dew edge it heats as a gas. When the gases'
partial pressure over the liquid exceeds the stream's pressure at every
temperature, the condensable is inside its dome down to its triple point,
and the region between the edges starts there. With two condensable
components, such as nitrogen with oxygen, the path has one region, and a
stream with no finite $c_p$ transfers $UA\,(T_\text{wall} - T_\text{in})$.

An `orifice` or `valve` fed by a two-phase mixture node takes the
homogeneous-equilibrium law of section 4.3.2 on the mixture's isentrope at
the node's composition, with each condensable component in phase
equilibrium at its partial density. A node that holds one component passes
that fluid's flow. Fed by a mixture in one phase, the orifice takes the
expansibility factor on the mixture's frozen sound speed and the valve the
Bernoulli law. A nozzle and a turbine expand the mixture on its isentrope at
frozen composition, with each condensable component in phase equilibrium at
its partial density, as a pure real fluid expands inside its dome. A nozzle
exit inside the dome has no Mach number, and fog that forms in the expansion
is not reported. A cavitating venturi and an injector take the vapor
pressure of the mixture's condensable component, the one present component
whose critical temperature is above the others' triple points. Their inlet
needs one: at a mixture of two condensable components the solve stops with
an error that names it. A pump reads the volumetric flow at the upstream
mixture's density, and a turbine expands the stream at its current
composition. The other components (`compressor`, `capillaryChannel`),
`kineticEnergy`, `momentumFlux`, phase draws,
convection correlations, gas cushions, reacting junctions and `species` are
refused at a mixture node with a validation message.

A component with no viscosity model on HEOS, such as xenon, gives the
mixture a viscosity of 0 while it is present at all. A pipe then takes its
fully rough friction factor, and the mixture node reports no viscosity.

Results of a mixture node add `massFractions`, `moleFractions`,
`partialPressures` [Pa] and `condensateFractions` (the liquid share of each
component's mass), keyed by component, in steady results and as transient
series.
In the editor each component of a mixture node has the channels
**Mass fraction (*name*)**, **Mole fraction (*name*)**, **Partial pressure
(*name*)** and **Condensate fraction (*name*)** for plots, the inspector's
**Results** and CSV export. **More** in the canvas header's **Color** chips
colors the diagram by any of them, listed under **Composition**
(section 6.3), and the **Nodes** result table gives each one a column
(section 6.8).

`openflume fluids props --mixture Helium:0.005,NitrousOxide:0.995 -P 6e6 -T 293`
evaluates a mixture state outside a model, from mass fractions, mole
fractions or partial pressures ([Command line](cli.md#fluids)).

### 3.10 Formula-bound fields

Geometry-like fields accept a formula in place of a number: node volume,
pressure, temperature and heat input; solid mass, temperature and heat input;
every physical-coordinate axis; pipe and heated-pipe length, diameter,
roughness, elevation and $UA$; bend diameter and $r/D$; branch areas, discharge
coefficients and the mechanical parameters of `dynamicCheckValve` (`mass`,
`springRate`, `preload`, `damping`, `stroke`, `initialPosition`, `discArea`);
the `leakage` of `valve` and `dynamicCheckValve`; conductor area, length, emissivity and view factor; and convection-correlation
geometry; and a `fuelAir` junction's `fuelFlow`. A formula references the static model, for example
`pipe('seg1').surfaceArea`, and is resolved once before each solve. It keeps
geometry consistent; it is not feedback from the solution.

In the property panel, the **f(x)** button lists the references and helpers
valid for the field, and a preview shows the resolved value in the display
unit. An unset pipe `elevationChange` and unset convection `axialPosition` and
`segmentLength` are derived from the physical `position` coordinates along a
unique pipe path. The syntax, scope and allowlist are in
[`docs/parameter-bindings.md`](parameter-bindings.md).

### 3.11 Solver settings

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

A steady solve of a model with a `realFluid`, `incompCoolant` or
`thermallyPerfectGas` fluid takes the real-fluid path, which certifies on the
raw residual. Its momentum rows are in pascals, and at MPa pressures rounding
alone leaves about $10^{-10}$, so a `tolerance` below $10^{-9}$ can never be
met there. Validation warns about it (readiness checklist, CLI `warning:`);
the model still runs.

### 3.12 Presentation and variant records

Three top-level arrays serve the reader, not the solver: `groups`, `notes` and
`variants`. None of them changes a number.

**Groups** are visual subnetwork containers.

| Field    | Type   | Unit | Required | Meaning                      |
| -------- | ------ | ---- | -------- | ---------------------------- |
| `id`     | string | —    | yes      | Unique subnetwork identifier |
| `label`  | string | —    | yes      | Display name                 |
| `x`, `y` | number | px   | yes      | Container position on canvas |

A node or solid node joins a group by carrying the group's id in its own
`group` field (sections 3.2 and 3.4).

**Notes** are text annotations.

| Field             | Type   | Unit | Required | Meaning                                       |
| ----------------- | ------ | ---- | -------- | --------------------------------------------- |
| `id`              | string | —    | yes      | Unique note identifier                        |
| `text`            | string | —    | yes      | Annotation body; may contain newlines         |
| `x`, `y`          | number | px   | yes      | Card top-left position on canvas              |
| `width`, `height` | number | px   | no       | Explicit card size; absent means fit the text |
| `group`           | string | —    | no       | Subnetwork the note is pinned inside          |

Note ids have their own namespace, separate from the namespace that fluid and
solid nodes share (section 3.4). A note without a `group` sits on the main
canvas. `width` and `height` are written once the card is resized; clearing them
fits the card to its text again. The provenance hash excludes notes.

**Variants** are named alternatives to the network in the file (section 6.12).

| Field   | Type   | Unit | Required | Meaning                                   |
| ------- | ------ | ---- | -------- | ----------------------------------------- |
| `id`    | string | —    | yes      | Unique variant identifier (own namespace) |
| `name`  | string | —    | yes      | Display name, e.g. `"Cold day"`           |
| `patch` | object | —    | no       | Sparse overrides on the base network      |

A `patch` records only the differences from the base network, so edits to the
base reach every variant that does not override them. Its shape:

- `settings`: field overrides on `settings`;
- `fluid`: whole-value replacement of the default fluid spec;
- `fields`: whole-value overrides of the other top-level fields
  (`closureParams`, `fluids`, `species`, `registers`, `logic`, `controllers`,
  `junctions`, `componentLibrary`, `groups`, `notes`). `meta` is never
  patched: it names the file, so renaming the model always edits the base;
- `nodes`, `branches`, `solidNodes`, `conductors`: each a map from entity `id`
  to a field map for that entity;
- `added`: entities the variant introduces;
- `removed`: ids the variant deletes.

Inside `settings`, `fields` and the per-entity field maps, `null` means "delete
this key from the base". `null` is not a legal value anywhere else in a network,
so the marker cannot be mistaken for data, and it survives the JSON in the `.fn`
file.

A variant without a `patch` matches the base. The solver never sees variants:
the active one is resolved against the base first (`openflume_core::variants`).
The provenance hash excludes variants, so adding one does not make another
variant's results stale.

### 3.13 Repeating and discretizing

Many models repeat one pattern: a cryogenic transfer line resolved as N equal
segments of pipe, node volume, wall mass and convection conductor (the
chilldown example of section 7.11 has twenty segments over 61 m). The
**Repeat as chain…** and **Split…** commands do the mechanical part. Each is one
undo step, and neither changes the `.fn` format.

**The unit and the seam.** A repeat _unit_ is a selection of fluid and solid
nodes, with the branches and conductors whose ends both lie inside it. The
_seam_ is the one branch that enters the unit from outside. When exactly one
branch enters the selection, it is the seam. When several do, the command stays
disabled, with the reason in its tooltip, until you add the intended entry
branch to the selection; shift-click or a selection box can carry one branch
with the nodes.

**Repeat as chain.** Select the unit and choose **Repeat as chain…** from the
selection bar's **More selection actions** menu or the right-click menu. The
dialog asks for the total number of instances, the original included: 20
builds the chilldown line from one segment, and the button says so
(**Repeat ×20**). **Duplicate** (Ctrl/Cmd+D) is different: it makes one
unconnected copy beside the selection.

The seam branch is cloned once per added instance and joins each instance's
exit node to the next one. Every branch that left the unit from its exit node
now leaves from the last instance, so the result is a series chain. A branch
leaving from any other member, such as a side tap on the first segment, belongs
to instance 1 and stays there. A conductor crossing the unit boundary is cloned
per instance with only its member end remapped, so every instance's wall ties to
the same external ambient node.

The unit must be chainable. It cannot contain a boundary node, because a copied
pressure boundary would impose itself on every instance (use **Duplicate** to
copy those). Every member must be reachable from the seam's target through the
unit's own branches, so that no copy lacks inflow. The canvas spacing defaults to
the pitch that draws the chain as one continuous run, and the physical spacing
defaults to the seam pipe's length along +x, so the line also lies end to end in
hydrostatics and in the 3D view. Copied ids increment a trailing integer
(`n1` → `n2`), and labels that mention member ids are remapped to match.

**Parameter linking.** Two rules decide what a copied parameter means. A formula
on a copied entity is always rewritten to reference the copy's own members:
`pipe('seg1').volume` on the template becomes `pipe('seg2').volume` on instance
2. The dialog's **Link parameters to the first instance** checkbox, on by
default, replaces each copied literal number on a formula-capable field with a
binding to instance 1, so the copied pipe's length becomes
`{ "expr": "pipe('seg1').length" }` and retuning the first segment retunes the
whole line. Turn linking off when the copies are meant to differ: a tapered
line, a degraded segment, values you will edit by hand. Canvas and physical
positions are never linked; they are offset per instance. See section 3.10 for
the expression syntax.

Linking affects two other features:

- **Sweeps.** A formula-bound field cannot be a sweep target, because a sweep
  writes literal numbers and would overwrite the formula. Instance 1 keeps its
  literal and stays sweepable, and sweeping it reaches every linked copy.
- **Actuator set points.** Valve positions, dynamic check-valve initial
  positions and regulator set pressures are bindable, so with linking on they
  follow instance 1 too. If the copies are to be actuated or tuned differently,
  turn linking off or re-point those fields afterward.

**Split pipe.** To add resolution to one pipe, select it and choose **Split…**
from the selection bar or the right-click menu. The dialog asks for the segment
count N and splits the pipe or heated pipe into N equal series segments in
place: N−1 internal nodes and N−1 pipes are inserted, and the original branch
keeps its id as the last segment. Extensive quantities are divided: total
length, elevation change and a heated pipe's $UA$ are the same after the split
as before. Intensive quantities (diameter, roughness, wall temperature) are
copied to every segment. Each new node takes its initial pressure, temperature
and `massFractions` from the internal end and binds its volume to its upstream pipe, so
the split line is ready for a transient.

**Limitations.**

- Repeat builds a series chain only. There is no parallel repeat of N tubes
  between shared headers.
- Controllers, logic rules and reacting junctions are not cloned or retargeted.
  They are top-level records keyed by id (sections 3.8 and 3.9.2), and Repeat
  touches only nodes, solid nodes, branches and conductors. A copied valve has
  no controller, and a copy of a combustor node is a plain internal node. Both
  dialogs warn when the unit is referenced by such a record.
- Discretize on **Base**. Repeating or splitting while a variant is active
  records the whole change in that variant's patch, and switching back to Base
  hides the chain. Do it on Base unless the segment count is what the variant
  varies.
- A repeat keeps no record of its count. To change N, undo (Ctrl/Cmd+Z; the
  repeat is one undo step) and repeat again.

Copied nodes keep the template's `group`, so a repeated unit inside a subnetwork
stays in that subnetwork's tab.

### 3.14 Interfaces

An interface is a moving boundary between two fluid nodes: a piston, a bellows
or a diaphragm. It moves volume from one node to the other and carries no mass,
so its two nodes may hold different fluids, for example a nitrogen precharge
and a water line. Its state is a displacement $x$ and a velocity $v$. Positive
$x$ moves the boundary into the `to` node: the `from` node grows by $A\,x$ and
the `to` node shrinks by $A\,x$. Each node's `volume` is its volume at
`initialPosition`. Section 4.5.3 gives the equations.

| Field                | Type                               | Unit  | Applies to       | Meaning                                                      |
| -------------------- | ---------------------------------- | ----- | ---------------- | ------------------------------------------------------------ |
| `id`                 | string                             | —     | all              | Unique among interfaces                                      |
| `label`              | string                             | —     | all              | Display name                                                 |
| `type`               | `piston` / `bellows` / `diaphragm` | —     | all              | Selects the force law                                        |
| `from`, `to`         | string                             | —     | all              | Fluid nodes on the two sides; at least one internal          |
| `area`               | number                             | m²    | all              | Effective area; positive                                     |
| `mass`               | number                             | kg    | piston, bellows  | Moving mass; 0 or absent is massless                         |
| `springRate`         | number                             | N/m   | piston, bellows  | Spring stiffness; required and positive for a bellows        |
| `preload`            | number                             | N     | piston, bellows  | Spring force at `initialPosition`, acting toward −x          |
| `damping`            | number                             | N·s/m | piston, bellows  | Viscous damping                                              |
| `frictionForce`      | number                             | N     | piston           | Coulomb seal friction                                        |
| `frictionVelocity`   | number                             | m/s   | piston           | Friction build-up velocity; default 10⁻³                     |
| `pressureDifference` | number                             | Pa    | diaphragm        | Pressure the membrane holds, $P_\text{from} - P_\text{to}$   |
| `initialPosition`    | number                             | m     | all              | $x$ at $t = 0$; default 0                                    |
| `initialVelocity`    | number                             | m/s   | piston, bellows  | $v$ at $t = 0$; needs a positive `mass`                      |
| `minPosition`        | number                             | m     | all              | Hard stop toward −x                                          |
| `maxPosition`        | number                             | m     | all              | Hard stop toward +x                                          |
| `x`, `y`             | number                             | px    | all              | Optional diagram position; never a solver input              |

Validation requires `minPosition` < `maxPosition` with `initialPosition`
between them, and a positive volume in every internal chamber at both stops. A
field outside its type's column is rejected. Interfaces do not combine with a
`gasCushion` on either node, with species transport, or with the TT-WF
`fluidFront` model. A steady solve needs a `springRate` or a sealed chamber (an
internal node with no branch) to fix the position.

The interface fields are plain numbers and are not formula-bindable. In the
`.fn` text an interface is one record line (Appendix C). The editor draws an
interface as a dotted tie between its nodes with a mark across the middle: a
bar for a piston or diaphragm, a zig-zag for a bellows. Create one from
**Moving boundaries** in **Parts** and edit it in the property panel (sections
6.4 and 6.5). Results report `position`, `velocity`,
`volumeFrom`, `volumeTo`, the pressure `force`, the `stopForce` and the
`bottomedOut` flag, and the Results views list them under **Interfaces**.

### 3.15 Shafts

A shaft is a rigid rotor that links machines on different branches: a
turbine and the pump it drives, or a compressor and its turbine on one
spool. It lives in the top-level `shafts` list, beside `controllers` and
`junctions`, because it is not a fluid path. Each member is a branch, and
the shaft writes its speed into every member before each solve, the way a
`pumpSpeed` controller writes a pump's speed. Section 4.5.4 gives the
equations.

| Field                 | Type                       | Unit     | Meaning                                                                       |
| --------------------- | -------------------------- | -------- | ----------------------------------------------------------------------------- |
| `id`                  | string                     | —        | Unique among shafts                                                           |
| `label`               | string                     | —        | Display name                                                                  |
| `members`             | `[{branch, gearRatio?}]`   | —        | `pump` (with `ratedSpeed`), `turbine` or `compressor` branches, at most once  |
| `speed`               | number or formula          | rpm      | Initial speed (transient); starting guess (steady)                           |
| `inertia`             | number or formula          | kg·m²    | Polar moment of inertia of the rotor; required in transient solves            |
| `frictionTorque`      | number or formula          | N·m      | Bearing friction opposing rotation; holds the shaft at rest (default 0)       |
| `damping`             | number or formula          | N·m·s/rad | Viscous loss coefficient (default 0)                                         |
| `motorTorque`         | number or formula          | N·m      | Starter or motor torque; negative for a generator load (default 0)            |
| `motorTorqueSchedule` | `[[t, τ], …]`              | s, N·m   | Transient motor torque; replaces `motorTorque`                                |

A member turns at `gearRatio` (default 1) times the shaft speed, and its
torque reaches the shaft multiplied by the same ratio. Validation rejects an
unknown member, a member that is not a pump, turbine or compressor, a
machine on two shafts, a pump without `ratedSpeed` or without
`lockedRotorK` and `lockedRotorArea`, a pump also driven
by a `pumpSpeed` controller, a member on two shafts, negative losses, a
transient shaft without `inertia`, and a shaft that
starts at rest with a fixed-efficiency turbine on it (that turbine has no
torque at rest; give it a map or `meanDiameter` and `designVelocityRatio`,
or the shaft a positive `speed`). A `.fn` file carries the list on a
`shafts:` line, for example

```text
shafts: [{"id":"turbopump","members":[{"branch":"turbine"},{"branch":"pump"}],"speed":0,"inertia":0.0003,"frictionTorque":0.02}]
```

In the editor you never type that line. Create a shaft with **Shaft** under
**Pumps and turbomachinery** in **Parts** (section 6.4) and edit it in the
property panel (section 6.5). The canvas draws it as a round badge with a
dashed spoke to each member's symbol.

Results carry `shafts`, keyed by id: `speed`, `motorTorque`, `lossTorque`,
`netTorque` and `memberTorques` (series in a transient solve), plus the
outer `iterations` (network solves of the speed search) in a steady solve.
The steady result's `newtonIterations` counts the Newton iterations of every
one of those solves. A transient sample holds the speed the step was solved
at and the torques of that solved state; the speed advance from those torques
shows in the next sample. The Results views list them under **Shafts**. Each member
branch also gets a **Shaft power** channel: its torque on the shaft times the
shaft speed, positive when it drives the shaft. A network without shafts gives the same results as before, to the
bit.

### 3.16 Tanks

A two-zone tank holds a liquid zone and an ullage zone of one real fluid at
one pressure, each lumped, with the liquid surface between them at
saturation. The ullage can also hold a non-condensable gas such as helium
(below). The ullage can superheat and the liquid can subcool, which a
single lumped two-phase node cannot. Each zone is an ordinary internal node,
and the top-level `tanks` list ties the pair together. The tank volume is the
sum of the two node volumes, and each node's `volume` is its zone volume at
$t = 0$, so the initial fill is $V_L/(V_L + V_U)$. Section 4.5.5 gives the
equations.

| Field                  | Type                     | Unit     | Meaning                                                                         |
| ---------------------- | ------------------------ | -------- | ------------------------------------------------------------------------------- |
| `id`                   | string                   | —        | Unique among tanks                                                              |
| `label`                | string                   | —        | Display name                                                                    |
| `type`                 | `twoZone`                | —        | The tank model                                                                  |
| `liquid`, `ullage`     | string                   | —        | The two zone nodes: internal, one `realFluid` (the ullage may be a `realMixture` with a gas), the same initial pressure |
| `geometry`             | object                   | —        | The shape the tank volume fills (below)                                         |
| `fillLimits`           | `[min, max]`             | —        | Liquid volume fractions of the two stops; 0 < min < initial fill < max < 1      |
| `interface.liquidSide` | `{law: "constant", h}` or `{law: "naturalConvection"}` | W/(m²·K) | Heat transfer between the liquid and its surface                                |
| `interface.vaporSide`  | `{law: "constant", h}` or `{law: "naturalConvection"}` | W/(m²·K) | Heat transfer between the ullage and the surface                                |
| `interface.massTransfer` | `{rhoD12, filmThickness}` | kg/(m·s), m | Diffusion of the vapor through the gas of a `realMixture` ullage; required with one, refused without |
| `separation`           | `instant`                | —        | Vapor formed in the liquid and condensate formed in the ullage cross within the step (default) |
| `acceleration`         | number                   | m/s²     | Body force along the tank axis, bottom to top; 9.80665 at standard gravity      |
| `accelerationSchedule` | `[[t, a], …]`            | s, m/s²  | Flight acceleration; replaces `acceleration`                                    |
| `wallBands`            | `[{…}]`                  | —        | Wall bands whose conductors follow the level (below)                            |
| `x`, `y`               | number                   | px       | Optional diagram position; never a solver input                                 |

`fillLimits`, both `interface` laws and `acceleration` (or
`accelerationSchedule`) are required and have no default. A `constant` law
takes a coefficient `h`. Surface coefficients are empirical and depend on
the tank, the fluid and the flow; `h = 0` on both sides gives zones that
exchange only boundary work, and a large `h` approaches the equilibrium of
one lumped node.

The `naturalConvection` law has no parameters. It computes $h$ from the
natural-convection correlations for a horizontal plate (Lienhard [71],
§8.4), with the zone's properties at the film temperature and the tank's
acceleration in place of $g$. The liquid below a surface colder than
itself, and an ullage above a surface warmer than itself, are unstable and
take the plume correlations, at a Prandtl number from 0.024 to 2000;
outside it the solve stops with an error. The other two cases are stably
stratified and take the much weaker $Ra^{1/5}$ law. In a tank of one fluid
the surface is
at the saturation temperature, the warmest liquid and the coldest vapor
the tank can hold, so both sides are stable. With a gas in the ullage the
surface sits below the liquid's temperature and the liquid side is
unstable. The law needs a `sphere`, `spheroid` or `verticalCylinder`:
their circular surface gives the length scales, and a `table` gives no
perimeter. Section 4.5.5 gives the equations and their ranges.

`geometry.shape` selects the shape:

| `shape`            | Fields                                          | Shape                                                                         |
| ------------------ | ----------------------------------------------- | ----------------------------------------------------------------------------- |
| `sphere`           | —                                               | A sphere of the tank volume                                                   |
| `spheroid`         | `diameter` [m]                                  | A spheroid with a vertical axis, of equatorial `diameter` and height $6V/(\pi D^2)$ |
| `verticalCylinder` | `diameter` [m], `heads`, `headHeight` [m]       | A vertical cylinder with `flat` (default) or `ellipsoidal` heads; the straight length holds the rest of the volume |
| `table`            | `points` `[[fill, interfaceArea, level], …]`    | Surface area [m²] and level [m] against fill, linear in between               |

Ellipsoidal heads need a positive `headHeight`, and two heads must fit in the
tank volume; flat heads take no `headHeight`. A table has at least two rows,
fill strictly increasing from 0 to 1, areas and levels non-negative, and
levels not decreasing.

**A gas in the ullage.** Give the ullage node a `realMixture` of two
components: the liquid node's named fluid and one gas whose critical
temperature lies below the liquid's triple point, such as helium over N₂O,
LOX or LH₂. The liquid node must use that named fluid. Only the liquid's
fluid crosses the surface: evaporation, separation and rain-out move vapor
alone, and the gas neither condenses nor dissolves in the liquid. The
surface sits at the saturation temperature of the vapor's partial pressure
there, which is below the ullage pressure. The vapor reaches the bulk
ullage by diffusion through a stagnant gas film, so
`interface.massTransfer` needs `rhoD12`, the product $\rho D_{12}$ of the
density and the binary diffusion coefficient of the vapor in the gas
[kg/(m·s)] at the tank's temperature, and the film thickness $\delta$ [m].
Both are required and have no default. The evaporation rate scales with
$\rho D_{12}/\delta$. Dilute-gas kinetic theory makes $\rho D_{12}$
independent of density, so the film conductance stays fixed as the ullage
expands; take the Chapman–Enskog value at the tank's temperature
(section 7.31). A film-theory estimate of $\delta$ is $k_U/h_U$, the
ullage's conductivity over its surface coefficient [71, Eq. 11.87]. Give the ullage's initial state as
`partialPressures` or `massFractions` with a `temperature`, the sum of the
partial pressures equal to the liquid's `pressure`. A vapor partial
pressure above the saturation pressure at the ullage temperature is
refused by the mixture.

Wall-band condensation is refused with a gas in the ullage: the film law
does not model a film fed by diffusion. Bands without `condensation` work
as usual.

A wall band is a solid node between two heights with one convection
conductor to each zone:

| Band field        | Type         | Unit     | Meaning                                                                    |
| ----------------- | ------------ | -------- | -------------------------------------------------------------------------- |
| `solid`           | string       | —        | The band's `solid` node                                                    |
| `z`               | `[z0, z1]`   | m        | Heights of the band's bottom and top above the tank bottom; 0 ≤ z0 < z1    |
| `liquidConductor` | string       | —        | Convection conductor between `solid` and the liquid, at the area of the whole band |
| `ullageConductor` | string       | —        | Convection conductor between `solid` and the ullage, at the area of the whole band |
| `condensation`    | `{h}`        | W/(m²·K) | Film condensation on the dry part while the wall is below saturation       |

Both conductors carry a constant `h`, and a conductor belongs to one band.
The tank scales the liquid conductor by the wetted fraction of the band and
the ullage conductor by the dry fraction.

Validation also refuses a steady model with a tank, a zone node of a fluid
other than `realFluid` (a `realMixture` liquid zone included, and a
`realMixture` ullage other than the liquid's fluid and one gas), a zone
node shared by two tanks, and a zone node with a wall compliance, a `gasCushion` or an
interface, because the tank sets the zone volumes. A tank whose pressure
reaches the critical pressure stops the solve with
`SolverError::TankSupercritical`. Tank fields are plain numbers and are not
formula-bindable; a variant replaces the whole `tanks` list.

Branches attach to the zone nodes. A branch end at the liquid zone is at the
tank bottom and sees the liquid head $\rho_L a z$ above it; one at the
ullage sees the ullage pressure. While the liquid rests on its lower limit,
the liquid zone's outlets take ullage gas for the volume the liquid cannot
give (section 4.5.5), and the tank reports `liquidDepleted`. The solve
continues. With a gas in the ullage it stops there with
`SolverError::TankIngestsMixture`: the liquid zone and its lines hold one
fluid and cannot carry the gas. End the run before the liquid reaches its
lower limit. Put the liquid node's `position` at the tank bottom.

In the editor, create a tank with **Two-zone tank** under **Nodes** in
**Parts** (section 6.3). The canvas draws one glyph around the two zone
nodes, the ullage on top, and after a run it shows the level with the fill
fraction. Dragging the glyph moves both zones. Select the glyph to edit the
tank in the property panel: **Geometry**, **Fill limits**, **Liquid
surface**, **Separation**, **Acceleration** with its **Schedule**, and
**Wall bands**, where **Pick on canvas** sets a band's solid node and
conductors by clicking them. **Liquid side law** and **Vapor side law** choose
**Constant h** or **Natural convection**, and **Constant h** shows the
side's coefficient. With a `realMixture` ullage,
**Liquid surface** adds **ρD₁₂** and **Film thickness**. Deleting a zone node deletes its tank, and
deleting a band's solid node removes the band. **Duplicate** copies a tank
with both zones. **Repeat as chain** does not copy tanks. The Results views
list tank histories under **Tanks**.

In the `.fn` text a tank is one record line (Appendix C):

```text
tank "runTank" twoZone data: {"liquid":"runLiquid","ullage":"runUllage","geometry":{"shape":"sphere"},"fillLimits":[0.02,0.98],"interface":{"liquidSide":{"law":"constant","h":0},"vaporSide":{"law":"constant","h":0}},"acceleration":9.80665}
```

Transient results carry `tanks`, keyed by id, with one series each of
`fillFraction`, `level` [m], `interfaceArea` [m²], `surfaceTemperature`
[K], `evaporationRate` (negative for condensation), `separationRate`,
`rainOutRate`, `gasIngestionRate`, `wallCondensationRate` [kg/s],
`qLiquidSide`, `qVaporSide`, `wallFilmHeat` [W], `acceleration` [m/s²],
`liquidHead` [Pa], and the flags `liquidDepleted` and `liquidFull`. A
tank with a gas in the ullage adds `surfaceVaporPressure` [Pa], the
vapor's partial pressure at the surface. The command-line summary prints a
row per tank, CSV output has a
`tank.<id>.<quantity>` column per series, and Python reads them as
`result.tanks`. A network without tanks gives the same results as before, to
the bit.

## 4. Mathematical formulation

### 4.1 Governing equations

#### 4.1.1 Mass conservation

For every internal fluid node $i$, with inflows counted positive:

$$\sum_\text{in} \dot m - \sum_\text{out} \dot m = 0 \qquad \text{(steady)}$$

$$\sum_\text{in} \dot m - \sum_\text{out} \dot m + \frac{d}{dt}\left(\rho_i V_i\right) = 0 \qquad \text{(transient)}$$

Boundary nodes carry no mass residual; they supply or absorb whatever flow the
network demands. Without at least one boundary node, mass conservation leaves
the pressure level undetermined.

$V_i$ is constant unless the node has a wall `compliance` or an interface
bounds it. Then $V_i = V_i(P_i, \mathbf{x})$ and the storage term is
$(\rho_i V_i - \rho_i^\text{prev} V_i^\text{prev})/\Delta t$ (section 4.5.3).

#### 4.1.2 Branch momentum

Each branch supplies one algebraic momentum relation between its endpoint
pressures and its mass flow rate. With the component pressure-drop function
$\Delta P_c(\dot m, \rho, \mu, t)$:

$$P_\text{from} - P_\text{to} - \Delta P_c(\dot m) - \Delta P_\text{accel} = 0$$

The acceleration (momentum-flux) term is included only when
`settings.momentumFlux` is enabled:

$$\Delta P_\text{accel} = \left(\frac{\dot m}{A}\right)^{2}\left(\frac{1}{\rho_\text{to}} - \frac{1}{\rho_\text{from}}\right)$$

evaluated at the endpoint states with the component's flow area. A tapered pipe
(`diameterOut`) contributes each endpoint's own area, so the velocity-head change
from the taper is represented. The term vanishes for constant-density flow and
captures the pressure needed to accelerate a fluid that expands along a branch
by heating, decompression or area change. It is off by default. Branches whose
component has no flow area contribute no term.

The endpoint (central) form above is an exact integral balance, so near a sonic
transition it also admits nonphysical discrete roots: expansion shocks, where a
subsonic upstream state jumps to a supersonic downstream state away from an area
minimum. The second law forbids them, but they satisfy the algebra. On some
throat-clustered transonic grids the central form has no admissible root at
all. `settings.momentumFluxScheme` selects how compressible branches evaluate
the term. Compressible means ideal gas always, and real fluid when
`kineticEnergy` is on, which is when its density carries the Mach coupling.

- `"upwind"` (default): limited-upwind faces, GFSSP-style donor-cell momentum
  advection with a MUSCL/van Albada limited face density. Each compressible
  branch carries one exit-face velocity built from its upstream node's density
  plus a slope-limited correction, and its momentum row advects the feeding
  branches' face velocities. A momentum row's sensitivity to its downwind
  density is then bounded by grid-smooth increments, so the expansion-shock
  roots do not exist and transonic solves converge from cold starts. Accuracy is
  second order on smooth profiles and first order at the sonic cell; choked
  mass flow lands within 2–6 % of the analytic value on the validation grids.
  Liquids, real fluids without `kineticEnergy`, species mixtures,
  junction-inlet branches and chain entrances keep the central form, which is
  exact for them because there is no Mach coupling.
- `"central"`: the endpoint form everywhere. Choked flow is within 1 % when the
  solve reaches the physical root, which needs a warm start on the physical
  branch. The second-law audit (`settings.transonicAdmissibility`, on by
  default) checks every converged ideal-gas branch against the entropy
  condition. Because a jump in a constant-area duct can satisfy that condition,
  the audit also rejects any subsonic-to-supersonic crossing that does not touch
  a strict area minimum, unless the downwind node is cooled or the passage widens
  there. On a violation it re-seeds and re-solves, and it reports unresolved
  violations in `SteadyResult.warnings`.

See [combustion.md](combustion.md) and the derivations in
`crates/core/src/solver/kernel.rs` and `crates/core/src/solver/admissibility.rs`.

> **Validity.** Without `kineticEnergy` these relations assume low-Mach flow.
> With it they extend to compressible duct flow up to and through choking,
> including seeded supersonic bells (section 4.1.4). See section 1.7.

#### 4.1.3 Fluid energy

Steady state fluxes upwinded enthalpy with no storage:

$$\sum_\text{in} \dot mh_\text{upwind} - \sum_\text{out} \dot mh_\text{node} + \dot Q_\text{in} = 0$$

The transient form stores internal energy:

$$\frac{d}{dt}(m u) = \sum_\text{in} \dot mh_\text{upwind} - \sum_\text{out} \dot mh_\text{node} + \dot Q_\text{in}$$

with $m = \rho V$, $u$ the specific internal energy, and $h$ the specific
enthalpy. $\dot Q_\text{in}$ collects the node `heatInput`, convective heat from
attached conductors, any branch heat delivered by a `heatedPipe`, the duty
of a `heatExchanger` whose stream leaves into the node (section 4.3.20), and
the shaft power of a pump, compressor or turbine whose outlet is the node
(sections 4.3.10, 4.3.23 and 4.3.24).

Storing $u$ and fluxing $h$ is what accounts for flow work. For an ideal gas,
$c_p - c_v = R$, which gives adiabatic blowdown cooling
($T \propto m^{\gamma-1}$) and adiabatic fill heating approaching
$\gamma T_\text{supply}$. For liquids $c_v = c_p$ and $dm/dt \approx 0$, so the
result equals a $c_p$ formulation. For real fluids $h(P,T)$ and $u(P,T)$ come
from the equation of state, so non-ideal cooling is captured: a nitrogen
blowdown from 10 MPa drops more than 20 K.

A node whose volume varies (section 4.5.3) does boundary work on its
surroundings:

$$\frac{d}{dt}(m u) = \sum_\text{in} \dot mh_\text{upwind} - \sum_\text{out} \dot mh_\text{node} + \dot Q_\text{in} - P\frac{dV}{dt}$$

The term applies to ideal-gas and real-fluid nodes. The analytic liquid models
set $h = u$, dropping $P/\rho$, and their balance drops $P\,dV/dt$ with it.

By default both forms flux _static_ enthalpy (section 1.7); the optional
stagnation-enthalpy form is described in section 4.1.4.

#### 4.1.4 Compressible duct flow (`kineticEnergy`)

`settings.kineticEnergy: true` (any fluid model, steady or transient; species
networks keep the segregated update) switches the energy equation to transport
_stagnation_ enthalpy,

$$h_0 = h + \tfrac12 v^2, \qquad v = \frac{\dot m}{\rho A},$$

so the kinetic-energy content of the stream is carried and static temperature
falls as the flow accelerates, conserving $T_0$ along an adiabatic duct. The
momentum equation's friction and acceleration terms are then evaluated at the
resulting static states; friction uses the harmonic mean of the endpoint static
densities, the correct integral weighting for a flow that accelerates along the
segment. An `orifice` or `valve` uses the density of its upstream node, the
state that enters the vena contracta, in every solve mode.

Together with `settings.momentumFlux`, this closes the quasi-1-D compressible
duct equations. A chain of `pipe` branches, with a constant `frictionFactor`
and, for nozzles, a linear taper through `diameterOut`, then reproduces:

- **Fanno flow**: friction-driven acceleration in an adiabatic constant-area
  duct, choking at $M = 1$ at the critical length;
- **Rayleigh flow**: thermal choking in a frictionless heated duct, with node
  `heatInput` supplying the wall heat;
- **combined friction and heat**, and **converging–diverging nozzles** with
  friction and heat transfer, from subsonic venturis to fully choked transonic
  operation with a supersonic bell (sections 1.7 and 7.7).

In this configuration the solver adds node enthalpies to the Newton system
alongside pressures and mass flows (the coupled `[P, ṁ, h]` system), which holds
near-sonic exit states that a segregated energy update cannot. Steady and
transient solves both use the coupled system, for real fluids and for every
analytic `kineticEnergy` network, with or without a reacting junction (see
[`combustion.md`](combustion.md)). Species-transport networks keep the
segregated update. Solved branches report a Mach number. Near-choked cases
benefit from grids clustered near the choke. Under the default
`momentumFluxScheme: "upwind"` they converge from cold starts. The `"central"`
scheme needs reasonable initial guesses, `branches[].initialMdot` plus node
pressure and temperature seeds on the physical branch, as GFSSP does (section
4.1.2).

`crates/core/tests/compressible_duct_flow.rs` verifies the capability against
analytic solutions in a recreation of the NASA GFSSP compressible-flow
verification paper (Bandyopadhyay and Majumdar, TFAWS 2007, NTRS 20070036728).
All five cases (Fanno, Rayleigh, combined, adiabatic nozzle, heated nozzle) match
an RK4 integration of the generalized 1-D compressible-flow ODE within the
paper's own 5 % band. This is analytic verification; it does not compare with
GFSSP output. `crates/core/tests/real_fluid_transonic.rs` verifies real-fluid
transonic flow: a CoolProp HEOS nitrogen choked CD nozzle matches an analytic
ideal-gas twin (same grid, same scheme, N₂'s R and γ) on mass flow to 0.17 %,
chokes within the upwind scheme's documented margin and reaches the same root
from a flat cold start.

#### 4.1.5 Solid energy and conjugate coupling

For each solid node, summing over attached conductors:

$$\sum \dot Q + \dot Q_\text{src} = 0 \qquad \text{(steady)}$$

$$\sum \dot Q + \dot Q_\text{src} + m c_p \frac{dT}{dt} = 0 \qquad \text{(transient)}$$

Conductor laws:

- **Conduction**: $\dot Q = \dfrac{kA}{L}\left(T_\text{from} - T_\text{to}\right)$
- **Convection**: $\dot Q = h_c A\left(T_\text{solid} - T_\text{fluid}\right)$
- **Radiation**: $\dot Q = \varepsilon \sigma A F\left(T_\text{from}^4 - T_\text{to}^4\right)$
- **Heat pipe**: $\dot Q = \min(G\,\Delta T, \dot Q_\max)$ (section 4.3.25)
- **Thermoelectric**: $\dot Q_c$ out of the cold node, $\dot Q_h$ into the hot node (section 4.3.26)

A phase-change solid node adds its latent heat to the storage term (section
4.3.27).

The thermal subsystem is solved by Newton–Raphson. Radiation contributes its
exact derivative $\partial \dot Q/\partial T = 4\varepsilon\sigma A F T^3$, which
matters for convergence because the fourth-power law is stiff. Fluid-solid
convection is coupled implicitly, as noted in section 3.5.

#### 4.1.6 Species transport and reacting flow

Species use operator splitting. Advective transport is upwinded in the outer
successive-substitution loop, like the enthalpy update. In a transient the
update is backward Euler and implicit in the composition of every internal
node at once: each species balances to the node mass balance of the step, and
the mass fractions sum to 1 without renormalization. Once per converged time
step, a node-local stiff chemistry sub-step integrates the Arrhenius source
terms with a first-order backward-difference method, dense Newton and adaptive
sub-stepping, and updates each internal node's composition and temperature.

A steady solve advects species and does not integrate reactions. Once per
outer iteration each internal node takes the flow-weighted composition of its
inflows, so a mixing node reports the mixed composition and the mixture
density, viscosity and specific heat follow it. A node without outflow keeps
its given composition. A steady model with `reactions` solves as inert
transport.

The species path is ideal-gas-only; validation rejects species with
`realFluid` or `incompressible`. It is separate from the CEA-coupled
reacting junction of section 3.9.2 and [`combustion.md`](combustion.md). The
first-order integrator handles small reaction sets but needs many small
sub-steps at tight tolerances. Large detailed mechanisms call for a higher-order
stiff method.

A `realMixture` node of $N$ components (section 3.9.3) is solved differently.
Its mass fractions $Y_1 \dots Y_{N-1}$ are Newton unknowns next to its
pressure and enthalpy, and $Y_N = 1 - \sum_{k<N} Y_k$, so the fractions sum to
1 by construction. Each free fraction has a species row, backward Euler in a
transient:

$$\sum_j q_j\,Y_{k,\text{up}(j)} - \frac{\rho V Y_k - \rho^n V^n Y_k^n}{\Delta t} = 0,$$

with $q_j$ the signed inflow of branch $j$ and $Y_{k,\text{up}}$ the upwind
composition: the node's own for an outflow, the upstream mixture node's, or 1
for the component a pure upstream node holds and 0 for the others. The state
$\rho(P, h, Y)$, $T(P, h, Y)$ comes from the mixture's $(P, h)$ flash at the
iterate's composition, so the mass, energy and species rows are coupled and the
Jacobian carries their exact derivatives with respect to $Y$. A Newton trial
that leaves the simplex $Y_k \ge 0$, $\sum Y_k = 1$ is replaced by its
Euclidean projection onto it (Held, Wolfe and Crowder 1974). A steady node
with outflow balances the species fluxes; one without outflow keeps its given
composition. A step converges only when every species of every mixture node
balances to the tolerance of the node's mass row. The adaptive step's error
estimate uses $P$ and $h$; the fractions enter it through them.

A component is present when a node of the mixture gives it in its initial
composition, a node of the pure component shares a branch with a node of the
mixture, or a two-zone tank's surface exchanges it. Any other component has no
unknown and no species row: its mass fraction is 0 exactly at every node and
every step, and the present components take the place of $Y_1 \dots Y_N$
above. A model that lists such a component gives the results of the same model
without it.

#### 4.1.7 Phase-selective outflow (`draw`)

A lumped two-phase node is a homogeneous mixture, and a branch leaving it
carries the node's $(P, h)$. A branch end with a `draw` carries one saturated
phase at the node pressure instead: $h_f(P)$, $\rho_f$, $T_\text{sat}$ and
$\mu_f$ for `liquid`, the $g$ values for `vapor`. The node's energy row
charges the outflow at that enthalpy, and the node it enters receives the
same stream:

$$\frac{d}{dt}(m u) = \sum_\text{in} \dot m h_\text{upwind} - \sum_\text{out} \dot m h_\text{node} - \sum_\text{draw} \dot m h_d + \dot Q_\text{in}$$

The node itself stays the equilibrium mixture. With a liquid draw a rigid
tank is the equilibrium tank model of Zimmerman, Waxman, Cantwell and Zilliac
(AIAA 2013-4045, doi:10.2514/6.2013-4045), and with a vapor draw a vented one. The momentum row,
an orifice or valve's homogeneous-equilibrium law, and the injector and nozzle
inlets read the drawn state. The Jacobian is analytic, with the
saturation-curve slopes $dh_f/dP$, $d\rho_f/dP$ and $dT_\text{sat}/dP$ from the
equation of state.

The requested phase may be missing. A node that is not two-phase feeds its
own state:

- A subcooled node feeds its liquid to a liquid draw, and a superheated node
  its vapor to a vapor draw: $h_d = \min(h, h_f)$ or $\max(h, h_g)$. The drawn
  state is continuous at $x = 0$ (liquid) and $x = 1$ (vapor).
- A step draws at most the mass of the phase its node holds at the start of
  the step, $(1 - x)m$ of liquid or $x m$ of vapor. If the drawing ends of a
  node would take more, $\sum \dot m\,\Delta t > m_s$, the fraction
  $m_s/(\sum \dot m\,\Delta t)$ of each stream is the saturated phase and the
  rest is the node mixture. The step that empties a tank of liquid therefore
  delivers the liquid it had and no more. After that the tank stays on the
  saturated-vapor line, and the outlet takes whatever condensate the expanding
  vapor forms. A step that would draw the pure phase across the jump from
  $h_f$ to $h_g$ has no solution, so this limit replaces the jump.
- A node with none of the phase at the start of a step, or at or above the
  critical pressure, feeds its own state.

Fluid entering a node through a drawing end carries the state of the node it
comes from. A steady node stores nothing, so whatever enters it leaves it, and
a steady solve ignores `draw`. Transient results report the stream of each
drawing branch as `drawnEnthalpy` and `drawnQuality`: 0 for saturated
liquid, 1 for saturated vapor, the node's quality when the end feeds the node
state. Both are NaN while the flow leaves through an end without a draw.

The tank does not stratify and its phases share one temperature. Liquid head
above the outlet is not modeled; use the node `position` for elevation. A
two-zone tank (section 4.5.5) separates the phases and carries the head.
Verification is in `crates/core/tests/phase_draw.rs`: a 5 L N₂O tank drained
of liquid at 0.3 kg/s and a heated tank vented of vapor follow an RK4
integration of the equilibrium tank ODE with first-order convergence in
$\Delta t$ (8.5e-5 and 7.5e-6 relative in pressure at $\Delta t$ = 0.025 s,
2e-7 and 1e-8 after Richardson extrapolation), at $T = T_\text{sat}(P)$, with
mass and energy closed at every step to 1e-11.

### 4.2 Equations of state

| Model              | Density                                            | Enthalpy                    | Notes                                                                                                            |
| ------------------ | -------------------------------------------------- | --------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `incompressible`   | $\rho = \text{const}$                              | $h = c_p T$                 | $\mu$ constant; `water` preset                                                                                   |
| `idealGas`         | $\rho = P/(RT)$                                    | $h = c_p T$                 | Custom `R`, `gamma`, `mu`, `cp` for He, CO₂, …; `air` preset                                                     |
| `expandableLiquid` | $\rho(T) = \rho_0\left[1 - \beta (T - T_0)\right]$ | $h = c_p T$                 | Enables buoyancy loops; `waterExpandable` preset uses $\rho_0 = 998$, $\beta = 2.07\times10^{-4}$, $T_0 = 293$ K |
| `realFluid`        | CoolProp $\rho(P,T)$                               | CoolProp $h(P,T)$, $u(P,T)$ | NIST-grade $\mu$, $c_p$, $c_v$; two-phase by HEM                                                                 |
| `incompCoolant`    | CoolProp INCOMP fit $\rho(T, x)$                   | $h(T, P)$ of the fits       | Heat-transfer fluids and aqueous solutions (glycols, brines); $\mu$, $c_p$, $k$ fits in $T$; liquid only        |
| `thermallyPerfectGas` | $\rho = P/(RT)$                                 | $h = \int_{298.15}^{T} c_p\,dT$ | $c_p(T)$ from the NASA polynomials; dry air or Jet-A lean products; Sutherland $\mu$, $k$                 |
| `realMixture`      | $\rho = \sum_k \rho_k$, $P = \sum_k p_k(\rho_k, T)$ | $h = \sum_k Y_k h_k(\rho_k, T)$ | Dalton's law at partial density $\rho_k = Y_k\rho$ on HEOS; Wilke $\mu$; named fluids only (section 3.9.3) |

A fluid spec is `{ model, preset?, params? }`. `preset` is a quick-select for
the analytic models (`water`, `air` or `waterExpandable`) and is not used by
`realFluid`. `params` supplies the constants of the chosen model. Every key is
optional except the names and concentration of `realFluid` and
`incompCoolant`. Unrecognized keys are ignored, except by `incompCoolant` and
`thermallyPerfectGas`, which reject them, and a matching `preset` overrides
`params` entirely.

| Model              | `params` keys                    | Meaning                                                                                                                            |
| ------------------ | -------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| `incompressible`   | `rho`, `mu`, `cp`                | Density kg/m³, dynamic viscosity Pa·s, specific heat J/(kg·K)                                                                      |
| `idealGas`         | `R`, `gamma`, `mu`, `cp`         | Specific gas constant J/(kg·K), ratio of specific heats, viscosity Pa·s, specific heat J/(kg·K) — this is how helium or CO₂ is set |
| `expandableLiquid` | `rho0`, `beta`, `T0`, `mu`, `cp` | Reference density kg/m³ at reference temperature `T0` K, volumetric expansion coefficient 1/K, viscosity, specific heat            |
| `realFluid`        | `fluidName`, `backend`           | Canonical CoolProp HEOS name or unambiguous alias; everything else comes from the equation of state. `backend`: `"tabular"` (default) or `"heos"`, see below |
| `incompCoolant`    | `fluidName`, `concentration`     | CoolProp INCOMP library name (`MEG`, `MPG`, `T66`, …; `INCOMP::` prefix optional) and, for a solution, its fraction in the fluid's basis |
| `thermallyPerfectGas` | `fuelAirRatio`, `fuel`        | Fuel–air mass ratio, 0 (dry air, default) to stoichiometric; `fuel`: `"jetA"` (default) |
| `realMixture`      | `components`, `mixingRule`       | Named `realFluid` entries mixed; `"dalton"` (default, the only rule) |

`fluidName` is the only way to select a real fluid; there is no `realFluid`
preset. The name is resolved through the alias canonicalization of
[`docs/fluid-catalogue.md`](fluid-catalogue.md).

**Real-fluid mixtures (`realMixture`).** Each component $k$ occupies the
whole volume at its partial density $\rho_k = Y_k\rho$ and the mixture
temperature, and its HEOS Helmholtz energy gives its partial pressure $p_k$,
enthalpy and entropy. Every property is the sum over components: no binary
interaction terms, so the rule is exact in the ideal-gas limit and in the pure
limit, and approximate where the components interact strongly, as dense
helium over a liquid does. Against GERG-2008 [67] on CoolProp's mixture
backend [13], over the same pure-fluid equations, the Dalton density deviates
by at most 2.8 % (He–N₂), 3.0 % (He–O₂) and 1.6 % (He–H₂, normal hydrogen) up to 50 bar, and
by 12 %, 14 % and 5.9 % at 200 bar, 250–350 K. In ullage over LN₂, LOX and
LH₂ up to 10 bar the deviation is at most 2.8 %, 1.3 % and 1.6 %. Dalton's
density is high where GERG-2008's cross second virial coefficient is
positive, which for these pairs holds above about 45 K, and low in He–H₂ at
20–40 K. A component whose partial state lies inside its dome contributes
its saturated mixture at that density (fog). The
$(P, h)$ state comes from a Newton flash in $(\ln\rho, T)$, converged to
1e-13 relative in density and enthalpy. A flash that does not converge from
its starting point, such as a compressed liquid reached from the gas side,
is solved along the isobar as the root in $T$ of $h(P, T) = h$, bracketed by
the components' temperature range. Viscosity is Wilke's rule (Wilke, J. Chem. Phys. 18:517,
1950), and 0 when a present component has no viscosity model. The sound
speed is the frozen-composition value, which an `orifice` fed by a mixture
with no component in its dome uses for its expansibility.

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

- `concentration` is a fraction (0.4 for 40 %) in the fluid's own basis: mass
  fraction for the `M…` solutions, volume fraction for `AEG`, `APG`, `AN`, `ZM`
  and the other commercial blends. **Setup → Fluids** and
  `fluids list --incomp` show each fluid's basis and range. It is required for a
  solution and rejected for a pure fluid. CoolProp's `"MPG-40%"` and
  `"MPG[0.4]"` spellings are accepted in `fluidName` instead, but not together
  with `concentration`. Other `params` keys are rejected.
- The fits are not extrapolated. Validation rejects node and boundary
  temperatures (schedule points included, and the 300 K default of a node
  without one) outside $[T_\text{min}, T_\text{max}]$ or below the freezing
  point of the solution, and pressures below the fluid's vapor pressure where it
  has one. A temperature less than 2 K above the freezing point is accepted with
  a warning (readiness checklist, CLI `warning:`). During iterations, states are
  clamped into the fit range.
- Viscosity and conductivity come from the fits. The `Food…` entries have no
  viscosity fit and run with $\mu = 0$, with a warning. Convection accepts
  `dittusBoelter` and `custom`; the boiling and chilldown correlations,
  `cavitatingVenturi` and node `quality` need a real fluid. There is no speed of
  sound.

**Thermally perfect gas (`thermallyPerfectGas`).** An ideal gas,
$P = \rho R T$, whose specific heat follows temperature. Each species has the
NASA Glenn 9-coefficient fit on two intervals, 200–1000 K and 1000–6000 K
(McBride, Zehe and Gordon, NASA/TP-2002-211556, coefficients from CEA's
`thermo.inp`, $R_u$ = 8.31451 J/(mol·K) as fitted):

$$\frac{c_p^\circ}{R} = a_1 T^{-2} + a_2 T^{-1} + a_3 + a_4 T + a_5 T^2 + a_6 T^3 + a_7 T^4,$$

and $h$ and $s^\circ$ are its exact integrals with the fit's constants $b_1$,
$b_2$. A mixture weights the per-mole coefficients by mole fraction and
divides by its molar mass, so $c_p$, $h$ and $s^\circ$ are mass-weighted sums.
The mixture adds the mixing entropy $-R\sum x_i \ln x_i$, and
$s = s^\circ(T) - R \ln(P/1\,\text{bar})$. Enthalpy is sensible:
$h(298.15\,\text{K}) = 0$ for every composition. $\gamma = c_p/(c_p - R)$ and
$a = \sqrt{\gamma R T}$ follow. Below 200 K and above 6000 K $c_p$ is held at
its end value and $h$, $s$ extend as its integrals.

- `fuelAirRatio: 0` is dry air, CEA's `Air` record: N₂ 0.78084, O₂ 0.209476,
  Ar 0.009365, CO₂ 0.000319 by mole, 28.9651 g/mol.
- `fuelAirRatio: f > 0` is the products of burning Jet-A (C₁₂H₂₃,
  167.311 g/mol) completely in that air: the fuel's carbon becomes CO₂, its
  hydrogen H₂O, and the O₂ they take is removed. Stoichiometric is
  $f$ = 0.068169. There is no dissociation, which is right for lean burners and
  wrong above about 2200 K.
- Viscosity and conductivity are Sutherland's law with air's constants for
  every composition (White, *Viscous Fluid Flow*, 3rd ed., Tables 1-2 and 1-3:
  $\mu_0$ = 1.716e-5 Pa·s, $S$ = 111 K; $k_0$ = 0.0241 W/(m·K), $S$ = 194 K;
  $T_0$ = 273 K).

The solver carries enthalpy for these nodes, as for a real fluid, and inverts
$T(h)$ by safeguarded Newton. A nozzle, turbine and compressor expand along
the exact isentrope $s(T_2, P_2) = s(T_1, P_1)$; the turbine and compressor
carry its derivative into the Jacobian. An orifice uses $\kappa = \gamma(T)$.
The air mixture reproduces NASA CEA's `Air` $c_p$, $h - h_{298}$ and $s$ to
1e-7 relative at 300–2000 K, and JANAF's ideal mixture of N₂, O₂, Ar and CO₂ to
0.03 % in $c_p$ and $h$ and 0.003 % in $s$
(`crates/core/tests/thermally_perfect_gas.rs`). A CEA frozen nozzle expansion
is reproduced to 0.002 % in $c^*$, exit velocity, Mach and pressure, where the
constant-$\gamma$ gas with CEA's chamber $\gamma$ is 6 % off in exit pressure
(`crates/core/tests/nozzle.rs`).

```json
"fluid": { "model": "thermallyPerfectGas" },
"fluids": { "products": { "model": "thermallyPerfectGas", "params": { "fuelAirRatio": 0.03 } } }
```

Real fluids are evaluated by `openflume-heos`, a pure-Rust implementation of
CoolProp's Helmholtz-energy (HEOS) backend with CoolProp's fluid data embedded,
verified against reference tables generated from CoolProp. There is nothing to
load or initialize. The 124-fluid catalog and its aliases are in
[`docs/fluid-catalogue.md`](fluid-catalogue.md); derivatives and performance are
in [`docs/real-fluid-performance.md`](real-fluid-performance.md).

**Property backend (`params.backend`).** Two backends evaluate the same
equations of state.

- `"tabular"` (default) answers each pressure–enthalpy state from bicubic tables
  built from HEOS on first use, in small tiles around the states a solve visits.
  A lookup costs 0.3–1.1 µs, against 4–40 µs for a Helmholtz flash. Outside the
  near-critical band the tables reproduce HEOS to about 1e-7 relative in
  temperature and density and 1e-6 in $c_p$, $\mu$ and $k$ (measured per fluid
  in
  [`docs/dev/tabular-backend.md`](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/tabular-backend.md)).
  HEOS answers, and counts, the states the tables do not serve: the
  near-critical band ($0.95\,P_{sat,max} \le P \le 1.05\,P_c$ around the
  critical enthalpy), cells HEOS cannot compute, states within a hair of the
  saturation curve and anything outside the tabulated range. Solved networks
  agree with HEOS to the bounds in `crates/core/tests/tabular_vs_heos.rs`.
  `openflume solve --diagnostics` reports how many property updates fell back to
  HEOS, and why.
- `"heos"` flashes the Helmholtz-energy equation of state at every call. Use it
  near the critical point (the tables hand that band to HEOS, but the joins at
  its edges are continuous only to the interpolation error), for reference
  checks against CoolProp or published property data, and when a result depends
  on quantities the tables do not hold: entropy, $c_v$, speed of sound and the
  second derivatives are evaluated by HEOS at the table's state, so they inherit
  its temperature and density error.

`openflume solve --backend heos|tabular` overrides the choice for every real
fluid of a run without editing the file.

**Two-phase (HEM).** Two-phase flow of real fluids uses the homogeneous
equilibrium model: liquid and vapor travel at the same velocity and are in
thermodynamic equilibrium at the local pressure. It has three parts.

- **Properties.** The mixture state is evaluated from pressure and enthalpy
  (`statePH`), because inside the dome $T$ is not an independent coordinate.
  Enthalpy fixes the quality $x$, and mixture density follows from the
  saturated-phase values.
- **Solution.** The network is solved with the coupled `[P, ṁ, h]` system, so
  nodal enthalpy is an unknown, not a lagged update. A node can then sit on the
  saturation line for many steps without oscillating across it.
- **Momentum.** `pipe`, `orifice` and `valve` use the HEM mixture density and
  the McAdams mixture viscosity, $1/\mu = x/\mu_g + (1-x)/\mu_f$, so the friction
  factor and Reynolds number stay defined and continuous through the dome.

Two-phase conjugate heat transfer uses the Miropolskii film-boiling correlation
(section 4.4). Section 1.7 states the limits of HEM; sections 8.2 and 8.4 give
its verification.

For branches with an elevation change, the solver averages upstream and
downstream density in the elevation head, which natural-circulation loops
driven by thermal expansion depend on.

### 4.3 Branch component relations

Unless noted, $v = \dot m/(\rho A)$ and the $\dot m|\dot m|$ form is used so that
the relation is smooth, correctly signed, and differentiable through zero flow.

#### 4.3.1 Pipe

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

#### 4.3.2 Orifice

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
$r_\ast=(2/(\kappa+1))^{\kappa/(\kappa-1)}$ the formula is evaluated at $r_\ast$,
and mass flow stops depending on back pressure: the orifice is choked. A model
that names `orificeCompressible` loads as this component. $\kappa$ is evaluated
once, at the upstream state, so the closure is an ideal-gas isentrope with that
exponent. That is accurate for gases. For a dense supercritical fluid $\kappa$
changes strongly along the expansion, and the closure over-predicts choked flow
(by a median 30 % against nitrogen nozzle data, section 8.4). For a liquid,
$\kappa$ is large, $Y \approx 1$, and the closure does not represent flashing.
A liquid jet through a sharp-edged orifice flashes downstream of the orifice,
and the closure at the real back pressure matches subcooled liquid-nitrogen
orifice data (section 8.4).

$\rho_\text{up}$ is the density of the upstream node. When that node is
two-phase ($0 < x < 1$) it has neither a single-phase density nor $\kappa$,
and the orifice uses the homogeneous-equilibrium (HEM) law on the real-fluid
isentrope through the upstream state $(P_\text{up}, h_\text{up}, s_\text{up})$:

$$\dot m = C_d A\, G(P_\text{down}), \qquad G(P) = \rho(P, s_\text{up})\sqrt{2\left(h_\text{up} - h(P, s_\text{up})\right)}$$

$G$ rises as $P_\text{down}$ falls until it reaches its maximum $G^\ast$ at the
critical pressure $P^\ast$. Below $P^\ast$ the flow is $C_d A\,G^\ast$ and no
longer depends on back pressure: the orifice is choked. At small $\Delta P$,
$G \to \sqrt{2\rho_\text{up}\Delta P}$, the Bernoulli law. HEM is the
equilibrium limit: the mixture flashes as fast as the pressure falls. It is
valid for a two-phase inlet in a restriction long enough for the phases to
stay near equilibrium. Henry and Fauske [66] model the departure from
equilibrium in nozzles, orifices and short tubes as a throat quality that
lags the equilibrium quality, at low inlet quality, and their model reduces
to HEM when the lag vanishes. A lagging quality keeps the mixture denser, so
$G^\ast$ is a lower bound for a short restriction at low inlet quality.
OpenFLUME's $G^\ast$ reproduces an independent HEM calculation to 10⁻⁶ on
the NASA nozzle data of section 8.4. The law needs a `realFluid`, or a
two-phase `realMixture` node (section 3.9.3); the
quality is the node's state at the start of the Newton solve. The reported
$\Delta P$ is $P_\text{from} - P_\text{to}$.

#### 4.3.3 Cavitating venturi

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

The recovery factor $r$ starts at different values depending on how the branch
is made. Omitting `recoveryFactor` gives the solver default 0.0, no diffuser
recovery. Placing the component in the editor sets 0.5. Set it explicitly.

The venturi requires `realFluid` or `realMixture`, for $P_v$; validation rejects it otherwise. A `realMixture` inlet takes the vapor pressure of its condensable component (section 3.9.3).

#### 4.3.4 Resistance

$$\Delta P = \frac{K\dot m |\dot m|}{2 \rho A^2}$$

#### 4.3.5 Custom resistance

`customResistance` takes the same relation with either a constant $K$ or a
table of $K(\mathrm{Re})$ pairs. The table form needs a `diameter` to form the
Reynolds number.

#### 4.3.6 Valve

Effective discharge area scales with position $p(t)$, optionally driven by a
schedule:

$$\Delta P = \frac{\dot m|\dot m|}{2\rho\left(C_d A p\right)_\text{eff}^2}, \qquad \left(C_d A p\right)_\text{eff} = \begin{cases} C_d A \max\left(p, \lambda\right) & \text{with } \texttt{leakage} = \lambda \\ pC_d A & \text{without} \end{cases}$$

$\rho$ is the density of the upstream node. A valve whose upstream node is
two-phase uses the homogeneous-equilibrium law of the orifice (section 4.3.2)
at its effective area $(C_d A p)_\text{eff}$, choked at the critical flux.

At $p = 0$ without `leakage` the valve is shut and passes no flow: its
momentum row is $\dot m = 0$ in place of the pressure balance. That row is
the $p \to 0$ limit of the orifice row multiplied by $p^2$, and a Newton step
does not depend on a constant row scale [65], so the Jacobian stays
non-singular as the valve closes and opens again.
The reported $\Delta P$ of a shut valve is the endpoint difference
$P_\text{from} - P_\text{to}$.

Set `leakage` to model real seat leakage from the seat leakage class or vendor
data: the closed-valve leak as a fraction $\lambda$ of the open $C_d A$ in
(0, 1). A closed valve then passes the fraction $\lambda$ of its open flow at
the same $\Delta P$, the way seat leakage is rated (ANSI/FCI 70-2-2013 gives
0.5 %, 0.1 % and 0.01 % of rated capacity for Classes II, III and IV). Below
the zero-flow threshold of 10⁻⁷ kg/s the solver uses the secant
$\Delta P = \dot m\,\dot m_0/(2\rho (C_dAp)_\text{eff}^2)$, which leaks less.

A node whose every path to a boundary node runs through shut valves has no
steady pressure: its mass balance is a sum of zero flows. A steady model with
such nodes is refused with a validation error that names the nodes and the
valves (**Closed valves … cut nodes … off from every boundary**). Open a valve,
set its `leakage`, or solve a transient, where the node's stored mass holds
its pressure. A transient model solved in steady mode is refused the same way.

#### 4.3.7 Check valve

Forward flow is an orifice; reverse flow meets the orifice law plus a very
large linear resistance:

$$\Delta P = \begin{cases} C\dot m^2 & \dot m \ge 0 \\ C\dot m|\dot m| + R_0\dot m & \dot m < 0 \end{cases}$$

with $C = 1/(2\rho C_d^2 A^2)$ and $R_0 = 10^{11}$ Pa/(kg/s). $R_0$ is a
numerical regularization and models no seat leakage. It lets $10^{-11}$ kg/s
through per pascal of reverse drop, which keeps the steady state of a dead leg
behind a blocking check valve unique: with exact blocking ($\dot m = 0$ for
any reverse drop) the pressure of that leg is undetermined, and whether the
valve blocks is known only at the solution. Any forward flow
is the orifice flow of the same $C_d A$, however small. $\Delta P(\dot m)$ is
continuous and increasing with a positive slope on both sides of zero flow, so
Newton iteration has one root and a non-singular Jacobian. Below the zero-flow
threshold $\dot m_0 = 10^{-7}$ kg/s the forward branch is the secant
$C\dot m_0\dot m$, as for every other branch.

#### 4.3.8 Dynamic check valve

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

$$\Delta P = \frac{\dot m|\dot m|}{2\rho\left(C_d A p\right)_\text{eff}^2}$$

with the effective area of `valve` (§4.3.6): $C_dA\max(p, \lambda)$ with
`leakage` $\lambda$, else $pC_dA$. A seated poppet ($x = 0$) without `leakage`
is shut and passes no flow, like a `valve` at $p = 0$, and a steady model in
which it cuts nodes off from every boundary is refused the same way.

The ODE is integrated once per accepted transient step (semi-implicit Euler)
with the pressure differential of the step just solved, never inside the Newton
solve. `position` is therefore constant at every trial iterate and
finite-difference perturbation, like `valve`'s `positionOverride`. This
one-step lag between the mechanical and fluid states is standard for lumped
valve-dynamics models. It can show one step of reverse-flow leakage just before
the valve slams shut, which real check valves also do. Steady solves, and the
first transient step, never advance the ODE, so `position` holds
`initialPosition`: a fixed-position valve. Run a transient to see opening lag,
slam-shut and chatter.

#### 4.3.9 Relief valve

Closed below the crack pressure, opening smoothly to the full-open pressure,
with the same reverse blocking as the check valve:

$$\left(C_d A\right)_\text{eff} = C_d A \cdot \text{smoothstep}\left(P_\text{crack}, P_\text{full}, \Delta P\right), \qquad \Delta P = \frac{\dot m |\dot m|}{2\rho \left(C_d A\right)_\text{eff}^2} + R(\dot m)\dot m$$

#### 4.3.10 Pump

Pressure _rise_ is interpolated from a curve of volumetric flow versus rise,
$Q = \dot m/\rho$, and returned as a negative drop:

$$\Delta P_\text{pump} = -\text{interp}(Q)$$

The curve must be monotonically decreasing in rise so that a unique operating
point exists.

**Work.** With the hydraulic power $H = Q\,\Delta P_\text{rise}$, sign
included, and $Q = \dot m/\rho_\text{up}$ at the node the flow leaves, the
pump absorbs the shaft power

$$\dot W = \begin{cases} H/\eta, & H \ge 0 \\ 0, & H < 0 \end{cases}$$

with `efficiency` $\eta$ (default 1). The density is the same as in the
momentum row. On a shaft $\dot W = \tau\omega$ (below), and inside the
locked-rotor blend the rise is its hydraulic part $w\,\Delta P_\text{rise}$.
$H < 0$ with the impeller turning forward is reverse flow against the rise,
or forward flow beyond free delivery, where the curve's rise is negative.
Both lie in the dissipation and braking regions of the four-quadrant
characteristic, where a pump absorbs shaft power and never delivers it
(Knapp, _Trans. ASME_ 59, 1937; Stepanoff 1957; Brennen 1994). A
single-quadrant curve gives no torque there, so the pump takes the
energy-safe lower bound: no torque either way. The braking torque of a real
pump is not modeled; a four-quadrant characteristic in Suter's form would
be the extension. The law is continuous at $H = 0$ with a kink in slope;
the Jacobian there takes the $H \ge 0$ branch.

$\dot W$ enters the energy row of the node the flow discharges into: the
outlet for forward flow, the inlet for reverse flow. How much of it depends
on the fluid model's enthalpy. The real-fluid, `incompCoolant`, ideal-gas and
thermally perfect models use the thermodynamic $h = u + P/\rho$, which
carries the flow work, so the fluid takes all of $\dot W$:
$|\dot m|\,\Delta h = \dot W$, and shaft and fluid work close exactly. For
$H < 0$ the enthalpy does not change across the pump, as across a valve. An
ideal pump raises $h$ by $\Delta P/\rho_\text{in}$, the reversible
steady-flow work $\int v\,dP$ at the inlet volume (Çengel and Boles,
_Thermodynamics: An Engineering Approach_, 9th ed., McGraw-Hill, 2019,
ch. 7), and $\eta < 1$ adds the dissipation. At $\eta = 1$ a 10 MPa rise
warms water from 300 K by 0.21 K, liquid oxygen from 90 K by 2.0 K and
liquid hydrogen from 20 K by 4.5 K ($\Delta h$ = 10.0, 8.75 and
140 kJ/kg). An isenthalpic outlet would be colder than the inlet in all
three. The analytic liquids (`incompressible`, `expandableLiquid`) use
$h = c_p T$, which drops $P/\rho$ (section 4.1.3). Only the dissipation
$\dot W - H$ heats them: $H(1/\eta - 1)$ for a pump doing work, so
$\Delta T = \Delta P\,(1/\eta - 1)/(\rho c_p)$ and no change at $\eta = 1$,
and $|H|$ for $H < 0$, the hydraulic power the fluid gives up. The tests
close shaft and fluid work for forward flow, reverse flow and negative rise,
check that reverse flow does not spin up an unpowered shaft, and check the
term's analytic Jacobian (`crates/core/tests/pump_work.rs`,
`crates/core/tests/analytic_jacobian.rs`).

**On a shaft.** A pump that is a member of a shaft (section 3.15) takes its
speed from the shaft and loads it with the torque
$\tau = \dot W/\omega$, where `efficiency` $\eta$ (default 1,
formula-bindable) is hydraulic over shaft power while the pump does work.
$\tau \ge 0$: the flow never drives the shaft. By the affinity
laws $\tau$ scales with $N^2$ at a fixed flow coefficient, and it is
finite at $\omega \to 0$. A shaft pump needs `ratedSpeed` and the
locked-rotor fields below, and a `pumpSpeed` controller may not also drive
it.

**Locked rotor.** The affinity-scaled rise vanishes at $N = 0$, so without
more a stopped pump would pass flow like an open pipe. A stopped impeller is
a flow resistance: at zero speed the four-quadrant characteristic of a pump
is a square law in the flow through the origin, for forward and reverse flow
(the complete characteristics of Stepanoff 1957 and Brennen 1994, references 47 and 48). With `lockedRotorK` $K_{lr}$
on the reference area `lockedRotorArea` $A$ (m², for example the suction
nozzle), the stopped pump drops

$$\Delta P_{lr} = \frac{K_{lr}\,\dot m\,|\dot m|}{2\rho A^2}$$

Below the speed ratio $r_b = 0.1$ the pump blends the two:

$$\Delta P = (1 - w)\,\Delta P_{lr} - w\,\Delta P_\text{rise}(Q, N),\qquad w = 3s^2 - 2s^3,\quad s = \frac{N}{r_b N_0}$$

The value and the first derivatives in $\dot m$ and $N$ are continuous: at
$N = 0$ the drop is $\Delta P_{lr}$ with zero slope in $N$, and at $r_b$ it
meets the affinity-scaled curve with matching slope. At and above $r_b$ the
pump evaluates the curve with the arithmetic of a pump without these fields.
$r_b$ is a numerical blending width, not a pump property; at $r_b$ the scaled
rise is 1 % of the rated rise. Reverse flow through a stopped or slow pump
meets the same resistance, with the sign of the flow. The locked-rotor loss
is dissipated in the casing and exerts no shaft torque; the hydraulic torque
fades out with $w$. A pump with these fields has an analytic Jacobian, and
one without keeps its finite-difference row.

No published default for $K_{lr}$ is general enough to ship: it depends on
the specific speed and the casing, and four-quadrant data at zero speed
exist only for particular pumps. The two fields are therefore required
wherever the speed can reach zero: on a shaft member and at `speed` 0. They
are optional on a pump driven by a `pumpSpeed` controller; without them a
controller that stops the pump leaves it passing flow freely. That case is
a warning, not an error: a `pumpSpeed` controller on a pump without the two
fields warns unless its `limits.min` is above 0, because nothing else bounds
a register or PID output away from zero. The warning appears in the
readiness checklist ("Check stopped pumps") and as a `warning:` line of the
CLI. No shipped example raises it; `electric-pump-feed-speed-ramp` clamps
its controller to [3000, 30 000] rpm, the range of its ramp. Both fields
are formula-bindable and need `ratedSpeed`. The tests check the closed form
at $N = 0$ in both directions, continuity of value and slope across the
blend, a shaft coast-down to rest that ends on the series flow of the
locked rotor and an orifice to $10^{-8}$, and the Jacobian against finite
differences (`crates/core/tests/pump_locked_rotor.rs`).

#### 4.3.11 Bend

An Idelchik/Crane-style loss coefficient plus arc friction:

$$K_\text{bend} = K_{90}\left(\frac{\theta}{90}\right)^{0.85}, \qquad K_\text{arc} = f\frac{L_\text{arc}}{D}, \qquad \Delta P = \frac{\left(K_\text{bend} + K_\text{arc}\right)\dot m|\dot m|}{2\rho A^2}$$

#### 4.3.12 Area change

Borda–Carnot sudden expansion and an empirical sudden-contraction coefficient,
direction-aware so that reversed flow swaps the inlet and outlet roles:

$$K_\text{exp} = \left(1 - \frac{A_\text{in}}{A_\text{out}}\right)^{2}, \qquad K_\text{con} = 0.5\left(1 - \frac{A_\text{out}}{A_\text{in}}\right)^{0.75}, \qquad \Delta P = \frac{K\dot m|\dot m|}{2\rho A_\text{ref}^2}$$

#### 4.3.13 Flow source

Imposes a mass flow rate whatever the pressure difference,
$\dot m = \dot m_\text{set}(t)$, optionally scheduled. Use it for a demand leg
or a metered feed. It imposes the flow however unreasonable the pressures it
takes.

#### 4.3.14 Regulator

An ideal regulator from `from` (inlet) to `to` (outlet) with three states.
It holds the outlet at the set point while it has authority and flow passes. It
locks up, with no flow, when the outlet is above the set point, and the outlet
pressure then follows whatever is downstream. When the supply cannot hold the
set point it is an orifice of `maxCdA`:

$$P_\text{out} - \text{softmin}\left(P_\text{eff}, P_\text{in} - \Delta P_\text{orifice}(\dot m)\right) = 0, \qquad P_\text{eff} = \max\left(P_\text{set}, P_\text{out} - P_\text{set}\frac{\dot m}{\dot m^*}\right)$$

with $\dot m^* = (C_dA)_\text{max}\sqrt{2\rho P_\text{set}}$. $P_\text{eff}$ is
the lockup condition: the row is the set-point row while
$P_\text{out} - P_\text{set} < P_\text{set}\,\dot m/\dot m^*$, and reduces to
$\dot m = 0$ above it. The regulator has no droop and no lockup band: it reopens
as soon as the outlet falls to the set point.

#### 4.3.15 Heated pipe

Identical hydraulics to `pipe`, plus convective heat transfer in
effectiveness-NTU form against a specified wall temperature:

$$\dot Q = \dot m c_p\varepsilon\left(T_\text{wall} - T_\text{in}\right), \qquad \varepsilon = 1 - \exp\left(-\frac{UA}{\dot m c_p}\right)$$

The law is the exact integral of
$\dot m\,\mathrm{d}h/\mathrm{d}x = (UA/L)(T_\text{wall} - T)$ along the pipe at the
inlet pressure (Incropera and DeWitt, _Fundamentals of Heat and Mass Transfer_,
section 8.3.3), with $T(h)$ taken piecewise:

- In a single-phase region $T$ is linear in $h$ at the slope
  $(\partial T/\partial h)_P = 1/c_p$ of the state the region starts from: the
  inlet, or the saturated liquid or vapor where the stream leaves the dome.
  Over that region the heat is the effectiveness-NTU law above. A stream that
  stays in its inlet region takes exactly that law.
- Inside the saturation dome the stream stays at $T_\text{sat}$ while the heat
  changes its quality, so $\mathrm{d}h/\mathrm{d}x$ is constant at
  $UA\,(T_\text{wall} - T_\text{sat})/(\dot m L)$ until the stream reaches the
  saturated vapor (or the saturated liquid when the wall is colder) or the pipe
  ends.
- A region ends where $h$ reaches the dome edge, and the next region continues
  from that saturated state over the rest of the length.

A subcooled liquid heated above $T_\text{sat}$ thus boils at the point where its
enthalpy reaches the saturated liquid, and can dry out and superheat. A
two-phase inlet that stays in the dome takes

$$\dot Q = UA\left(T_\text{wall} - T_\text{sat}\right)$$

and one that dries out within the pipe takes
$\dot m\,(h_g - h_\text{in})$ plus the vapor law from $T_\text{sat}$ at
$c_{p,g}$ over the remaining length. The heat is continuous where the inlet
crosses a dome edge, and it vanishes with the flow from any inlet: as
$\dot m \to 0$ the stream reaches the wall temperature within a vanishing
length, and $\dot Q \to \dot m\,(h_\infty - h_\text{in})$ with $h_\infty$ the
enthalpy where the last region's line meets $T_\text{wall}$. A stream whose
line reaches the dome edge below a wall colder than $T_\text{sat}$ would be
cooled back across the edge by the dome, and stays at the edge. At or above
the critical pressure the path has one region.

With `boilingModel: "miropolskii"` a real fluid whose inlet lies in its dome
takes the Miropolskii coefficient $h_c$ of section 4.4 at the inlet state in
place of $UA$, as $h_c \pi D L$, over the dome part of its path. The
single-phase parts, and a dome part entered from the liquid or the vapor, keep
$UA$. A heated pipe with a boiling model therefore still changes its heat
where a subcooled inlet becomes two-phase, by
$(h_c \pi D L - UA)(T_\text{wall} - T_\text{sat})$.

A `realMixture` stream with a single present component follows that
component's dome. A mixture of several present components has no dome edges:
its path has one region, and a stream whose components all lie inside their
domes, with no finite $c_p$, takes $UA\,(T_\text{wall} - T_\text{in})$.

The heat is delivered to the downstream node's energy balance. This is the
lightweight alternative to building an explicit solid node and conductor when the
wall temperature is known rather than solved.

#### 4.3.16 Pressure drop table

Pressure drop interpolated from tabulated $(\dot m, \Delta P)$ pairs, with at
least two points and strictly increasing mass flow. Outside the table, behavior
is set by `extrapolate`: `clamp` holds the end value, `linear` continues the end
slope. This is the standard way to enter vendor test data.

#### 4.3.17 User component

Executes a user-authored `pressure_drop(args)` and optional `heat(args)` (sandboxed
Rhai functions) from an entry in `componentLibrary` or from the local component
library on disk.
Callbacks receive scalar flow and state arguments plus a branch-scoped read-only
fluid accessor. There is no global registry, register access, async API,
persistent state, or dual-number derivative support, so these branches always
take finite-difference Jacobian entries. See
[`docs/usercode.md`](usercode.md).

#### 4.3.18 Rectangular channel

`rectChannel` is a straight channel of rectangular cross-section, width $w$ and
height $h$: the geometry of soft-lithography (PDMS), etched-glass and milled
microfluidic chips. Fully developed laminar flow uses the exact Fourier-series
solution of the rectangular-duct Poisson problem (White, _Viscous Fluid Flow_;
Bruus, _Theoretical Microfluidics_, eq. 3.56), summed to machine precision:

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

Microchannel flows (nL/min to µL/min) sit far below the $10^{-7}$ kg/s
zero-flow linearization threshold of the residual, so `rectChannel` and
`capillaryChannel` opt out of it (`exactNearZeroFlow`), and both start Newton
from $\dot m = 10^{-9}$ kg/s, not the network default of 0.1 kg/s.

#### 4.3.19 Capillary channel

`capillaryChannel` is a rectangular channel partly filled with liquid, the rest
gas. It is the building block of capillary-driven ("capillaric") circuits:
capillary filling, capillary pumps, stop (burst) valves, trigger valves and
air-trap detection. The network fluid must be `incompressible`; it is the
liquid. Gas is treated as incompressible and leaves through **dry** nodes, so one
volumetric flow $Q = \dot m/\rho$ runs through every branch, liquid or gas:
wherever liquid advances, it pushes the same volume of gas ahead of it.

**Momentum relation.** With liquid occupying length $s$ from the end it
entered by ($\sigma = +1$ for `from`, $-1$ for `to`):

$$P_\text{from} - P_\text{to} = R_\ell(s)\,Q + R_g(L-s)\,Q - \sigma P_\text{cap} + \rho g\,\Delta z\,\frac{s}{L}$$

$R_\ell$ is the `rectChannel` law with the network viscosity, $R_g$ the laminar
law with `gasViscosity` (default $1.81\times10^{-5}$ Pa·s). The Young–Laplace
capillary pressure of the meniscus, positive when it wicks liquid in, is

$$P_\text{cap} = \gamma\left[\frac{\cos\theta_\text{top} + \cos\theta_\text{bottom}}{h} + \frac{2\cos\theta_\text{sides}}{w}\right]$$

from `surfaceTension` $\gamma$ (default 0.072 N/m) and the advancing contact
angles in degrees (`contactAngle` for every wall, optionally overridden per
wall, for example a hydrophilic glass floor under a hydrophobic PDMS roof).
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
  from the channel's nodes, where $G_\text{th}$ is the driving-point conductance
  of the network linearized at the solved state:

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
- A front that reaches $s = L$ wets the exit node, unless a `stopValve`
  guards that end. Then it pins (`pinnedOutlet`) and **bursts** when
  $P_\text{wet} - P_\text{dry} - \rho g\Delta z \ge \Delta P_\text{burst}$. For
  sidewalls opening out at angle $\beta$ (`expansionAngle`, default 90°) while
  the roof and floor continue (Cho et al., _J. Colloid Interface Sci._ 306,
  2007):

  $$\Delta P_\text{burst} = -\gamma\left[\frac{\cos\theta_\text{top}+\cos\theta_\text{bottom}}{h} + \frac{2\cos\theta^*}{w}\right], \qquad \theta^* = \min(\theta_\text{sides}+\beta,\ 180°)$$

  Validation rejects a valve whose burst pressure is not positive (strongly
  wetting roof and floor defeat a planar expansion); `burstPressure`
  overrides the formula.

- When a node is wetted, every capillary channel at it reacts. A dry channel
  starts filling from it, or is `trapped` if its other end is already wet. A
  `pinnedOutlet` valve whose exit it is opens (a **trigger valve**,
  `triggered`). A channel whose meniscus was still advancing toward it is
  `trapped`: its gas cannot escape (`airTrapped`).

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

#### 4.3.20 Heat exchanger

`heatExchanger` couples two streams through one element. The branch that holds
it is **this** stream. `otherBranch` names the branch of the **other** stream,
which keeps its own component (pipe, resistance, valve, …). The two streams
can carry different fluids. This side's pressure drop is the `resistance`
relation of section 4.3.4, $\Delta P = K\dot m|\dot m|/(2\rho A^2)$ with `k` and
`area`.

**Duty.** With $C = |\dot m|\,c_p$ at each stream's inlet state, $C_\min$,
$C_\max$, $C_r = C_\min/C_\max$ and $\mathrm{NTU} = UA/C_\min$:

$$\dot Q_\text{this} = \varepsilon(\mathrm{NTU}, C_r)\,C_\min\left(T_\text{other,in} - T_\text{this,in}\right), \qquad \dot Q_\text{other} = -\dot Q_\text{this}$$

The inlet of each stream is its upstream node by the sign of $\dot m$. The duty
enters the energy row of each stream's outlet node. Validation requires an
internal node at each stream's drawn outlet. A stream whose flow reverses
into a boundary node at its drawn inlet has no energy row for the duty, and
the solve stops with an error that names the stream and the node. A stream
below $\dot m_0 = 10^{-12}$ kg/s is stagnant and carries no duty. The duty is
weighted by $3\tau^2 - 2\tau^3$, $\tau = |\dot m|/\dot m_0 - 1$, up to
$2\dot m_0$, so the Jacobian stays continuous. Without the cut-off a stream at
round-off flow reaches $\varepsilon = 1$ at an NTU near $10^{16}$. Both rows sit in the same
Newton system as the pressures, flows and enthalpies: a network with a heat
exchanger always solves the coupled $[P, \dot m, h]$ system of section 4.1.4,
with or without `kineticEnergy`. The coupling is therefore exact at every
iterate, and the solve converges at any NTU. Species networks are not
supported.

**Arrangements** (`arrangement`), from Incropera et al. (2007), Table 11.3,
with $g(y) = (1 - e^{-y})/y$:

| `arrangement`         | Relation                                                                                        |
| --------------------- | ----------------------------------------------------------------------------------------------- |
| `counterflow`         | $\varepsilon = \dfrac{1 - e^{-a}}{1 - C_r e^{-a}}$, $a = \mathrm{NTU}(1 - C_r)$; $\dfrac{\mathrm{NTU}}{1 + \mathrm{NTU}}$ at $C_r = 1$ |
| `parallelFlow`        | $\varepsilon = \dfrac{1 - e^{-\mathrm{NTU}(1 + C_r)}}{1 + C_r}$                                  |
| `crossflowUnmixed`    | Mason (1955): $\varepsilon = \dfrac{1}{C_r\mathrm{NTU}}\sum_{n\ge 0}\Big[1 - e^{-\mathrm{NTU}}\sum_{m\le n}\dfrac{\mathrm{NTU}^m}{m!}\Big]\Big[1 - e^{-C_r\mathrm{NTU}}\sum_{m\le n}\dfrac{(C_r\mathrm{NTU})^m}{m!}\Big]$ |
| `crossflowThisMixed`, `crossflowOtherMixed` | $C_\max$ mixed: $\varepsilon = \dfrac{1}{C_r}\left(1 - e^{-C_r(1 - e^{-\mathrm{NTU}})}\right)$; $C_\min$ mixed: $\varepsilon = 1 - e^{-(1 - e^{-C_r\mathrm{NTU}})/C_r}$ |

For the one-mixed crossflow arrangements the solver picks the relation from
which stream has $C_\min$. The code evaluates each relation through $g$, so the
removable singularities at $C_r \to 0$, $C_r = 1$ and $\mathrm{NTU} \to 0$ cost
no accuracy: the closed forms hold to rounding. Mason's series is summed to
$\mathrm{NTU} = 10^4$; above that $\varepsilon$ holds its value there, within
0.6 % of the limit 1 at $C_r = 1$. The arrangement refers to the drawn
directions (from → to on both branches). When exactly one stream runs
reversed, counterflow and parallel flow swap. A stream inside the two-phase
dome has no finite $c_p$ and acts as $C = \infty$ ($C_r = 0$).

**Segmented mode.** For counterflow and parallel flow, `segments` = $N$
replaces the lumped relation by the sub-heat-exchanger discretization of
Nellis and Klein (2009, sections 8.5.2 and 8.6.3). For a trial duty $\dot Q$
each zone moves $\dot Q/N$; the zone-boundary temperatures follow from each
stream's $(P_\text{in}, h)$ through its own fluid, and each zone needs
$UA_k = (\dot Q/N)/\mathrm{LMTD}_k$. The duty is the root of
$\sum_k UA_k(\dot Q) = UA$, found by a safeguarded Newton iteration bracketed
by the duty that brings either stream to the other's inlet temperature. Use it
where $c_p$ varies along the exchanger: cryogens, near-critical fluids, and a
stream that boils or condenses. With constant $c_p$ every zone's LMTD is exact,
so any $N$ reproduces the lumped result. The Jacobian of the implicitly defined
duty comes from the implicit function theorem,
$d\dot Q = -(\partial F/\partial\theta)\,d\theta\,/\,(\partial F/\partial \dot Q)$,
with both partials by dual numbers.

**Results.** `SteadyResult.heatExchangers`, keyed by the exchanger branch:
`duty` (hot to cold, W), `thisHeatRate`, `effectiveness` ($\dot Q/\dot Q_\max$),
`ntu` and `capacityRatio` (inlet $c_p$), inlet and outlet temperatures of both
streams, `approachTemperature` (the smallest hot-minus-cold difference: the
terminal approach in lumped mode, the zone pinch in segmented mode) and
`temperatureCross`. The editor shows the pairing on the canvas (section 6.4)
and plots **Exchanger duty**, **Effectiveness**, **NTU** and **Approach (K)**
as channels of the exchanger branch. A solve where the cold outlet leaves hotter than the hot
outlet warns: a single counterflow pass delivers that, a multipass or
shell-and-tube exchanger with the same UA does not.

**Checks.** `crates/core/tests/heat_exchanger.rs` holds every relation to its
printed closed form to 1e-13 relative (1e-12 for Mason's series), and the dual
derivatives to central differences. GFSSP Example 5 (section 7.9) solved with
one `heatExchanger` matches ε-NTU to 1e-10 and the published hot outlet to
0.02 K. At NTU ≈ 120 per segment the hand-built wall model of section 7.9 does
not converge, and the element does. The coupled Jacobian agrees with finite
differences entry by entry.

**Limitations.** `ua` is an input; no geometry-based UA. The exchanger holds no
fluid and no wall heat capacity: in a transient its duty is quasi-steady, and
the outlet nodes' volumes carry the storage. Segmented mode evaluates each
stream's properties at its inlet pressure.

#### 4.3.21 Injector

A two-phase injector orifice for self-pressurizing propellants such as N₂O and
CO₂. The flow law is the non-homogeneous non-equilibrium (NHNE) model of Dyer
et al. (AIAA 2007-5702, doi:10.2514/6.2007-5702), in the form corrected by
Solomon (MS report, Utah State University, 2011) and written by Waxman (PhD
thesis, Stanford University, 2014, eq. 2.76):

$$\dot m = C_d A \left[\frac{\kappa}{1+\kappa} G_\text{SPI} + \frac{1}{1+\kappa} G_\text{HEM}\right],\qquad \kappa = \sqrt{\frac{P_1 - P_2}{P_v - P_2}}$$

$$G_\text{SPI} = \sqrt{2\rho_1 (P_1 - P_2)},\qquad G_\text{HEM} = \rho_2\sqrt{2(h_1 - h_2)}$$

$P_1$, $h_1$, $\rho_1$ and $T_1$ are the upstream state, $P_2$ the downstream
pressure and $P_v = P_\text{sat}(T_1)$. $\rho_2$ and $h_2$ are the state at
$(P_2, s_1)$ on the HEOS isentrope through the inlet. $\kappa$ compares the
bubble-growth time with the liquid residence time: large $\kappa$ gives the
single-phase incompressible (SPI) flow, small $\kappa$ the homogeneous
equilibrium (HEM) flow. For $P_2 \ge P_v$, or $T_1$ at or above the critical
temperature, no vapor forms and the flow is SPI.

The HEM and Dyer fluxes have a maximum below $P_v$. The injector takes the
maximum of the flux over downstream pressures from $P_2$ to $\min(P_v, P_1)$
(to $P_1$ for HEM), found by golden-section search on the isentrope. Below
the critical pressure the flow is choked and does not depend on $P_2$.
`model` selects `dyer` (default), `spi` or `hem`; `spi` has no critical
flow. Reverse flow uses the same law from the higher-pressure end.

The injector requires `realFluid` or `realMixture`; a `realMixture` inlet takes the vapor pressure and critical temperature of its condensable component (section 3.9.3). The row has no analytic derivative, because
the isentrope and the critical-flow search are value-only flashes, so the
Jacobian patches it by finite differences (section 4.6.1). The inlet is the
upstream node state: a lumped two-phase tank node delivers its mixture
enthalpy and density. A branch with `"draw": { "from": "liquid" }` (section
4.1.7) feeds the injector or the line upstream of it saturated liquid from the
bottom of the tank.

**Validation.** Waxman, Zimmerman, Cantwell and Zilliac (AIAA 2013-3636, NTRS
20190001326) tabulate CO₂ flow through a 1.5 mm square-edged orifice (their
Table 3). With $C_d = 0.686$ fitted to the all-liquid test 5 through the SPI
law, the Dyer model predicts tests 1 to 4 within +0.5 % to +13.3 % of the
measured flow. Their reported Dyer accuracy is ±15 %. For N₂O through a 1.5 mm
rounded-inlet orifice at 4.85 MPa and 280 K they report $C_d \approx 0.77$ and
an effective discharge coefficient of about 0.6 at $\Delta P = 2.28$ MPa; the
model gives 0.611 (`crates/core/tests/injector.rs`).

#### 4.3.22 Nozzle

A converging–diverging rocket nozzle from a chamber (the upstream node) into
the ambient (the downstream node). Parameters are the throat area $A_t$,
the area ratio $\varepsilon = A_e/A_t \ge 1$, an optional discharge
coefficient $\zeta_d$ on the mass flow and an optional thrust efficiency
$\zeta_F$ on the thrust (both default 1, on (0, 1]). The relations are those
of the ideal rocket (Sutton and Biblarz, _Rocket Propulsion Elements_, 9th
ed., Wiley, 2017, ch. 3): one-dimensional, adiabatic, reversible flow of fixed
composition. The chamber node state is the stagnation state $p_0$, $T_0$; with
`kineticEnergy` on, nodes carry stagnation enthalpy, and with it off, the
chamber velocity is taken as negligible.

For an ideal gas (constant $\gamma$ and $R$, including the product gas of a
reacting junction):

$$\dot m^\ast = \zeta_d \frac{A_t p_0 \Gamma}{\sqrt{R T_0}},\qquad \Gamma = \sqrt{\gamma}\left(\frac{2}{\gamma+1}\right)^{(\gamma+1)/(2(\gamma-1))}$$

$$\varepsilon = \frac{1}{M_e}\left[\frac{2}{\gamma+1}\left(1 + \frac{\gamma-1}{2}M_e^2\right)\right]^{(\gamma+1)/(2(\gamma-1))},\qquad \frac{p_e}{p_0} = \left(1 + \frac{\gamma-1}{2}M_e^2\right)^{-\gamma/(\gamma-1)}$$

$$u_e = \sqrt{\frac{2\gamma}{\gamma-1} R T_0 \left[1 - \left(\frac{p_e}{p_0}\right)^{(\gamma-1)/\gamma}\right]}$$

$$F = \zeta_F\left[\dot m u_e + (p_e - p_a) A_e\right],\qquad I_{sp} = \frac{F}{\dot m g_0},\qquad c^\ast = \frac{p_0 A_t}{\dot m},\qquad C_F = \frac{F}{p_0 A_t}$$

with $g_0 = 9.80665$ m/s². For a real fluid the same balance runs along the
HEOS isentrope through the chamber state (frozen isentropic expansion), and
for a thermally perfect gas along its exact isentrope: the
throat is the maximum of the mass flux $G = \rho\sqrt{2(h_0 - h)}$, and the exit
pressure is the supersonic root of $A_e G(p_e) = A_t G^\ast$. Along the
isentrope $\partial G/\partial p = (u^2 - a^2)/(a^2 u)$, so the throat is the
sonic point $u = a$, found by Brent's method in $\ln p$. An isentrope that
enters the dome, where the equilibrium state has no speed of sound, takes a
golden-section search for the maximum instead. A convergent nozzle
($A_e/A_t = 1$) exits at the throat state.

The back pressure $p_a$ sets the regime (Anderson, _Modern Compressible
Flow_, 3rd ed., McGraw-Hill, 2003, ch. 5). Above the first critical pressure
$p_{c1}$, the subsonic isentropic solution with $M = 1$ at the throat, the
nozzle is a subsonic venturi (`subsonic`) and $\dot m$ follows from
$p_e = p_a$. Between $p_{c1}$ and $p_{c2}$, the pressure behind a normal
shock at the exit plane, a normal shock stands inside the divergent section
(`shockInNozzle`). The model has no shock capture: the mass flow is the
choked value, the thrust and exit state are not reported, and a steady solve
adds a warning. Below $p_{c2}$ the exit is supersonic, `overExpanded` for
$p_a > p_e$ and `underExpanded` for $p_a < p_e$. With $p_a$ above the
chamber pressure the flow runs backwards (`reverse`) and no performance is
reported. Flow separation in an
over-expanded nozzle is not modeled. For a real fluid, $p_{c2}$ uses the
ideal normal-shock ratio with $\kappa = a^2\rho/p$ at the exit, and a
two-phase exit has no Mach number or shock check.

The nozzle needs a compressible fluid (`idealGas`, `thermallyPerfectGas` or
`realFluid`). The ideal-gas row has an analytic Jacobian. The real-fluid and
thermally perfect rows are differentiated exactly too: the choked flow is a maximum, so its partials are those of $G$ at
fixed $p^\ast$, through $\partial s_0/\partial p_0 = -1/(\rho_0 T_0)$,
$\partial s_0/\partial h_0 = 1/T_0$ and, at fixed $p$,
$\partial h/\partial s = T$, $\partial \rho/\partial s = T\,\partial \rho/\partial h$. Results carry `nozzle` on each nozzle branch (steady) or a
per-step `nozzle` history (transient) with `regime`, `thrust`,
`specificImpulse`, `characteristicVelocity`, `thrustCoefficient`, `exitMach`,
`exitPressure` and `exitVelocity`. The t = 0 sample has no solved flow, since
the branch flow there is `initialMdot`, so it carries the regime and NaN
(`null` in JSON) for the rest.

**Verification.** For $\gamma = 1.4$ and $\varepsilon = 25$ the exit Mach
number is exactly 5, and the closed form gives $I_{sp} = 75.589$ s for
nitrogen at 300 K. The isentropic relations match NACA Report 1135 at $M = 3$.
Against NASA CEA 3.3.2 (frozen at the chamber) for pure N₂ at 800 K and for
LOX/RP-1 at O/F 2.3, both at 10 bar, the constant-$\gamma$ model run with
CEA's chamber $\gamma_s$ and molar mass agrees within 0.3 % on $c^\ast$ and
$u_e$ and within 1 % on vacuum $I_{sp}$. CEA's $\gamma$ rises along the
expansion, so its exit pressure is 6 % to 7 % lower and its exit Mach number
1 % to 2 % higher. Downstream of a CEA reacting junction, the emergent
$c^\ast = p_0 A_t/\dot m$ equals the ideal-gas $c^\ast$ of the junction's
product gas to 1e-6 (`crates/core/tests/nozzle.rs`).

#### 4.3.23 Turbine

A gas turbine stage or turbine from the inlet (`from`) node to the exhaust
(`to`) node. Its momentum row is a mass-flow law
$\dot m(p_\text{in}, T_\text{in}, \text{PR}, N)$ with
$\text{PR} = p_\text{in}/p_\text{out}$, the form of a published turbine map.
The inlet node state is the total state. Corrected quantities refer to the
map's reference state (default ISO 2533 sea level, 288.15 K and 101 325 Pa;
Saravanamuttoo et al. 2017, §4.6; Dixon and Hall 2014, ch. 1):

$$\theta = \frac{T_\text{in}}{T_\text{ref}},\qquad \delta = \frac{p_\text{in}}{p_\text{ref}},\qquad W_c = \frac{\dot m\sqrt\theta}{\delta},\qquad N_c = \frac{N}{\sqrt\theta}$$

**Map.** `map` tabulates corrected flow and isentropic efficiency on a grid
of corrected speed (`speeds`) and pressure ratio (`pressureRatios`), in map
units with the NPSS / NASA T-MATS scalers (Chapman et al. 2014):
$N_c = s_N N_\text{map}$, $W_c = s_W W_\text{map}$,
$\text{PR}_\text{map} = 1 + (\text{PR} - 1)/s_\text{PR}$ and
$\eta = s_\eta\,\eta_\text{map}$ (`speedScale`, `flowScale`,
`pressureRatioScale`, `efficiencyScale`, each default 1;
`referenceTemperature`, `referencePressure`). The map is interpolated by
tensor-product monotone piecewise-cubic Hermite interpolation (PCHIP;
Fritsch and Carlson 1980), first along each speed line and then across
speed lines. The interpolant is $C^1$, so the Newton Jacobian is continuous
inside the map, and it reproduces every map point. NPSS and T-MATS
interpolate linearly, so between map points the two differ by the curvature
of the map. `source` records the citation. Above the top speed line the top
line applies; below the lowest speed line the turbine keeps that line's flow
and torque, so its power falls linearly to zero with speed; below the first
pressure-ratio column the flow follows the Stodola ellipse through that
column to zero at PR = 1; beyond the last column each speed line continues
linearly and the efficiency holds its end value. Each of these sets
`outsideMap`.

**Without a map** `flowModel` (required) chooses the flow characteristic:

- `ellipse`, Stodola's ellipse law through one design point
  (`designMassFlow`, `designInletPressure`, `designInletTemperature`,
  `designPressureRatio`; Stodola 1927; Cooke 1985):
  $\dot m\sqrt{T_\text{in}}/p_\text{in} = K\sqrt{1 - \text{PR}^{-2}}$;
- `nozzle`, the choked flow of the stator throat `nozzleArea` with
  `dischargeCoefficient` (default 1): the ideal-rocket mass flow of section
  4.3.22 with area ratio 1, subsonic below the critical pressure ratio and
  choked (`choke` set) above it (Sutton and Biblarz 2017, §10.6).

Without a map the efficiency is `efficiency`, fixed. With `meanDiameter` $D$
and `designVelocityRatio` $\nu_\text{opt}$ it follows the blade-to-spouting
velocity ratio $\nu = U/c_0$, $U = \omega D/2$, $c_0 = \sqrt{2\Delta h_s}$,
along the Euler-work parabola of an impulse stage (Dixon and Hall 2014,
§4.5; Sutton and Biblarz 2017, §10.6):

$$\eta = \eta_\text{peak}\,\frac{\nu}{\nu_\text{opt}}\left(2 - \frac{\nu}{\nu_\text{opt}}\right)$$

so the torque $\tau = \dot m\,\eta_\text{peak}\,\Delta h_s\,(2 - \nu/\nu_\text{opt})\,D/(2 c_0 \nu_\text{opt})$
is finite at rest, the stall torque that starts a shaft. A fixed-efficiency
turbine has no torque at rest.

**Work.** The isentropic enthalpy drop $\Delta h_s$ from $p_\text{in}$ to
$p_\text{out}$ at the inlet entropy comes from the ideal-gas isentrope,
$c_p T_\text{in}\left(1 - \text{PR}^{-(\gamma-1)/\gamma}\right)$, or from the
HEOS $(p, s)$ flash for a real fluid, or from the exact isentrope of a
thermally perfect gas (section 4.2). The power extracted is
$\dot W = \dot m\,\eta\,\Delta h_s$ and leaves the energy row of the exhaust
node, so the exhaust total temperature is the turbine exit temperature; the
torque is $\dot W/\omega$. Reversed flow and $\text{PR} \le 1$ do no work.
The flow law always passes flow from the high-pressure side, so a turbine is
never driven as a compressor. Reversed flow throttles through it without an
enthalpy change, and a steady solve warns.
The rows have analytic Jacobians. For a real fluid,
$\partial \Delta h_s/\partial p_\text{out} = 1/\rho_\text{out}$ and the inlet
partials follow from $T\,ds = dh - dp/\rho$ at both ends; a thermally perfect
gas's isentrope is closed form in the dual scalar. The real-fluid nozzle flow
is differentiated as the nozzle's (section 4.3.22). A turbine needs a
compressible fluid (`idealGas`, `thermallyPerfectGas` or `realFluid`) and no
species.

The `speed` field (rpm, formula-bindable) is the operating speed; on a shaft
it is the initial speed and the shaft sets it. Results carry
`turbomachine` on the branch (steady) or a per-step history (transient):
`speed`, `correctedSpeed`, `correctedFlow`, `pressureRatio`, `efficiency`,
`power`, `torque`, `isentropicEnthalpyChange`, `outletTemperature`, `choke`
and `outsideMap`. At the t = 0 sample of a transient only `speed`,
`correctedSpeed` and `pressureRatio` are set; the quantities that need a
solved flow are NaN (`null` in JSON). A steady solve warns on an operating
point outside the map.

**Verification.** `crates/core/tests/turbomachinery.rs` checks the
ideal-gas isentrope and the turbine exit temperature against the closed
form, the reproduction of every map point, the $\delta/\sqrt\theta$ scaling of
the flow at a changed inlet state, the choked-nozzle flow against the
ideal-rocket formula, a real-fluid nitrogen turbine against the
ideal-gas turbine at low pressure, the energy closure of the network, and every turbine row's
Jacobian against central finite differences.

#### 4.3.24 Compressor

A compressor from the inlet (`from`) node to the delivery (`to`) node on a
`map` of β lines (R-lines): per corrected speed (`speeds`) and β (`betas`,
increasing from the surge end) the corrected flow (`flow`), the pressure
ratio (`pressureRatio`, decreasing along β) and the isentropic efficiency
(`efficiency`), with the same scalers and reference state as the turbine
map except $\text{PR} = 1 + s_\text{PR}(\text{PR}_\text{map} - 1)$
(Saravanamuttoo et al. 2017, §4.6; Chapman et al. 2014). The momentum row
finds β from $\text{PR}_\text{map}(N_\text{map}, \beta) = \text{PR}_\text{map}$
by a safeguarded regula falsi, with the exact derivative of the implicit
function, and closes
$\dot m = W_c(N_\text{map}, \beta)\,\delta/\sqrt\theta$. β lines keep the map
single-valued on the vertical, choked part of a speed line and on the flat
part near surge, where flow as a function of pressure ratio is not.

Beyond the map each speed line continues linearly in β: below the first β
line the point is past the surge line (`surge` set), above the last it is
choked (`choke` set). The efficiency holds its end value. Above the top
speed line the top line applies. Below the lowest speed line the compressor
follows the affinity laws of that line, $W_c \propto N$ and
$\text{PR} - 1 \propto N^2$ with $\eta$ held (Dixon and Hall 2014, §2.4), so
it reaches zero rise at rest. Each of these sets `outsideMap`. The
constant-speed surge margin is
$(\text{PR}_\text{surge} - \text{PR})/\text{PR}$ with
$\text{PR}_\text{surge}$ the first β line at the operating speed.

The power absorbed is $\dot W = \dot m\,\Delta h_s/\eta$ with the same
isentrope as the turbine; it enters the energy row of the delivery node,
so the delivery temperature rises by $\Delta h_s/(\eta c_p)$ for an ideal gas.
Below pressure ratio 1, which a map extrapolated past choke or a windmilling
machine reaches, $\Delta h_s < 0$ and $\Delta h_s/\eta$ would remove more
enthalpy than the isentrope allows. The compressor then expands the flow as a
turbine does, $\dot W = \dot m\,\eta\,\Delta h_s$ (the turbine isentropic
efficiency, Dixon and Hall 2014, §1.11): the outlet enthalpy lies between
the isentropic one and the inlet one, the outlet entropy rises, and the
machine delivers power to its shaft. A steady solve warns.
Results are those of the turbine plus `surgeMargin` and `surge`. A steady
solve warns on surge, choke and points outside the map. The tests check the
delivery temperature closed form, map reproduction, the affinity extension
below the map, the surge and choke flags, and the Jacobian. The editor's
default map is labelled parametric; maps for real machines should come from
a published source named in `source`.

#### 4.3.25 Heat-pipe conductor

`heatPipe` is a cylindrical capillary-driven heat pipe between two thermal
nodes. Below its governing transport limit it is a conductance $G$. At the
limit it carries $\dot Q_\max$ and no more:

$$\dot Q = \operatorname{sign}(\Delta T)\,\min\!\left(G\,|\Delta T|,\ \dot Q_\max\right), \qquad \Delta T = T_\text{from} - T_\text{to}$$

When `to` is the hotter node the pipe runs in reverse: the evaporator and
condenser lengths swap and the tilt changes sign. All properties are taken at
the vapor temperature $T_v = (T_\text{from} + T_\text{to})/2$. Saturation
properties of the working fluid come from CoolProp HEOS, sampled on a 1 K grid
from 1 K above the triple point to $0.95\,T_c$ and interpolated linearly.

**Limit blend.** The corner of the minimum is rounded so the heat rate has a
continuous slope. A kink there makes the thermal Newton iteration cycle
between the two branches. With $D = G\,|\Delta T|$ and
$w = 0.01\,\dot Q_\max$, the magnitude of $\dot Q$ is $D$ for
$D \le \dot Q_\max - w$ and $\dot Q_\max$ for $D \ge \dot Q_\max + w$.
Between the two it is

$$|\dot Q| = \dot Q_\max - \frac{(D - \dot Q_\max - w)^2}{4w}$$

which matches both lines in value and slope at the band edges. The blend lies
below the minimum by at most $w/4$, 0.25 % of $\dot Q_\max$, at
$D = \dot Q_\max$. The band scales with $\dot Q_\max$ and has no floor. A
reversed pipe tilted against gravity has $\dot Q_\max = 0$, its band is empty,
and it carries no heat at $\Delta T = 0$. `limitMargin` and `atLimit` use the
unblended $D$ and $\dot Q_\max$. `atLimit` is true when $D \ge \dot Q_\max$.

**Geometry.** $r_o$ is half the outer diameter, $r_i = r_o - t_w$ and
$r_v = r_i - t_\text{wick}$. $L_e$, $L_a$ and $L_c$ are the section lengths,
$L_\text{eff} = L_e/2 + L_a + L_c/2$ and $L_t = L_e + L_a + L_c$.
$A_v = \pi r_v^2$ and $A_w = \pi(r_i^2 - r_v^2)$.

**Conductance.** The series resistance network of Reay, Kew and McGlen (2014,
ch. 2) and Faghri (2016, ch. 4), for $N$ = `count` pipes in parallel:

$$R_w = \frac{\ln(r_o/r_i)}{2\pi k_w}\left(\frac{1}{L_e} + \frac{1}{L_c}\right), \qquad R_\text{wick} = \frac{\ln(r_i/r_v)}{2\pi k_\text{eff}}\left(\frac{1}{L_e} + \frac{1}{L_c}\right)$$

$$R_v = \frac{8\,\mu_v L_\text{eff}\,T_v}{\pi r_v^4 \rho_v^2 h_{fg}^2}, \qquad G = \frac{N}{R_w + R_\text{wick} + R_v}$$

$R_v$ is the laminar vapor pressure drop turned into a temperature drop by the
Clausius–Clapeyron relation. The model neglects the evaporation and
condensation interface resistances and axial conduction in the wall.

**Limits.** Each is per pipe and is multiplied by $N$. $\dot Q_\max$ is the
smallest. The result names it as `governingLimit` and reports
`limitMargin` $= 1 - \min(D, \dot Q_\max)/\dot Q_\max$, which is 0 at the limit.

- Capillary (Chi 1976, ch. 2). The pumping head balances the liquid and vapor
  drops and gravity, with tilt $\psi$:
  $\dfrac{2\sigma}{r_\text{eff}} = \dot Q\left(\dfrac{\mu_l L_\text{eff}}{\rho_l K A_w h_{fg}} + \dfrac{8\mu_v L_\text{eff}}{\pi r_v^4 \rho_v h_{fg}}\right) + \rho_l g\left(L_t \sin\psi + 2 r_v\cos\psi\right)$.
  The limit is 0 when gravity exceeds the capillary head.
- Sonic (Busse 1973): $\dot Q_s = 0.474\,A_v h_{fg}\sqrt{\rho_v P_v}$.
- Viscous (Busse 1973): $\dot Q_\text{vis} = \dfrac{A_v r_v^2 h_{fg}\rho_v P_v}{16\,\mu_v L_\text{eff}}$.
- Entrainment (Faghri 2016, ch. 4): $\dot Q_e = A_v h_{fg}\sqrt{\dfrac{\sigma\rho_v}{2 r_{h,w}}}$.
- Boiling (Chi 1976): $\dot Q_b = \dfrac{2\pi L_e k_\text{eff} T_v}{h_{fg}\rho_v \ln(r_i/r_v)}\left(\dfrac{2\sigma}{r_n} - \dfrac{2\sigma}{r_\text{eff}}\right)$,
  with nucleation radius $r_n$ (default $2.54\times10^{-7}$ m, Chi 1976).

**Wicks** (Chi 1976, ch. 2):

| `wickType`       | Porosity $\varepsilon$     | Permeability $K$                                   | $r_\text{eff}$ | $r_{h,w}$       | $k_\text{eff}$ |
| ---------------- | -------------------------- | -------------------------------------------------- | -------------- | --------------- | -------------- |
| `screen`         | $1 - 1.05\pi N_m d/4$      | $\dfrac{d^2\varepsilon^3}{122(1-\varepsilon)^2}$   | $1/(2N_m)$     | $(1/N_m - d)/2$ | $k_l\dfrac{(k_l + k_s) - (1-\varepsilon)(k_l - k_s)}{(k_l + k_s) + (1-\varepsilon)(k_l - k_s)}$ |
| `sinteredPowder` | given                      | $\dfrac{d^2\varepsilon^3}{150(1-\varepsilon)^2}$ (Blake–Kozeny) | $0.21\,d$ | $r_\text{eff}$ | $k_s\dfrac{2 + k_l/k_s - 2\varepsilon(1 - k_l/k_s)}{2 + k_l/k_s + \varepsilon(1 - k_l/k_s)}$ (Maxwell) |
| `custom`         | —                          | given                                              | given          | $r_\text{eff}$  | given          |

$N_m$ is the mesh number and $d$ the wire or particle diameter. Maxwell's
relation assumes isolated particles. A sintered wick has contacts between
particles, so the measured $k_\text{eff}$ can differ; use a `custom` wick when
you have the measured value.

**Checks.** `crates/core/tests/thermal_components.rs` checks the conductance
and limits against a hand calculation to 1e-12. The entrainment limit matches
the worked example of the _Heat Pipe Design Handbook_ (B&K Engineering 1979,
NTRS 19810065690, §5.3.4) within 0.3 % after scaling for property data. The
handbook's sonic limit follows Levy's form, which the test reproduces within
1 %. Busse's form, used here, gives 12.6 % less. Reversal is symmetric, and the
analytic Jacobian matches central differences. The blend stays within $w/4$ of
the minimum and is C¹ at the band edges. The heat rate passes through 0 at
$\Delta T = 0$ from both sides. The cold-plate example converges on its
capillary limit and with its demand inside the band.

**Solution.** With a heat pipe or a phase-change node in the network, the
thermal Newton iteration backtracks on the residual norm. On the capped branch
the heat rate depends on $T_v$ alone, so the Newton step carries no information
about $\Delta T$ and can push a pipe through $\Delta T = 0$ onto its reversed
limit. The step stops where a pipe reverses, which puts it on its conductance
branch for the next iteration. Other networks take the full Newton
step.

**Scope.** The model has no variable-conductance (gas-loaded) mode, no
loop heat pipes and no start-up from a frozen state.

#### 4.3.26 Thermoelectric conductor

`thermoelectric` is a Peltier module with `from` the cold side ($T_c$) and
`to` the hot side ($T_h$). It uses the ideal equations of Ioffe (1957), in the
notation of Lee (2016), with the module Seebeck coefficient $\alpha$,
electrical resistance $R$ and thermal conductance $K$ constant in temperature:

$$\dot Q_c = \alpha I T_c - \tfrac12 I^2 R - K(T_h - T_c), \qquad \dot Q_h = \alpha I T_h + \tfrac12 I^2 R - K(T_h - T_c)$$

$$P = \dot Q_h - \dot Q_c = \alpha I (T_h - T_c) + I^2 R, \qquad V = \alpha(T_h - T_c) + I R, \qquad \mathrm{COP} = \dot Q_c / P$$

$\dot Q_c$ leaves the cold node and $\dot Q_h$ enters the hot node, so the
electrical power appears as heat on the hot side. `count` multiplies every
heat rate and the power. The model omits the Thomson effect, which Lee (2013)
shows is small for commercial modules.

**Ratings.** Vendor data convert to $\alpha$, $R$ and $K$ by the
effective-material-property method of Weera, Lee and Attar (2020), at the
rated hot-side temperature $T_h$:

$$\alpha = \frac{V_\max}{T_h}, \qquad R = \frac{(T_h - \Delta T_\max)\,V_\max}{T_h I_\max}, \qquad K = \frac{(T_h - \Delta T_\max)\,V_\max I_\max}{2\,T_h\,\Delta T_\max}$$

**Checks.** The tests check the equations against a hand calculation, the
ratings conversion in both directions, and the network energy balance
$\dot Q_h = \dot Q_c + P$. For the Thermonamic TEC1-12706 datasheet
($T_h$ = 27 °C, $\Delta T_\max$ = 70 K, $V_\max$ = 16.0 V, $I_\max$ = 6.1 A),
the conversion gives $R$ = 2.01 Ω, inside the datasheet's 1.8–2.2 Ω, and
$\dot Q_{c,\max}$ = 60.2 W against the listed 61.4 W (−2.0 %).

#### 4.3.27 Phase-change solid nodes

A solid node with `phaseChange` melts over the range
$[T_m - \Delta T_m/2,\ T_m + \Delta T_m/2]$. Its specific enthalpy is

$$h(T) = \int c_p\,dT + L\,f(T), \qquad x = \frac{T - T_m}{\Delta T_m} + \frac12$$

with latent heat $L$ and melt fraction $f$. $f$ rises linearly from 0 to 1
across the range, $f = x$. Its two corners are rounded by the quadratic blend
of the heat-pipe limit (section 4.3.23), with half-width $b = 0.01$ in $x$:
$f = (x + b)^2/(4b)$ for $|x| < b$ and $f = 1 - (1 + b - x)^2/(4b)$ for
$|x - 1| < b$. $f$ and $h$ have continuous slopes, so the thermal Newton
iteration does not cycle across a corner. $f$ is 0 below
$T_m - 0.51\,\Delta T_m$ and 1 above $T_m + 0.51\,\Delta T_m$, and the latent
heat across the transition is exactly $L$. Inside a band $f$ differs from the
linear ramp by at most 0.0025, above it at the solidus and below it at the
liquidus. A node whose enthalpy falls in a band sits at most
$0.02\,\Delta T_m$ from the temperature of the linear ramp. Elsewhere
temperature and melt fraction are those of the linear ramp. The transient storage term is
$m\,[h(T) - h(T_\text{old})]/\Delta t$. The latent heat crossed in a step is
therefore exact at any step size; an apparent-heat-capacity spike can step
over the range and lose it. This is the enthalpy method of Voller and Cross
(1981) applied to a lumped node. In steady state the latent heat drops out,
and the node reports the melt fraction of its temperature.

**Checks.** The tests compare a node melting under constant heat input with
the closed form at $\Delta t$ = 10 s and 1500 s, to 1e-6 K. They check the
blended melt fraction and its slope against the closed form.

### 4.4 Convection correlations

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
that state, so it works across a chilldown, where nodes pass through the dome.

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

#### 4.4.1 Closure fluid state in transients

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

The price is an $O(\Delta t)$ lag in the response of $h$ to the fluid state, a
first-order splitting error of the same order as the backward-Euler time
discretization, and sometimes larger. On a 7 m LN₂ chilldown line (10 segments,
a custom $h$ with a dry-out taper) the wall-temperature histories of the lagged
run differ from the default mode by 0.53 K RMS at `dt` = 0.25 s and by 0.27 K at
0.125 s (largest 15 K and 7.2 K, at the inlet wall as the quench front passes),
while halving `dt` in the default mode moves them by 0.09 K. Compare a lagged
run at two step sizes before relying on it. The setting is a modeling choice. In
the default mode, a step that runs to the cap shows that the closure feeds back
on the iterate; the lagged mode accepts the lag to remove that feedback.

`settings.maxOuterIterations` (default 1000, a positive integer) caps the outer
coupling iterations of one step attempt. It is a safety net. A step that
reaches it returns its lowest-residual outer iterate and is certified only if
that iterate meets the convergence bar. Fixed-step results report the outer
iterations of every step in `stepOuterIterations` (summed over the step's
retries, like `stepNewtonIterations`), and every transient result reports in
`outerCapSteps` how many steps (adaptive: candidate solves) ran an attempt to
the cap.

### 4.5 Transient momentum and trapped gas

#### 4.5.1 Fluid inertia

Pipe branches may carry the unsteady inertia term:

$$\Delta P = \Delta P_\text{friction} + \frac{L}{A}\frac{d\dot m}{dt}$$

Enable it with `inertia: true` on a `pipe` component. Use it whenever mass flow
is expected to change appreciably within one time step: rapid valve closure,
pump trip, entrapped-air compression. For slow thermal transients over minutes or
hours, the quasi-steady default is sufficient and cheaper. This lumped term
captures bulk surge only; there is no distributed wave equation (section 1.7).

#### 4.5.2 Trapped-gas cushion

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

#### 4.5.3 Variable-volume nodes and interfaces

The volume of an internal node is a state when its wall is compliant or an
interface bounds it:

$$V_i = V_{i,0} + C_i\,(P_i - P_{i,0}) + \sum_k s_{ik} A_k\,(x_k - x_{k,0})$$

$C_i$ is the node `compliance` [m³/Pa] and $P_{i,0}$ its initial pressure.
$s_{ik} = +1$ when node $i$ is interface $k$'s `from` node and $-1$ when it is
the `to` node, so the two chambers of an interface trade volume one for one and
their total is conserved. For a liquid line of diameter $D$ and wall thickness
$e$, $C = V\,(1/K + D/(E e))$ with bulk modulus $K$ and wall Young's modulus
$E$, which gives the Korteweg wave speed $a = 1/\sqrt{\rho\,C/V}$ (Wylie and
Streeter 1993, ch. 2). Mass storage and boundary work follow from $V_i$
(sections 4.1.1 and 4.1.3).

Each interface adds the unknown $x_k$ and a force balance. The net force in
$+x$ is

$$F = (P_\text{from} - P_\text{to} - \Delta P_d)\,A - F_0 - k\,(x - x_0) - c\,v - F_c\frac{v}{\sqrt{v^2 + v_s^2}}$$

with `pressureDifference` $\Delta P_d$, `preload` $F_0$, `springRate` $k$,
`damping` $c$, `frictionForce` $F_c$ and `frictionVelocity` $v_s$. The smooth
friction law replaces $\operatorname{sign}(v)$ and carries 99.5 % of $F_c$ at
$|v| = 10\,v_s$. A piston uses every term but $\Delta P_d$, a bellows drops the
friction, and a diaphragm is massless with $F = (P_\text{from} - P_\text{to} -
\Delta P_d)A$. Backward Euler gives $v = (x - x^\text{prev})/\Delta t$ and the
row, in pascals,

$$\phi = \frac{1}{A}\left[m\,\frac{v - v^\text{prev}}{\Delta t} - F\right] = 0$$

A massless interface reduces to $F = 0$. In a steady solve $v = 0$ and the
friction drops out.

The hard stops make the row a complementarity problem: $\phi = 0$ with
$x_\text{min} < x < x_\text{max}$, or $x$ on a stop with the stop pushing back.
The solver writes it in the min–max form

$$x - \operatorname{mid}\left(x_\text{min},\ x - \phi/K_s,\ x_\text{max}\right) = 0$$

(Facchinei and Pang 2003, §1.5), which is piecewise smooth and solved by the
same Newton iteration as the rest of the network. $K_s = p_\text{ref}/L_s +
k/A + m/(A\,\Delta t^2) + c/(A\,\Delta t)$ scales the row to the stroke $L_s$,
with $p_\text{ref}$ the largest of the two initial chamber pressures and 1 bar.
The impact is inelastic: the velocity carried into the next step is zero. On a
stop the reported `stopForce` is the contact force $\phi A$ in $+x$, and
`bottomedOut` is set when $x$ is within $10^{-9} L_s$ of a stop with the stop
pushing back.

A steady solve fixes the position by the force balance. A chamber with no
branch is sealed: its mass row holds its initial mass, $\rho V = m_0$, at its
initial temperature, so a gas precharge compresses isothermally to the
equilibrium. The Newton system appends one displacement column per interface
after the node and branch columns (section 4.6.1); the Jacobian columns are
analytic. Line search and the trust region project trial positions onto the
stroke.

**Checks.** `crates/core/tests/interfaces.rs` holds the closed-form checks:

- A free piston of mass $m$ on a gas spring oscillates at
  $\omega = \sqrt{\gamma P A^2/(V m)}$, from linearizing $PV^\gamma$ about the
  equilibrium. The solved period matches within 0.2 %.
- Over a cycle the kinetic energy, the gas internal energy and the work against
  the ambient side sum to their initial value within $10^{-6}$ of the peak
  kinetic energy.
- Slow compression through a massless interface follows $P V^\gamma$ and
  $T V^{\gamma-1}$ (adiabatic, within 5·10⁻⁴) or takes $P_1 V_1 \ln(V_1/V_2)$
  of work (isothermal through a convection tie to an ambient, within 10⁻³).
- A compliant node fed at a constant $\dot m$ rises at $\dot m/(\rho C)$.
- The analytic Jacobian matches finite differences on an ideal-gas and a
  real-fluid (HEOS) network.

#### 4.5.4 Shafts

Each member $i$ applies a torque $\tau_i$ to its shaft at its own speed
$g_i \omega$: a turbine drives it ($\tau = \dot W/\omega$, section 4.3.23), a
compressor and a pump load it (sections 4.3.24 and 4.3.10). The shaft speed
$\omega$ obeys

$$I\,\frac{d\omega}{dt} = \sum_i g_i \tau_i + \tau_m - \tau_f\,\mathrm{sgn}\,\omega - c\,\omega$$

with inertia $I$, motor torque $\tau_m$, friction torque $\tau_f$ and
damping $c$. The speed is not an unknown of the Newton system: members read
it as frozen component state, so the residual keeps its layout and a network
without shafts is unchanged.

**Transient.** After each accepted step the speed advances from the torques
of the solved state, implicit in the viscous loss:

$$\omega_{n+1} = \max\!\left(0,\ \frac{\omega_n + \Delta t\,(\textstyle\sum g_i\tau_i + \tau_m - \tau_f)/I}{1 + \Delta t\,c/I}\right)$$

A shaft at rest stays at rest while its drive does not exceed $\tau_f$, so
friction does not reverse it. The speed takes part in the adaptive
step-doubling snapshot and in its error norm, like the other dynamic
component states. The coupling is explicit in the torques: with step
$\Delta t$ it is accurate while $\Delta t$ is small against the spin-up time
constant $I\,\omega/|\partial\tau_\text{net}/\partial\omega|$.

**Steady.** The network is solved at fixed shaft speeds, and an outer
iteration drives every shaft's net torque to zero: a secant step per shaft,
regula falsi once the root is bracketed, bisection when the step leaves the
bracket, each network solve warm-started from the last. The balance is
reached when $|\tau_\text{net}|$ is below $10^{-8}$ times the sum of the
torque magnitudes. The search is capped at ten times the shaft's reference
speed (the largest member speed); a shaft that still accelerates there has
no balance (a runaway), and the solve reports `converged: false` with a
warning, as it does after 60 network solves without a balance. A shaft
whose drive cannot overcome friction at rest is balanced at rest. The
transient spin-up and the steady balance of the same network agree
(`crates/core/tests/examples.rs`, cold-gas turbopump).

#### 4.5.5 Two-zone tanks

The liquid zone $L$ and the ullage $U$ of a tank are joined by a massless
flat interface whose displacement $x$ is the change of the liquid volume:
$V_L = V_{L,0} + x$, $V_U = V_{U,0} - x$. It is the interface of
section 4.5.3 with no pressure difference, so its row holds $P_L = P_U$
and both energy rows carry the boundary work $-P\,dV/dt$. Its stops are
the upper fill limit and the empty tank. This is the FLAT interface of
SINDA/FLUINT twinned tanks.

**Surface exchange.** The surface is at $T_s = T_\text{sat}(P_U)$. Each
zone exchanges heat with it over the surface area $A_i$:

$$q_v = h_v A_i (T_U - T_s), \qquad q_l = h_l A_i (T_L - T_s)$$

with $h_v$ and $h_l$ the sides' constants or their natural-convection
coefficients (below). The surface stores nothing, so the evaporation rate (negative for
condensation) is

$$\dot m_i\,(h_{g,s} - h_{f,s}) = q_v + q_l$$

with the saturated enthalpies at $P_U$.

**Separation.** Two complementarity flows keep each zone on its side of the
dome. With the extended quality $x = (h - h_f)/(h_g - h_f)$, negative for
subcooled liquid and above 1 for superheated vapor:

- separation $\dot m_b \ge 0$ carries vapor formed in the liquid to the
  ullage at $h_g(P_L)$, with $x_L \le 0$ and $\dot m_b\,x_L = 0$;
- rain-out $\dot m_r \ge 0$ carries condensate formed in the ullage to the
  liquid at $h_f(P_U)$, with $x_U \ge 1$ and $\dot m_r\,(x_U - 1) = 0$.

Each is a Newton row in the min form, $\min(\dot m_b, -x_L m_L/\Delta t) = 0$
(Facchinei and Pang, *Finite-Dimensional Variational Inequalities and
Complementarity Problems*, Springer, 2003, §1.5), with $m_L/\Delta t$ the
zone's step-start mass over the step.

**Gas ingestion.** A third flow $0 \le \dot m_g \le \dot m_\text{out}$ keeps
the liquid volume at or above the lower limit $V_\text{min}$, with
$\dot m_\text{out}$ the liquid zone's total outflow. Its row is the
box-constrained complementarity

$$\min\!\big(\dot m_g,\ \max(\dot m_g - \dot m_\text{out},\ (V_L - V_\text{min})\,\rho_L^n/\Delta t)\big) = 0$$

so $\dot m_g = 0$ while $V_L > V_\text{min}$, $V_L = V_\text{min}$ while
$0 < \dot m_g < \dot m_\text{out}$, and the liquid volume falls below the
limit only once the outlets take nothing but gas. Each outlet of the
liquid zone carries the fraction $\varphi = \dot m_g/\dot m_\text{out}$ of
its flow at the ullage state and the rest at the liquid zone's outflow
state. Branch results report the blend as `drawnEnthalpy` and
`drawnQuality`.

**Zone balances.** The ullage gains the mass
$\dot m_i + \dot m_b - \dot m_r - \dot m_g$ and the energy

$$E = \dot m_i h_{g,s} - q_v + \dot m_b h_g(P_L) - \dot m_r h_f(P_U) - \dot m_g h_U$$

and the liquid loses both. Written once for both zones, the pair conserves
mass and energy at every Newton iterate.

**A gas in the ullage.** With a non-condensable gas $g$ in the ullage, the
surface is at $T_s = T_\text{sat}(P_s)$, with $P_s$ the vapor's partial
pressure there and the gas at $P_{g,s} = P_U - P_s$. $P_{g,s}$ is a Newton
unknown of the tank. The surface balance gives the evaporation as above,
with $h_{f,s}$ and $h_{g,s}$ at $P_s$. The vapor $v$ leaves the surface
through a stagnant film of gas of thickness $\delta$. Fick's law for the
binary pair, $j_v = -\rho D_{12}\,dy/dz$ in the mass-average frame, with
the gas at rest gives the vapor flux $n_v = -\rho D_{12}/(1 - y)\,dy/dz$.
At constant $\rho D_{12}$ across the film it integrates to

$$\dot m_i'' = g \ln\frac{1 - y_\infty}{1 - y_s}, \qquad g = \frac{\rho D_{12}}{\delta}$$

with $\rho D_{12}$ the input `rhoD12`, $y$ the vapor mass fraction,
$y_\infty$ that of the bulk ullage and $y_s$ that of the surface, where the saturated vapor $\rho_g(P_s)$ and
the gas at $(P_{g,s}, T_s)$ mix by Dalton's law. The row of $P_{g,s}$ is
the same law in exponential form, regular as the gas vanishes,

$$R_s = g\left[\frac{1 - y_s}{1 - y_\infty} - \exp\!\left(-\frac{\dot m_i''}{g}\right)\right] = 0 \quad [\text{kg/(m²·s)}]$$

with $\dot m_i''$ from the surface balance. With no gas in the ullage its
root is $P_{g,s} = 0$, the tank of one fluid. Every exchange flow carries
vapor only: the ullage's species balances take
$\dot m_i + \dot m_b - \dot m_r$ on the vapor. Rain-out keeps the vapor
at or above saturation at the ullage temperature: $x_U$ becomes the
vapor's extended quality at its partial density,
$x = (1/\rho_v - v_f(T_U))/(v_g(T_U) - v_f(T_U))$, and condensate
leaves at $h_f(T_U)$. Above the liquid's critical temperature no
condensate forms and $\dot m_r = 0$.

**Natural convection at the surface.** The `naturalConvection` law treats
the surface as an isothermal horizontal plate seen by each zone (Lienhard
[71], §8.4). With $\Delta T = T_\text{zone} - T_s$ and the zone's
properties at the film temperature $T_f = (T_\text{zone} + T_s)/2$,

$$Ra = \frac{a\,|\beta\,\Delta T|\,L^3}{\nu\,\alpha}, \qquad Pr = \frac{\nu}{\alpha}, \qquad h = \frac{Nu\,k}{L}$$

with $a$ the tank's acceleration and $\beta = -(1/\rho)(\partial\rho/\partial T)_P$
from the equation of state. A zone is unstable when the fluid at the
surface is lighter than the zone below it ($\beta\Delta T > 0$ for the
liquid) or heavier than the zone above it ($\beta\Delta T < 0$ for the
ullage), and stable otherwise:

| Case | Correlation | Length $L$ | Stated range |
| ---- | ----------- | ---------- | ------------ |
| Unstable, $Ra < Ra_x$ | $Nu_l = 0.560\,Ra^{1/4}/[1 + (0.492/Pr)^{9/16}]^{4/9}$ [71, Eq. 8.37a], then $Nu = 1.4/\ln(1 + 1.4/Nu_l)$ [71, Eq. 8.37b] | $L^* = A/P = D/4$ | $1 < Ra < 10^7$ |
| Unstable, $Ra \ge Ra_x$ | $Nu = 0.14\,Ra^{1/3}(1 + 0.0107\,Pr)/(1 + 0.01\,Pr)$ [71, Eq. 8.35] | $L^*$ ($h$ does not depend on it) | $10^7 \le Ra \le 2\cdot10^{11}$, $0.024 \le Pr \le 2000$ |
| Stable | $Nu = 0.82\,Ra^{1/5}\,Pr^{0.034}$, circular plates [71, Eq. 8.39] | $D$ | none stated |

$D = 2\sqrt{A_i/\pi}$ is the diameter of the circular surface and
$L^* = A/P$ the length scale of Lloyd and Moran. The liquid takes its
properties at $P_L$, the ullage at $P_U$, a `realMixture` ullage at its
bulk composition with its Wilke viscosity and Mason–Saxena conductivity
(Lienhard allows the free-stream composition where the composition varies
little, §11.9). A zone of one fluid keeps its film temperature 0.25 K
inside its own side of the dome for the property call, which fails on the
saturation line: the guard moves $h$ only, and only within 0.5 K of
saturation. Outside the stated ranges the forms extend. There is no
conduction limit, which does not exist for a plane in an infinite medium
[71, §8.4, footnote 6], so $h \to 0$ with $\Delta T$: as
$|\Delta T|^{1/5}$ when stable and as $1/\ln(1/|\Delta T|)$ in the
thick-layer form. $q = h A_i \Delta T$ is continuous through
$\Delta T = 0$ with a zero slope there, without a floor or a smoothing
width. An unstable side at a Prandtl number outside 0.024–2000, the range
of Eq. 8.35, stops the solve with an error. Lienhard states no Prandtl
range for Eq. 8.39, and the stable side has no limit: it takes any $Pr$.

The unstable side departs from Lienhard in two ways, so that $h$ is
continuous in $Ra$. Lienhard recommends Eq. 8.35 "for horizontal plates
with $Ra_L \geqslant 10^7$" and Eqs. 8.37 "for $1 < Ra_{L^*} < 10^7$",
with Eq. 8.37b for thick boundary layers below $Nu_{L^*} = 10$. Taken
literally, $h$ steps at $Ra = 10^7$ by 12 % at $Pr$ = 2.2, 22 % at
$Pr$ = 0.88 and 120 % at $Pr$ = 0.024. OpenFLUME applies Eq. 8.37b at
every $Nu$ on the laminar side; the correction adds at most 0.7 to $Nu$,
7 % at $Nu$ = 10. It then switches where the two unstable forms cross,
at $Ra_x(Pr)$, by taking the larger of the two. The forms cross once for
every $Pr$: the corrected laminar form grows at most as $Ra^{1/4}$, the
turbulent one as $Ra^{1/3}$. $Ra_x$ lies outside one of the stated ranges
for every $Pr$ but 17.6 and 447, where it is $10^7$:

| $Pr$ | $Ra_x$ | Use outside the stated range |
| ---- | ------ | ---------------------------- |
| 0.024 | 1.2e4 | Eq. 8.35, 830× below its $10^7$ |
| 0.2 | 2.4e5 | Eq. 8.35, 41× below |
| 0.88 | 1.6e6 | Eq. 8.35, 6.4× below |
| 2.2 | 3.6e6 | Eq. 8.35, 2.8× below |
| 10 | 8.5e6 | Eq. 8.35, 1.2× below |
| 17.6–447 | up to 1.13e7, at $Pr \approx 50$ | Eq. 8.37, up to 13 % above its $10^7$ |
| 2000 | 9.6e6 | Eq. 8.35, 1.04× below |

The stable correlation
assumes the flow is free at the plate's edges; the tank wall blocks that
circulation, which lowers $h$ [71, §8.4]. On the Jacobian path the film
properties carry their derivatives in $P$, $T$ and the mass fraction by
central differences of the property calls.

**Geometry and head.** $A_i$ and the level $z$ follow $V_L$ through the
geometry: closed forms for spheres, spheroids and cylinder heads, a
safeguarded Newton on $V(z)$ for the level, and linear interpolation for a
table. A branch end at the liquid zone sees $P_L + \rho_L a z$, with $a$
the tank's acceleration, in its momentum row; its derivative carries
$dz/dV_L = 1/A_i$. Pumps and turbomachines evaluate their work and inlet
properties at the node pressure.

**Wall bands.** A band's liquid conductor carries
$h\,w\,A\,(T_w - T_L)$ and its ullage conductor
$h\,(1 - w)\,A\,(T_w - T_U)$, with $w = (z - z_0)/(z_1 - z_0)$ held to
$[0, 1]$. The height fraction is the area fraction for a spherical zone
and a cylinder side. A band with `condensation` whose wall is below $T_s$
carries a film on its dry part $A_\text{dry} = (1 - w)A$ in place of its
ullage conductor: the film takes $q_c = h_c A_\text{dry}(T_s - T_w)$ into
the wall, the vapor gives it $q_s = h_v A_\text{dry}(T_U - T_s)$ at the
ullage conductor's coefficient, and the condensate
$\dot m_c = (q_c - q_s)/h_{fg}$ drains to the liquid at $h_{f,s}$.

$A_i$, the level, $w$ and whether a film is on are evaluated at the state
the kernel is built on and lagged per outer iteration, like the conductor
coefficients of section 4.4.1. With $h_l, h_v \to \infty$ the zones reach
$T_s$ and the tank is the equilibrium tank of one lumped node with a
liquid draw (section 4.1.7). With $h_l = h_v = 0$ and no phase change the
zones exchange only boundary work, and a compressed vapor ullage follows
its isentrope.

Verification is in `crates/core/tests/tanks.rs`. A saturated N₂O tank
drained of liquid steps like a lumped node with a liquid draw to 1e-8
relative in pressure, and follows an RK4 integration of the equilibrium tank
ODE with first-order convergence in $\Delta t$. Heated at 20 kW, its gap to
the lumped tank falls as $1/h$, to 1.5e-7 relative at $h$ = 1e8 W/(m²·K).
An adiabatic ullage compressed by liquid inflow follows its HEOS isentrope,
first order in $\Delta t$ and within 2e-4 at $\Delta t$ = 0.025 s. Mass and
energy close at every step to the solve tolerance, and with wall films
fluid plus wall energy close to 1e-8 of the film heat. The analytic Jacobian
of the tank columns, the blended outlet and the liquid head matches finite
differences to 1e-5. The liquid stops at each fill limit, and at the lower
one the outlet ingests gas. The band conductances split by the wetted
fraction to 1e-9. `crates/core/tests/lh2_two_zone_tank.rs` compares the
native Sample F with the deck (section 7.30).

`crates/core/tests/tank_gas.rs` verifies the tank with helium over N₂O.
With a helium mass fraction of 0 or 1e-12 the tank matches the tank of
one fluid to 1e-9 relative in the zone pressures and temperatures, fill
and surface temperature, and its exchange flows to 1e-9 of the outflow; a
fraction of 1e-6 moves them by about 3e-8. Drained through rain-out and
flashing, the helium, the N₂O and the energy close at every step to 1e-9
of the outflow. At every sample the reported surface satisfies
$T_s = T_\text{sat}(P_s)$, the surface balance and the film law,
recomputed from the helium and N₂O fluids, to 1e-9. The analytic Jacobian
of the surface column matches finite differences.

`crates/core/tests/tank_surface_convection.rs` verifies the
natural-convection law. Each branch matches its closed form to 1e-14, and
a hand-worked state (liquid N₂O properties, a 0.2 m surface, 1 K) gives
$h$ = 278.57 W/(m²·K) to 1e-4. The branch follows the sign of
$\beta\Delta T$ and switches at $Ra = 10^7$ and $Nu = 10$; the flux is
exactly 0 with a zero derivative at $\Delta T = 0$, and $h$ falls at every
decade of $\Delta T$ down to 1e-12 K. In an N₂O tank of one fluid and in
the helium-pressurized tank, the reported surface heat of every sample
matches the correlation recomputed from the fluids and the mixture to
1e-9. The analytic Jacobian of both tanks matches central differences of
the residual to 1e-5. A constant-law tank run is pinned to the bit.

The zones are uniform: the model does not resolve thermal stratification.
A diffusion coefficient computed from the gas pair, the gas's solubility
in the liquid and finite-rate separation are not modeled.

### 4.6 Solution procedure

#### 4.6.1 Steady state

1. **Unknowns.** Pressure at every internal node and mass flow in every branch;
   real-fluid networks add nodal enthalpy, and each interface adds its
   displacement (section 4.5.3).
2. **Residuals.** Mass conservation at each internal node and the momentum
   relation of each branch, in one coupled system.
3. **Jacobian.** Hybrid by default. Where every code path has a dual-number
   implementation (the analytic EOS models and the components `pipe`,
   `orifice`, `resistance`, `valve`, `bend`, `areaChange`, `checkValve`,
   `dynamicCheckValve`, `rectChannel` and `capillaryChannel`), derivatives are
   exact, from forward-mode dual numbers in one residual evaluation per column.
   `dynamicCheckValve` holds its ODE state `position` fixed for the Newton
   solve, so its derivative with respect to $\dot m$ is exact, as for a
   fixed-position `valve`. Real-fluid networks are analytic too: cached
   $\partial(\rho,T)/\partial(P,h)$ partials are evaluated once per node per
   Jacobian build and chained through every column, so EOS calls scale with the
   number of nodes, not nodes × columns. Finite differences remain only where
   the residual is not differentiable: `pump`, `regulator`, `reliefValve`,
   `orifice` when $Y$ is active, `cavitatingVenturi`, `injector`, a real-fluid
   `nozzle` and `heatedPipe` branch heat get per-entry patches. The whole matrix falls back to finite
   differences for species transport and for real-fluid networks with a gas
   cushion. `jacobian: "fd"` forces finite differences everywhere.
4. **Linear solve.** Dense Gaussian elimination.
5. **Update.** $\mathbf{x}_{n+1} = \mathbf{x}_n + \omega\mathbf{J}^{-1}\mathbf{R}$.
6. **Zero-flow linearization.** For $|\dot m| < 10^{-7}$ the branch relation is
   linearized about the threshold to keep the Jacobian non-singular. Components
   that are smooth at zero flow (`rectChannel`, `capillaryChannel`) are
   evaluated exactly.
7. **Convergence.** Declared when the residual norm is below `tolerance`.
   The residual mixes mass rows [kg/s] with momentum rows [Pa]. When the largest
   warm-start flow $F$ is below $10^{-3}$ kg/s, the mass-flow rows (nodal
   balances and imposed-flow branches) are weighted by $10^{-3}/F$ (at most
   $10^9$) in the stopping test and the line-search merit, so mass imbalances
   are judged against the flows present. At or above $10^{-3}$ kg/s the weight
   is 1. If round-off keeps the weighted bar out of reach, the step is accepted
   on the unweighted norm after at most three more iterations.
8. **Globalization and PTC.** For real-fluid problems the default inner-loop
   strategy is a trust-region dogleg in scaled variables: it computes the
   Newton step, the Cauchy point and their dogleg intersection, and accepts on
   the ratio of actual to predicted reduction. The radius grows on good
   agreement and shrinks on poor, with at most two retries per iteration, and
   backtracking line search takes over if the dogleg fails. Real-fluid steady
   solves add pseudo-transient continuation. The direct Newton step is tried
   first; only if globalization rejects it does the solver take a regularized
   pseudo-transient step, with switched-evolution relaxation growing the
   pseudo-time step as the residual falls, so exact Newton is recovered at
   convergence. Other problems use the direct step with line-search acceptance.
   `globalization: "lineSearch"` forces line search everywhere.

#### 4.6.2 Transient, fixed step

Marching from $t = 0$ to `endTime` in uniform steps of `dt`, each step:

1. Applies boundary, ambient, valve, and flow-source schedules at the new time.
2. Solves a steady-like coupled Newton system with storage added to the mass
   residual,
   $$R_{\text{mass},i} = \sum \dot m + \frac{\left(\rho_i^{n+1} - \rho_i^{n}\right) V_i}{\Delta t},$$
   and internal-energy storage in the energy residual,
   $$\frac{(m^{n+1} c_v T^{n+1} - m^n c_v T^n)}{\Delta t} = \sum_{\text{in}} \dot{m} c_p T_{\text{upwind}} - \sum_{\text{out}} \dot{m} c_p T^{n+1} + \dot{Q}_{\text{in}}$$
   Storage pairs with $c_v$ and flux with $c_p$ because stored energy is
   internal energy and transported energy is enthalpy (section 4.1.3). For
   networks outside the coupled `[P, ṁ, h]` mode, this row is solved implicitly
   for $T^{n+1}$ by successive substitution once the mass-flow field has
   converged.
3. Runs logic rules and controllers on acceptance and stores the state. A step
   is certified `converged` only when the row-floor-scaled residual of its best
   Newton iterate is below $10^{3}\,\text{tol}$, the same bar for every fluid
   model (converged steps sit at $10^{-5}$–$10^{-4}$, stalled ones at
   $0.1$–$10$) and every internal node's mass row
   $R_{\text{mass},i}$ is below $10^{3}\,\text{tol}$ of the mass flow through
   the node, $\sum |\dot m|$ of its branches. A node that carries less than the
   network's flow scale (the largest $|\dot m|$ at the start of the step, up
   to $10^{-3}$ kg/s) is judged against that scale, and an imbalance within
   $10^{-12}$ of the node's mass $\rho V$ per step is round-off. The scaled residual
   judges a mass row against 0.1 kg/s, so on its own it cannot see a node lose
   none of a milligram-per-second flow. Two conditions withdraw certification whatever the residual: a
   real-fluid property evaluation that fell through to the last-resort
   fabricated state, and a reaction sub-step whose stiff integration failed.
   A step built on either is not a solution of the equations.

Every step is appended to the trajectory, converged or not. A step that misses
the bar holds the best iterate its Newton iterations reached, never the
previous step's state: that state breaks every node mass balance by
$\dot m\,\Delta t$. `stepConverged[n]` is `true` when the step ending at
`times[n + 1]` met the bar, and the result's `converged` is `true` only when
every step did. `stepResiduals` and `stepResidualsScaled`
record the raw and scaled norm reached, `stepNewtonIterations` each step's inner
Newton iterations (Jacobian evaluations) over all its outer iterations, and
`stepOuterIterations` the outer coupling iterations (section 4.4.1). Fixed
stepping never retries with a smaller $\Delta t$.

Fixed stepping allows at most 10,000,000 steps (`endTime / dt`). Validation
rejects a model that needs more, and a non-finite `endTime` or `dt`. Use
adaptive stepping (section 4.6.3) for longer runs.

#### 4.6.3 Transient, adaptive step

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

#### 4.6.4 Convergence diagnostics

Each run records a bounded **solver diary**, built only from what crossed the
solver boundary: the throttled progress stream and the final result. It
classifies the outcome as converged, not converged, stopped short,
user-terminated, canceled or errored, and states what it kept and what it
dropped. A diary built from a bare final result is labeled `finalEvidenceOnly`
and invents no progress milestones. Stall warnings count progress samples,
because those are what the diary holds, not solver iterations.

[`docs/solver-convergence.md`](solver-convergence.md) catalogs known convergence
behavior, including coupled-residual certification and dome-edge limit cycles
in real-fluid problems. For a difficult case, try in this order: better initial
pressures and temperatures at internal nodes; lower `relaxation`; higher
`maxIterations`; subdivided long branches; for a steady real-fluid case, seeds
near the expected state, inside the dome if flashing is thermodynamically
required; and for a closed ideal-gas loop, a small leak (section 1.7).

Every steady result reports its **energy closure** (`energyClosure`): the net
energy imbalance of the returned state over the internal fluid nodes
(`globalW`) and at the worst node (`worstNode`, `worstNodeW`), in watts and
relative to the network's energy throughput `scaleW` (the enthalpy rises of the
flows plus every heat rate). A converged result closes within `bound` (1e-4).
One that does not carries a warning, because it is not a steady energy balance;
an example is a stagnant node fed heat it cannot reject
([`docs/solver-convergence.md`](solver-convergence.md) §3.4).

## 5. Program structure

### 5.1 Modules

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

The core has no UI, CLI or Python dependency. Module boundaries, public and
internal API, the configuration lifecycle and the test tiers are in
[`docs/architecture.md`](architecture.md).

### 5.2 Configuration lifecycle

Every solve, from the editor, the command line, Python or a Rust program, goes
through the same pipeline:

```
untrusted input
  → decode_network_config          structural decode; version 2 only; unknown fields rejected
  → resolve_network_parameters     formula bindings resolved to numbers
  → validate_resolved_network      fluid, nodes, solids, species, settings,
                                   branches, conductors, logic, controllers,
                                   component library, closure parameters
  → solve_steady / solve_transient
```

No path reaches a solver without decoding and validation. Because the model is
typed, structure the types cannot represent (an unknown field, a missing
required field, a wrongly typed value, an unknown component `type`) is a decode
error naming the offending path.

### 5.3 Solver execution

A solve is a blocking call, so every front end runs it where blocking is
acceptable, with the same cancel and progress contract.

The desktop editor runs each solve on its own thread (64 MiB stack) and wakes
the UI on every event. Cancellation is cooperative: the solver checks a shared
cancel token once per Newton iteration and once per outer iteration or time
step, so a canceled transient returns the trajectory computed so far, and the
editor labels it partial.

The web editor runs the same solver, compiled to WebAssembly, in a dedicated Web
Worker. The page and the worker exchange JSON messages (`NaN` crosses as `null`
and reads back as `NaN`). Without `SharedArrayBuffer`, which would require
cross-origin isolation headers, the solve loop cannot see a cancel message
mid-iteration, so **Cancel** terminates the worker and the next run starts a new
one. The partial data is then the last progress report the page received. The
worker is created on the first run, so a page's first solve also pays for
loading the module.

Progress reports are throttled to at most ten per second. A transient report
carries the trajectory so far, so the charts update live; `solve_transient`
reports every $\max(1, \lfloor \text{totalSteps}/200 \rfloor)$ steps by default.
The command line and the Python package call the solver directly. Ctrl-C trips
the same cancel token, and Python releases the GIL while a solve runs.

### 5.4 Real-fluid backend

Real-fluid properties come from `openflume-heos`, a pure-Rust implementation of
CoolProp's Helmholtz-energy (HEOS) backend with CoolProp's fluid data embedded
in the binary, verified against reference tables generated from CoolProp (see
the [verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md#1-verification-tiers)).
There is nothing to load or initialize and nothing is fetched at run time, in
the web build too. A real-fluid instance is `Send + Sync`: its bounded caches
are per instance, and a pool of property states serves concurrent flashes, so
threads can share one fluid. Section 4.2 describes the two property backends,
`"tabular"` and `"heos"`.

The transport models are CoolProp's, with one addition. CoolProp has none
for nitrous oxide, so the binary carries the extended corresponding-states
models of REFPROP 10 [68], with nitrogen as the reference fluid. Their
expanded uncertainty (k = 2) is 5 % for the gas, 10 % for the viscosity of
the saturated liquid and 5 % for the conductivity of the liquid above 277 K
and below 35 MPa, higher elsewhere. NISTIR 8209 gives no range of its own;
the equation of state covers 182.33 to 525 K up to 50 MPa. The models
reproduce the check values of [68] and REFPROP 10 output from the NIST
Chemistry WebBook to 2e-6 relative. Two rules of the implementation are
not stated in [68]; they reproduce NIST REFPROP 10's implementation of the
published model, as its WebBook output shows. Below the critical density
and below 8.41 MPa, the reference fluid is evaluated at the critical-ratio
state, with no shape factors. Near the critical point, on the saturation
line above 307 K for example, the critical enhancement of k is limited to
the background conductivity.

Known limitation: the first rule makes the N₂O transport properties
discontinuous above the critical temperature. Across the critical density
μ jumps by up to 5.3 % and k by up to 4.3 %, largest next to the critical
temperature; across 8.41 MPa μ jumps by up to 4.9 % and k by up to 1.4 %.
A Newton solve whose state crosses one of these lines sees a step in
friction and heat transfer.

Not every catalog fluid has transport models. A real fluid without a viscosity
model runs frictionless (μ = 0). Without a conductivity model its convection
correlations use k = 0, so h is not physical. The command line and the
readiness checklist warn about such a fluid and name the elements that read
μ: pipes without a fixed `frictionFactor`, heated pipes, bends, rectangular
and capillary channels, custom resistances with a K(Re) table, user
components, and convection correlations that use Re or Pr.
Orifices, valves, pumps, injectors, nozzles and the other flow laws do not
read μ, so a network built from them draws no viscosity warning. A
network can declare `fluid.params.transport = "external"` and supply its own
transport through a custom convection expression. It then needs imposed flows,
because components that read viscosity are rejected. The Shuttle radiator case
of section 8.4 does this.

### 5.5 Using the core as a library

From Python, `pip install openflume` gives the same core with no Rust
toolchain; the steady example below is `openflume.load("network.fn").solve()`
there ([Python package](python.md)). From a shell, `openflume solve network.fn`
does the same ([Command line](cli.md)). The examples below are Rust.

The library is the `openflume-core` crate in `crates/core`:

```toml
[dependencies]
openflume-core = { git = "https://github.com/OpenFLUME/OpenFLUME" } # or path = "…/OpenFLUME/crates/core"
serde_json = "1"
```

The examples in [`crates/core/examples/`](../crates/core/examples/)
(`library_steady.rs`, `library_transient.rs`, `library_json_real_fluid.rs`) are
built by `cargo test`, and `cargo run --release -p openflume-core --example <name> -- <model.fn>`
runs them. The supported entry points are
`openflume_core::{text, config, validate, solver, transient, schema, variants}`.
The persisted types in `schema` serialize with camelCase field names (section
3), so `serde_json::to_string(&result)` gives the JSON the command line prints.

A steady solve of a `.fn` file. `parse_text` runs syntax, structural decoding
and semantic validation, and `config` is present only when there are no errors.
A `.json` model goes through `config::decode_and_validate_network` instead
(third example):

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

[`library_transient.rs`](../crates/core/examples/library_transient.rs) runs a
transient with progress reporting, then runs it
again and cancels it halfway from the progress callback. `solve_transient`
returns a `TransientResult` whose `times` and per-node and per-branch vectors
hold one entry per recorded step. A canceled run keeps the trajectory recorded
so far and is flagged `aborted: Some(true)`. The token is checked once per
Newton iteration and per time step and can be tripped from any thread.

A network built in code, with a real fluid. `decode_and_validate_network`
rejects unknown fields and wrong types with a path (`Err`) and returns semantic
problems as strings (`errors`; empty means runnable):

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

`should_abort` or `cancel` lets a caller stop a run early; the result then
carries the partial trajectory with `aborted`. Check `result.converged` before
using any number. The solver returns its best state either way. Failures other
than non-convergence are `Err(SolverError)`. `solve_steady` and
`solve_transient` validate the model as written, in its own `settings.mode`,
and refuse a model that `validate_network` rejects with
`SolverError::InvalidModel`, which carries the `ValidationIssue`s. A user-code
error mid-solve is another variant.

### 5.6 User-authored components

Two extension routes need no code: `dpTable` for tabulated pressure drop and
`customResistance` for a constant or Reynolds-dependent loss coefficient. Beyond
those, you can write a component as a [Rhai](https://rhai.rs) script.

Local component files live in `library/components/` as `*.component.rhai`. Each
is a self-contained script with no imports or exports that declares a `metadata`
map and a `pressure_drop(args)` function, and optionally `heat(args)`. The
desktop editor reads them from its library directory (`$LIBRARY_DIR`, the folder
chosen in the **Component library…** window, or `library/components`), lists
them under **Library components** in the **Parts** panel, and lets branches
reference them by name with their declared parameter defaults. The web build
offers the four bundled components plus files you import. **New component…**
(beside that heading, or under **More canvas tools**) opens a form that
validates and previews the generated source, then creates the file; it never
overwrites an existing one. Four worked templates ship in
[`library/`](../library/).

A model can also embed component source under `componentLibrary`. That keeps
the model self-contained, at the cost of carrying executable code in a data
file. Loading a model whose embedded code does not match a source you approved
before asks for consent, keyed by the SHA-256 of the exact source.

**The sandbox.** Component scripts run in a restricted Rhai engine: no file
system, network or module access (`import` and `eval` are disabled), no clock or
random source, and `print` output is discarded. Every call is bounded: 1,000,000
operations, call depth 32, strings of 4 KiB, source of 256 KiB, and at most
10,000 fluid-property calls per script call, so hoist repeated property calls
out of loops. A script stops promptly when the solve is canceled. Rhai functions
cannot see global variables, so a component cannot keep state between calls. A
component cannot harm the machine, but it decides the pressure drop it returns,
so review it like any other model input. The full contract is in
[`docs/usercode.md`](usercode.md), and the security statement in
[`SECURITY.md`](../SECURITY.md).

## 6. Graphical user interface

The editor is one egui application that runs as a native desktop program and in
the browser. "The browser" below means the web build; the desktop build behaves
the same unless noted.

### 6.1 Workspace tabs

Below the toolbar, a tab strip selects the workspace:

| Tab                 | Contents                                                                                                    |
| ------------------- | ----------------------------------------------------------------------------------------------------------- |
| **Model**           | The P&ID canvas, the default view                                                                           |
| _(subnetwork tabs)_ | One closable tab per opened group, showing its members plus ghost ports for connections that cross its boundary |
| **Setup**           | Everything global about the model: solver, physics, fluids, species, units, extensibility                   |
| **Sweep**           | Session-only parameter sweeps (section 6.9)                                                                 |
| **Results**         | The maximized results dock: views, findings, result tables, run history, solver diary                       |

On the left, a dock holds the **Parts** panel and the project **Outline**
(section 6.11); `Ctrl`/`Cmd`+`\` hides it. On the right, the property panel
appears whenever something is selected and gives its width back to the canvas
otherwise. Drag its left edge to resize it. A status bar runs along the bottom
of the window.

### 6.2 Toolbar and status bar

The toolbar holds the network name, which is also the save-file name, and icon
buttons for **New**, **Load**, **Save**, **Undo** and **Redo**. **Load** opens
any file the editor can hold, including an unfinished model the solver would
still reject (no boundary node yet, a transient without volumes); the status bar
then shows its remaining issues. It refuses only files that are not a network,
or whose element references dangle. **Examples** lists the thirty shipped
models in six groups. On the right, **Run** starts a solve. While it runs, the
button reads **Running…** with **Cancel** beside it, and live progress reads
`Iter … · residual …` for a steady run or `t = … s / … s · dt = … s` for a
transient. Further right, icons open the command palette (`Cmd`/`Ctrl`+`K`:
run the model, place elements, switch views, jump to any element by id), the
documentation site, and the About box with the version, license and credits.

When a simulation variant other than **Base** is active, a **Variant:** button
with its name sits beside the network name, so the variant you are editing
stays visible with the outline hidden.

The status bar reports the run state on the left. It follows the same rule as
the canvas header's next-step pill (section 6.3), so the two always agree. While
the model is not ready it names the next step (**Add a part to start**,
**Connect the nodes: drag from a port**, **Set the pressure and temperature of
…**, **Fix: …**), and a click does it. Once the model is ready it reads **Ready
to solve**, **Solving…**, **Converged** or **Not converged** with the
iteration or step count, or **Canceled**. A **stale** suffix means the model
changed after the displayed result was computed. **Run** on an empty model
opens the Parts panel and the status reads **Nothing to solve. Add a part to
start**. A run the pre-run checks refuse reads **Run blocked: …** with the
first reason. Next come the issue count (click it for the list), the default
fluid and mode (click to open **Setup → Fluids**), and on the right the save
state and the **Units** preset menu: **SI**, **Metric engineering** or **US
customary**, a disabled **Custom** entry when your units match no preset, and
**Units in Setup…**.

### 6.3 Canvas tools

The canvas has no modes. A click selects, a drag on empty canvas draws a
selection box, a drag on an element moves it, and a drag from a node's port
connects. Parts come from the **Parts** panel, and the view controls sit in a
small cluster at the bottom left.

**Canvas header.** A strip above the canvas holds the two settings every model
needs and says what to do next. **Fluid** names the default fluid; a click lists
Water (incompressible), Air (ideal gas), Water, expandable, Nitrogen (real
fluid) and Propylene glycol 40 % (coolant), and **More in Setup → Fluids…**
opens the full fluid editor (section 6.6). **Mode** switches between **Steady**
and **Transient**; **Solver settings in Setup…** leads to the time step and end
time. Each change is one undo step. The **next-step pill** beside them reads
what stands between the model and a run, from the same live validation as the
status bar: **Add a part to start** on an empty canvas, **Connect the nodes:
drag from a port**, **Add a boundary condition**, **Set the pressure and
temperature of B1**, or **Fix: …** with the first validation message and the
number of others. A click shows the Parts panel, selects the element concerned
or lists the issues. When validation finds nothing it reads **Ready — Run**, and
a click runs the model.

**Start card.** An empty canvas shows **Build a flow network**: **Open an
example** (every shipped example, by group), **Start from a template** (the
problem templates of **New**), and the three steps of drawing your own: drag a
Boundary from Parts onto the canvas, drag from its port into empty space, set
the boundary pressures and run. It disappears when you place the first element.

**Parts panel.** The left dock has two tabs, **Parts** and **Outline** (section
6.11). **Parts** opens for an empty model and **Outline** for a built one; your
choice then holds for the session. Parts are grouped as **Nodes** (Boundary,
Volume node, Two-zone tank, Text note), **Pipes and fittings**, **Valves and orifices**,
**Pumps and turbomachinery** (with **Shaft**), **Moving boundaries** (Piston,
Bellows, Diaphragm), **Thermal: solids and conductors** (Solid node,
Ambient, and the conduction, convection and radiation ties) and **Library
components** (your local components, with **New component…**, refresh and
**Component library…** beside the heading). Each flow section lists its common
components and folds the rest under **+ N more**. **Search parts** (or `/`)
filters every section by name and keyword: "valve" lists the valves, "elbow"
finds Bend. A badge shows a part's keyboard shortcut (section 6.13).

- **Nodes, solids, ambients and notes**: drag the part onto the canvas, or click
  it and then click the canvas. A clicked part follows the pointer until you
  place it or press Escape.
- **Flow components, interfaces and thermal ties**: click the part to arm it
  for click-then-click connecting (section 6.4); click it again, or press
  Escape, to release it. Dragging a flow part onto an existing branch changes
  that branch's type. A thermal tie retypes a conductor and an interface part
  retypes an interface the same way.
- **Shaft**: links machines rather than nodes (section 6.4).
- **Two-zone tank**: click it and then the canvas. The **New two-zone tank**
  dialog asks for the **Lower fill limit**, the **Upper fill limit**, the
  liquid-side and vapor-side h and the **Acceleration**, which have no
  default, and **Create tank**
  adds a liquid node, an ullage node and the tank over them (section 3.16).

**Navigating.** Two-finger scroll on a trackpad, or the mouse wheel, pans.
Space-drag, middle-drag and right-drag also pan. Pinch, or Ctrl/Cmd + scroll,
zooms about the pointer. **F** fits the model to the view.

**View cluster.** Icon buttons at the bottom left, each with a tooltip:

- **Zoom out**, the zoom level and **Zoom in** (hidden on a narrow canvas), and
  **Fit to view**.
- **3D view** projects the model onto its physical positions. It adds an
  **Iso** preset and the six side views in opposite pairs (**Front** and
  **Back**, the −Y and +Y sides; **Top** and **Bottom**, +Z looking down and −Z
  looking up; **Right** and **Left**, +X and −X). Drag to orbit (pitch −90° to
  +90°, yaw unlimited) and right-drag to pan. The axis triad marks both ends of
  each axis: filled for +X, +Y, +Z, ringed for −X, −Y, −Z, with the end nearest
  you drawn on top.
- **Labels** (`Aa`) turns names and solved readouts on or off.
- **Grid** (**G**, also in the command palette) shows or hides the background
  grid in 2D and the ground grid in 3D, and is remembered between sessions.
- **View options** filters what is drawn, with an eye per kind: fluid nodes,
  thermal nodes, fluid branches, and conduction, convection and radiation ties.
  This is how a large conjugate model becomes legible.
- **Global map** shows an overview of the whole network at the bottom right.
- **More canvas tools** holds **Text view** and **Table view** (section 6.10),
  **New component…** and **Component library…**.

**Overlapping connections.** A branch or conductor is drawn straight unless that
would hide another one. Connections between the same two nodes fan out into
curves, and a connection that would run along another one or through a node it
does not connect curves around it. A node's name moves off the side where its
connections leave.

**Color chips.** The right side of the canvas header, labeled **Color**, picks
the quantity painted on the diagram: **Pressure**, **Temperature**, **Mass
flow** and **ΔP**, plus **Quality** for a two-phase result. **More** lists every
other quantity the result carries (the same channels that feed the plots and
tables), and **None**. After a run with a `realMixture`, its **Composition**
group lists **Mass fraction (*name*)**, **Mole fraction (*name*)**, **Partial
pressure (*name*)** and **Condensate fraction (*name*)** for each component a
node carries. Pressure and temperature color the nodes, mass flow and
ΔP the branches, a composition the nodes that hold its component, and elements
a quantity does not apply to are muted. A mass, mole or condensate fraction
spans at least 0 to 1 on the legend. The
legend sits inline beside the chips: minimum, colormap, maximum and unit.

Click the colormap, or the **Color range** toggle beside it, to open the range
editor: the
quantity and unit (for example **TEMPERATURE (K)**), one bar spanning the
values on the diagram at the displayed time, and two knobs that set the
colormap's minimum and maximum within it (drag them, or focus one and use the
arrow keys). Below the bar are the minimum, the midpoint and the maximum, in
your display units. Type a minimum or maximum to pin it exactly, even outside
the data. Values outside the pinned range are painted in the end colors, blue
below and red above. A pinned range belongs to the quantity: it holds while you
scrub through time and across runs for the rest of the session, and the header
readout turns blue while it is pinned. **auto** returns to the automatic range,
which follows the data at each time step. On a narrow canvas the gradient
shortens, **More** shrinks to **+**, and the chips fold into one **Color:**
picker. When even that does not fit beside **Fluid** and **Mode**, the color
controls take a second header row.

**Run colors the network.** After a run the diagram is colored by pressure, or
by temperature when the result has no pressure variation (a pure conduction
model), and until you pick a chip the color follows the results dock's active
view. Once you click a chip, your choice holds for the session. Before a run, or
when a result is stale, colors show initial and boundary conditions. After a
steady run they show the converged field. After a transient they follow the
dock's time control.

![A conjugate model colored by temperature, with the colormap legend at top right](figures/user-manual/radiator-panel-temperature.png)

_Figure 6-1. A conjugate model colored by temperature after a converged run,
with the color chips and the inline legend on the right of the canvas header._

### 6.4 Building a circuit

**To place a node,** drag it from **Parts** onto the canvas, or click it in
**Parts** and then click the canvas. It lands at the pointer, snapped to the
grid. **B**, **N**, **S**, **A** and **T** place a boundary, volume node, solid,
ambient or note at the pointer (section 6.13).

**To create a branch or conductor,** drag from a node's port. Ports are the four
small circles around a node. They appear when the pointer comes within 24 px of
the node, and on the selected node, and a port grabs within 12 px.

- **Drop on another node**, or within 24 px of one, to join the two. Two fluid
  nodes get a branch of the last-used component type (**Pipe** the first time).
  A fluid and a thermal node get a **Convection** tie, two thermal nodes a
  **Conduction** tie.
- **Drop on empty canvas** to add a new node with the connection, in one undo
  step: a volume node and a branch from a fluid node, a solid node and a
  conduction tie from a thermal node. A label beside the pointer says what
  releasing will create. Chained drags from each new node's port draw a line of
  pipes. In the 3D view a drop must land on a node.
- **Escape** cancels the drag.

The new connection is selected and carries a type chip just above its midpoint.
A click lists the five most common types (Pipe, Valve, Orifice, Pump, Check
Valve) with a search field (type to filter all types; Enter takes the first
match) and **All N components…**. Picking one changes the type in place, as one
undo step, and keeps the endpoints, the label and the parameters the two types
share. The chosen type becomes the one the next port drag creates. For a
conductor the chip lists the tie kinds the two ends allow. To change a type
later, select the connection and use the type button at the start of the bar
above it, right-click it and choose **Change type…**, double-click it, or use
**Component type** in the property panel.

**Click, then click.** Arm a component (click it in **Parts**, or press **P**,
**V** or **O** for a pipe, valve or orifice), click a source node, then click a
target node. The connection is created with the component's defaults, and the
tool stays armed for the next one. A port drag from one fluid node to another
while a tool is armed creates the same connection. A hint at the bottom of the canvas reads
_click a source node, then click a target node to connect_, then _now click the
target node_. Click the source again to release it. A port drag while a tool is
armed creates that tool's component.

**Interfaces.** Arm **Piston**, **Bellows** or **Diaphragm** under **Moving
boundaries** and connect two fluid nodes, by click-then-click or by a port drag
onto the second node. The first node is `from`, the second `to`. A new
interface has 0.01 m² of area and stops at ±0.05 m, a piston a 1 kg mass and a
bellows a spring rate of 10⁴ N/m. Its type chip lists the three types. An armed
interface dropped on empty canvas creates nothing, since both chambers must
exist.

**Shafts.** A shaft links pump, turbine and compressor branches (section
3.15). There are three ways to make one:

- Select the machines (Shift-click) and click **Shaft** in **Parts**.
- Select the machines and choose **Link on a new shaft** in the selection
  bar, the right-click menu or the multi-selection panel.
- With nothing selected, click **Shaft** to arm it, then click each machine.
  The first click makes a new shaft and the later ones add to it. Clicking
  empty canvas starts another shaft.

Dropping **Shaft** on a machine links that machine the same way. A new shaft
starts at the first stated machine speed (0 rpm when none states one) with an
inertia of 0.01 kg·m². A pump with no `ratedSpeed` gets the shaft's speed as
its rated speed (3000 rpm for a shaft at rest). Its **Locked-rotor K** and
**Locked-rotor area** have no default: until you enter them (from vendor data
or a four-quadrant test), the pump is flagged and its **Shaft** section offers
**Enter locked-rotor values**, which focuses the field. Clicking the issue in
the issues list does the same. Pipes, valves and machines already on a shaft are refused with a red
banner.

The canvas draws a shaft as a round badge with a dashed spoke to each member's
symbol. The badge sits at the centre of its members, lifted above them when
they are in a row. Click the badge or a spoke to select the shaft; selected
or hovered, its members are ringed.

**Heat exchangers.** A `heatExchanger` branch is one pass of a two-stream
exchanger, and the branch its `otherBranch` names is the other pass (section
4.3.20). The two passes need not share a node. The canvas draws a dashed
thermal link between their symbols and marks the other pass with a small
exchanger badge. Hovering or selecting either pass highlights both and the
link. Click the link to select the exchanger. The hover card lists both
passes and, after a steady run, the duty, effectiveness, NTU and approach
temperature. The link shows the duty, and with **Color by** set to an
exchanger quantity it takes the ramp color.

A new exchanger, drawn from **Parts** or retyped from another branch, waits
for its other stream: the hint reads _click the branch that carries the other
stream_. Click that branch to pair them, or press Escape to pair later. The
pairing is its own undo step. Deleting the other pass, or a node it ends on,
clears the exchanger's **Other stream**, and validation asks for one until
you pick it. A duplicated or pasted exchanger keeps its pairing when its
other pass was copied too, and otherwise asks for its own.

While a tool is armed, the ports on eligible nodes grow and take the selection
color. Before a source is picked, eligible means "can start this kind of
connection"; after, it means "is a legal partner for that source". The highlight
is a live map of where the connection may go.

**Escape** unwinds one level at a time: an open type list, a member picker, a
context menu, a part waiting to be placed, the pending source node, the armed
tool. Clicking empty canvas drops a pending source and clears the selection, but
leaves the tool armed.

Connection rules are enforced on creation, with a red banner that explains a
rejection: fluid branches and interfaces join only fluid nodes; conduction and
radiation join only thermal nodes; convection needs one fluid end and one
thermal end. The
banner stays until your next action.

Connecting to a group container asks **Select member node** when more than one
member qualifies, and connects directly when exactly one does.

**To select,** click an element (an interface is picked anywhere along its
dotted tie, a shaft by its badge or a spoke); the property panel shows it, and after a
converged run its solved values head the panel (section 6.5). A drag on empty
canvas selects the nodes the box touches. Shift-click toggles an element, and
Shift-drag adds a box to the selection; clicking empty canvas clears it. A bar
above the selection offers, for a single connection or interface, its type
button, then **Duplicate** (Ctrl/Cmd+D: one copy, offset beside the original;
a single connection or interface is copied in parallel) and **Delete**.
Duplicating a shaft copies it together with parallel copies of its machines,
because a machine sits on one shaft. Duplicating, or copying and pasting,
nodes copies a shaft when all of its machines come along. Deleting a shaft
leaves its machines. Deleting a machine takes it off its shaft, and a shaft
left with no machines goes with it.
**More selection actions** holds **Repeat as chain…** and **Split…** (section
3.13) and **Create subnetwork**. Right-click an element for the same actions,
with **Change type…** first on a connection.

**Groups.** Select two or more nodes and choose **Create subnetwork**; a colored
container appears. Double-click it, or use **Open tab** in its property panel,
to work on its members in their own tab, with ghost ports for connections that
cross the boundary (drawn dashed on the main canvas). **Ungroup** returns the
members to the main canvas in place. Groups never affect results.

**Notes.** Place a note and type. Double-click to edit in place; Escape
discards, Cmd/Ctrl+Enter commits. A note grows with its text until you drag its
corner handle, which fixes its size; the text then scrolls inside. Clearing
**Width** or **Height** in the panel fits the note to its text again. A note in
a subnetwork tab stays there.

### 6.5 Property panel

With nothing selected the panel reads _Select a node, branch, or group to edit
properties._ Otherwise its title names the selection: **Node**, **Solid node**,
**Branch**, **Conductor**, **Interface**, **Shaft**, **Subnetwork**, **Note** or **N
selected**.

**Results.** After a converged steady run, or a transient with at least two
time steps, a **Results (N)** section opens at the top with every solved value
of the selection (for a multi-selection, of each element in it), in your display
units: a node's pressure, temperature and density, a branch's mass flow,
pressure drop, velocity, Reynolds number and the rest. For a transient the
values are those at the dock's time step. A result computed before the last
edit is marked **stale**.

**Fluid node.** **Label**, **Type** (Internal or Boundary), **Subnetwork**,
**Fluid** when named fluids exist, and **Position (m)** as **X**, **Y**, **Z**.
Then the conditions: **Pressure**, **Temperature**, **Volume** for internal
nodes, **Trapped gas cushion** with **Initial gas volume** and **Polytropic
index (1.0–1.4)**, and **Heat input**. Boundary nodes add **Pressure schedule**
and **Temperature schedule** tables. Physical **Position (m)** is separate from
the diagram position.

Real-fluid nodes add a **State variable** selector, **Temperature** or **Vapour
quality**. The two are exclusive (section 3.2), so choosing one clears the
other. Quality is not offered for the analytic fluid models, which have no
saturation dome. When a convection conductor uses cryogenic front transport,
boundary nodes gain **Cryogenic front inlet** on [0,1]: 1 marks a cryogenic
inlet, blank or 0 a warm boundary. When the network declares species, every node
gains a **Composition** group with one mass fraction per species, a running sum
and **Normalize to 1**. Partial entry is allowed; the sum must reach 1 to solve.

An internal node also offers **Reacting junction (combustor)**. Turning it on
selects the CEA propellant pair and efficiency, the named ideal-gas product
fluid and the oxidizer or fuel role of each inbound branch. Validation enforces
the restrictions of section 3.9.2.

**Solid node.** **Label**, **Type** (Solid or Ambient), **Subnetwork**,
**Position (m)**, **Temperature**, **Mass** and **cp** for solids, and **Heat
Input**. Ambient nodes add a **Temperature schedule**. **cp** offers all five
specific-heat forms and shows the source and validity range of catalog
materials.

**Branch.** **Label**, **From**, **To**, **Initial flow guess**, and **Component
Type** grouped as **Common**, **Advanced** and **Custom**, followed by the
parameters of the chosen type (Appendix A). **From** and **To** are dropdowns:
picking another node moves that end in place and keeps the branch's id, label and
parameters. The list is organized by subnetwork, so an end can move into a
group, out of one or between two without redrawing the branch. Conductors have
the same **From** and **To**, filtered to ends legal for their kind. **Initial
flow guess** is the Newton warm start `initialMdot`; left blank it reads
_Auto (0.1 kg/s)_ and does not constrain the solution. The exception is a
transient pipe with **Fluid inertia** on, which uses it as ṁ at t = 0 in its
(L/A)·dṁ/dt term. There it is an initial condition: set it to the real starting
flow, 0 for fluid at rest behind a closed valve. **Phase draw** sets `draw`
(section 4.1.7) for the components that take it: **From end takes** and **To
end takes** each offer **Mixture (node state)**, **Saturated liquid** and
**Saturated vapor**.

A heat exchanger's **Other stream** lists the branches that can carry its
other stream. **Pick on canvas** waits for a click on one, and **Go to**
selects the current one. The panel of that branch ends with a **Heat
exchanger** section that names the exchanger (click it to select the
exchanger). Both panels show the validation messages about the pairing.

Pipes have a **Friction** selector, **Correlation (Swamee–Jain)** or **Constant
f**. The constant form is a separate mode because absent and zero mean different
things: `frictionFactor: 0` is a frictionless pipe. **Tapered outlet** reveals
**Outlet diameter** (`diameterOut`); friction uses the mean diameter, and the
hint says whether the endpoint areas feed the acceleration and kinetic-energy
terms. Heated pipes add a **Boiling model** selector, **UA·ΔT only** or
**Miropolskii film boiling**. To split a pipe into segments, use **Split…**
(section 3.13).

A `customResistance` branch edits its K(Re) curve in place, as a grid of
Reynolds–K points beside the point count, the Reynolds span and the K the last
solve interpolated. **Make K depend on Reynolds** promotes a constant K to a
flat table, so the closure gains a shape without changing K, and **Replace with
constant K** collapses a table back. Only the table form needs a diameter.

**Conductor.** **Label**, **From**, **To** and **Kind**, then the kind's
parameters. Convection conductors have a heat-transfer-model editor with
per-model inputs and suitability warnings; **Specified h (constant or
equation)** takes a number or an equation (the `custom` model).

**Interface.** **Label**, **From**, **To** and **Type** (Piston, Bellows or
Diaphragm), then **Area**, the optional fields the type accepts (section 3.14:
**Mass**, **Spring rate**, **Preload**, **Damping**, **Seal friction**,
**Friction velocity**, **Pressure difference held**, **Initial position**,
**Initial velocity**) and the **Lower stop** and **Upper stop**. Lengths,
areas, pressures and velocities use your display units; mass, spring rate,
forces and damping are in kg, N/m, N and N·s/m. A blank optional field is
absent. Changing **Type** keeps the label, the ends, the area, the stops and
every field the new type accepts, drops the rest, and gives a bellows its
required spring rate. Validation messages about the interface, such as a stop
that empties a chamber, appear below the fields. After a run, the **Results**
section shows its position, velocity, chamber volumes, forces and whether it is
on a stop.

**Shaft.** **Label** and **Members**. Each member row has a remove button, the
machine's name (click it to select the branch) and its **Gear ratio** (blank
is 1). **Add** lists the machines that are on no shaft yet. **Rotor** holds
**Speed** (rpm), **Inertia** (kg·m²), **Bearing friction** and **Motor
torque** (N·m) and **Damping** (N·m·s/rad), all formula-capable. A transient
model adds the **Motor torque schedule**. Validation messages about the shaft
appear below the fields. After a run, **Torque balance** shows the speed, each
member's torque and power on the shaft (positive drives it), the motor torque,
the losses and the net torque, at the selected time step in a transient. The
**Results** section lists the shaft's speed and torque channels for plotting.
A pump, turbine or compressor's own panel ends with a **Shaft** section: the
shaft that drives it (click to select it), or **Put on a new shaft**.

**Subnetwork.** **Label**, position, member count, **Open tab**, **Ungroup**.

**Note.** **Text**, **X**, **Y**, **Width**, **Height**, **Delete note**.

**Multi-selection** groups the selection by kind and edits shared numeric fields
in bulk, marking differing values **Mixed**. Interfaces in a multi-selection
are counted and edited one at a time. Labels, endpoints, schedules, gas
cushions, property specs, convection models and physical positions are not
bulk-edited.

**Formula fields** carry the **f(x)** button of section 3.10, which opens a
browser of the model's references. Typing in the field offers autocomplete
(Ctrl+Space opens it; Tab or Enter accepts), and the resolved references show as
read-only chips.

### 6.6 Setup

The **Setup** tab holds everything global about the model, in six sections:
**Solver**, **Physics**, **Fluids**, **Species**, **Units** and
**Extensibility**. It opens on **Solver**, and leaving the tab returns it there.
Rows in the outline's **Setup** section open the tab on the section they name.

These settings belong to the active variant (section 6.12): editing them while a
variant is active records the change in that variant.

Every section has the same layout: one row per setting, label on the left,
control on the right and a line of help under the control (on a narrow window
the label sits above). A setting the current configuration ignores stays visible
but disabled, with **No effect now:** and the reason in place of its help, so you
can see what would bring it into play. Settings most models never change sit in
collapsed **Advanced** groups whose header reads **Defaults** (or **All
published values**) or the number of settings you changed; a group with a
change opens by itself.

**Solver** opens with a one-line summary of the configuration (mode, stepping,
step count, globalization; tolerance, iterations, relaxation) and, when the
model calls for it, a **Suggested for this model** box with the advisor's
recommendations, their reasons and one **Apply suggestions** button (flux-term
suggestions appear on **Physics** instead). **Mode and time** holds **Mode**,
**End time**, **Stepping** (**Fixed dt** or **Adaptive**) and **Time step**, or
for adaptive stepping **Initial dt**, **Min dt**, **Max dt** and **Relative
tolerance**, in your time unit. In steady mode these rows are dimmed, since
steady solves have no time axis. **Convergence** holds **Tolerance**, **Max
iterations** and **Relaxation** (empty means 1, full Newton steps; new models
start at 0.9). Two **Advanced** groups follow: **Error control** (adaptive
only: **Safety factor**, and the **Pressure floor** and **Temperature floor**
that scale each state's error as abs + rel·|y|) and **Newton strategy**:
**Steady solver** (pseudo-transient continuation or direct Newton),
**Globalization** (trust region or line search), **Jacobian** (hybrid
analytic/FD or finite difference) and the experimental **Re-certify after
coupling** (transient only). The defaults suit every shipped example. Change
them only when a solve will not converge.

**Physics** opens with a summary that names the formulation the flags select.
**Momentum and energy** holds **Momentum flux** (the convective-acceleration term
ΔP = (ṁ/A)²·(1/ρ_out − 1/ρ_in)) and **Kinetic energy** (branches transport
ṁ·(h + V²/2)); together they make the network quasi-1-D. **Transonic
handling** holds the **Flux scheme** (limited upwind or central), which has no
effect until momentum flux is on, and the **Second-law audit**, on by default,
which applies only to steady solves with momentum flux and the central scheme.
The **Advanced** group **Closure calibration** exposes the empirical constants
of the Dittus–Boelter, Miropolskii and Swamee–Jain correlations, each with its
formula, and the `solidCpScale` material multiplier. Each field shows its
published value as a placeholder; clearing it returns to the published value,
and a changed field names the published value beside it. Solver numerics cannot
be reached from here (see `crates/core/src/closure_params.rs`).

**Fluids** lists the default fluid first (for nodes with no fluid assignment),
then each named fluid with its **Name** and **Delete fluid**; **Add fluid**
adds another isolated continuum. Every fluid has the same editor: a **Model** of
**Incompressible**, **Ideal gas**, **Expandable liquid**, **Real fluid
(CoolProp)** or **Incompressible coolant (CoolProp INCOMP)**, then a preset
(**Water**, **Air**, **Water expandable**, its constants shown read-only in SI)
or **Custom**, which copies the preset's constants into editable fields. Real
fluids replace the preset with a searchable 124-fluid catalog (favorites first,
then search by name, alias or CAS number) and the **Property backend**. Fluids
without a transport model are marked and offer **Network carries its own
transport (transport: external)**. Coolants have a searchable list and their
concentration.

**Species** turns multi-species transport on and off. The **Roster** is one
table of species names and molecular weights, with a column for each optional
property you turn on (specific heat, formation enthalpy, viscosity), whole
columns because the solver rejects a ragged set. **Reactions** lists the
Arrhenius reactions, each headed by its equation. Stoichiometry is entered per
declared species, so a reaction cannot name a species the roster lacks.
Renaming a species renames it in the reactions. Removing one removes it from
them, and a reaction left with an empty side goes too. Removing the last species
removes the block, along with node mass fractions that named it. Species
transport needs a single ideal-gas continuum, and the section says so when the
network cannot support it.

**Units** sets the display preset and the unit of each quantity.
**Extensibility** holds the registers, logic-rules and controllers JSON editors.
Each applies as a whole; JSON that does not parse or does not fit the schema is
reported and changes nothing.

![The Setup tab on its Solver section](figures/user-manual/configuration-view.png)

_Figure 6-2. The Setup tab on its Solver section: the section tabs across the
top, the solver summary, a suggestion for this model, the time rows dimmed
because the model is steady, and the convergence settings with their help, above
the collapsed Newton strategy group._

### 6.7 Running a model

Click **Run**. Validation runs first, and a model with issues does not solve: the
status bar shows the count, and its list selects each offending element on the
canvas. Progress appears in the toolbar. You stay on the **Model** tab; the
results dock opens under the canvas, unless you collapsed it earlier in the
session, and a transient's plot fills in live. **Cancel** stops the run and keeps
the partial trajectory, labeled partial. On the desktop the solver stops at its
next check. In the browser the worker is terminated, and the partial data is the
last progress report (section 5.3).

### 6.8 Results

#### The results dock

Every run opens the results dock under the canvas, at about a third of its
height on a tall window and never shorter than a readable chart. Drag its top
edge to resize it. The collapse button shrinks it to a one-line strip with the
run's outcome and **Show results**, and the dock then stays collapsed for every
later run of the session until you expand it. The expand button opens the
**Results** tab, the maximized dock. The header names the displayed run and its
outcome (and **stale** when the model changed after it), and shows **⚠ N
findings** when the solved result has something to report: near-sonic flow, a
dominant loss, reverse flow. The tooltip names each finding; a click lists them,
and **Select** shows the element on the diagram. Findings belong to a run. The
status bar's issue count belongs to the model's live check.

- **Steady runs** open on compact **Nodes** and **Branches** tables, plus
  **Solid nodes** and **Conductors** when present: pressure, temperature,
  density and quality per node; mass flow, velocity, ΔP and Reynolds number per
  branch, in your display units, with Δ columns against a pinned baseline. Click
  a header to sort and a row to select that element. **Tables CSV** downloads
  them. **Profile** swaps the tables for the quantity along the main flow path
  (below). For a free-form plot, choose **New custom view** from the profile's
  **⋯** menu.
- **Transient runs** open on a plot, with the time control in the header.

#### Time control

A transient result has one time: the time control in the dock header (play and
pause, step back, the slider, step forward, and **t = … / end**). Play replays
the run in about six seconds; **Space** plays or pauses while the pointer is
over the dock. The canvas colors and labels, the property panel's values, the
result tables and the plot cursor all read the same time, so scrubbing one moves
them all. On the plot, click to move the cursor, drag the cursor line to scrub,
or press **←**, **→**, **Home** or **End** with the pointer over the chart.

#### Views

Results are read through views, one chip each:

| View                   | What it draws                                                          |
| ---------------------- | ---------------------------------------------------------------------- |
| **Pressure**           | Node pressure against time (transient)                                 |
| **Temperature**        | Fluid and wall temperature against time (transient)                    |
| **Mass flow**          | Branch mass flow against time (transient)                              |
| **Quality**            | Vapor quality against time (two-phase results only)                    |
| **Profile**            | Pressure, temperature, mass flow or quality along the main flow path   |
| **Custom**             | Any channels on any axis (**+ New view** on a transient result, **⋯ → New custom view** on a steady one) |

The active custom view's **⋯** menu has **Rename** (or double-click its tab),
**Duplicate** and **Close view**. A custom view with no series shows an **Add
series** button that opens the channel picker. A steady custom view starts on
the main path's pressures.

A quantity view never opens empty. The **default-series rule** picks its
series; the **ⓘ** after the view chips shows the rule as applied.

1. Elements whose value does not change during the run are never series. A
   constant boundary, such as a fixed-pressure reservoir or an ambient sink, is
   drawn as a **boundary reference** instead (at most two): a thin dashed line
   labeled with its name and value at the right edge, drawn only inside the
   plotted series' range, so it never stretches the axis. **⋯ → Boundary
   values** hides them.
2. **Anchors first**, at most three: storage nodes (internal nodes with at least
   ten times the median internal-node volume: tanks, plenums, chambers) and
   boundaries whose value moves (a schedule or a controller). One anchor per
   place: an anchor named like an earlier one (ignoring a trailing
   parenthetical, so "Chamber" and "Chamber (reacting junction)" match) or at the
   same physical position is skipped for the next distinct one.
3. **Long chains are sampled.** When the flow path with the most stations holds
   eight or more candidates, five stations spaced evenly along it are plotted.
   For temperature, the walls tied to those stations are sampled, so the
   20-segment chilldown shows walls 1, 6, 11, 15 and 20.
4. **Otherwise the largest ranges** over the run fill the view, up to six series
   in all.

A transient opens on **Pressure**, or on **Temperature** for a thermal transient
whose wall temperatures swing more than its pressures (a chilldown). Each view
keeps its own series, so switching views never loses a choice. Removing or
adding a series hands the view to you; **Reset to auto** gives it back to the
rule.

**The legend** is one row above the plot. It starts with the read-out time
(**t = 42 s**: the time cursor, or the sample under the pointer while you hover
the plot), then one item per series: its color, its name and its value there, in
your display units and precision, so scrubbing reads every series at once. Click
an item to hide or show its line. **Alt**-click shows only that series
(Alt-click again for all). Hover an item to highlight its line and show its
**×**, which removes the series. Items that do not fit go under **+N more**.
**Add series**, **Fit** (while zoomed) and **⋯** sit at the right of the row.

**Plotting from the canvas.** Select an element on the diagram and the active
view previews its series as a white dashed line, listed last in the legend as
_Preview: …_ with **Keep**. **Keep** pins it, and selecting something else moves
the preview. **Add series** opens the channel picker: a search box, an
element-type filter, a sort by quantity or element, whole sets (every node
pressure, every branch mass flow, …) and the full channel list with each
channel's value. A row adds or removes its channel, and **Clear** empties the
view.

#### Custom views and x axes

A **Custom** view is a free-form plot: an x axis and a list of channels.

| Axis                   | What runs along the bottom                            |
| ---------------------- | ----------------------------------------------------- |
| **Time**               | The transient sample axis (transient results only)    |
| **Station along path** | Distance through the network along a chosen flow path |
| **Position X / Y / Z** | The element's physical coordinate in meters           |
| **Element order**      | Position in the model, the axis that always exists    |

On **Time**, a channel is a series: three node pressures draw three lines, each
tracing one element through the run. On any other axis, a channel is a point:
three node pressures draw one line across the network, with a line per quantity
so pressure and temperature keep their own scales.

Node pressures against **Station along path** form the hydraulic grade line. The
**Profile** view draws it on the main flow path: the one with the most
throughput, then the most stations, walked downstream from where mass enters.
The path is named above the plot (**Path: LOX source → Exhaust**) and becomes a
selector when the solved flow offers more than one route: one per outlet of a
tee, one per stream of a counterflow pair, or a closed loop. The model declares
no flow direction. OpenFLUME orients the network by the solved mass-flow signs,
so reverse flow is drawn the right way round. Quantities that belong to a span,
such as a branch's mass flow or pressure drop, are drawn as stairs on a spatial
axis. **Station** is a real distance when every component on the path has a
length or its ends have physical positions, and otherwise a station index that
says so. An element with no coordinate on the chosen axis is left out and named,
never placed at zero.

#### Working with a plot

The plot fills the dock; on the Results tab it fills the page down to the
collapsed sections. A time axis spans the run exactly, and the grid has one line
per labeled tick, at 1-2-5 steps that never crowd. The time cursor is a thin
accent line with a handle at the top; drag it, or click the plot, to scrub. The
plot has no tool modes. **Drag** zooms into a box, **Shift + drag** pans, and
**Ctrl/Cmd + scroll** or pinch zooms; **Fit** appears while zoomed, and a
double-click does the same. Hovering shows the nearest sample of every series,
with value and unit, in a tooltip and in the legend. The rest is in the **⋯**
menu:

- **Compare runs**: overlay up to four other recorded runs. Each overlaid run
  has its own dash pattern and keeps the color of the channel it mirrors. A
  **Runs** key above the legend shows each run's line, and every series is named
  "element · run". Each overlay is resolved against its own captured model and
  interpolated onto the plot's axis, so runs on different time steps line up,
  and where an overlay has no data the line stops. A pinned baseline run
  (section 6.12) is overlaid on every view the same way.
- **Export this view**: **Copy CSV**, **CSV** and **SVG** (dark or light) of the
  visible series, with the run's provenance. The SVG matches the view on screen:
  its zoom, its log scale, the same ticks. **Channels CSV (this view)** and
  **Channels CSV (all)** write the channel tables with provenance. A transient
  channel export is a plottable table: time first, one column per channel,
  blank cells where a channel has no finite sample. There is no PNG export.
- **Plot options**: log scale (for quantities that stay positive), sample
  markers, grid, boundary values, legend, show or hide all, line width and plot
  height.

#### The Results tab

The **Results** tab is the maximized dock. Its title is the run selector: it
names the displayed run and switches between **Latest run** and each earlier run,
with the outcome badge, the run's iterations or accepted steps, any **partial**
or baseline tag and the same time control. Banners announce a failed run, a
canceled partial run, or a stale result: _Results are from an earlier model
state. Rerun before using these values for a design decision._ Below the views
and the plot are the **Findings**, deterministic readings of the result (the
component that dominates the pressure drop, branches running backward,
near-sonic or sonic flow, mass that does not balance at a steady junction,
solver advisories), each selecting the element it is about. Then come the
collapsible **Run details**, **Result tables**, **Solver diary** and **Run
history**.

The **Nodes** table under **Result tables** ends with the composition of a
`realMixture` run: one column per component for **Mass fraction (*name*)**,
**Mole fraction (*name*)**, **Partial pressure (*name*)** and **Condensate
fraction (*name*)**, at the final time of a transient. A node that does not
hold the component shows a dash. The compact tables of the dock leave them
out.

### 6.9 Parameter sweeps

The **Sweep** tab varies one scalar parameter. Jobs are session-only: they are
never written to the model file or to browser storage. For larger studies,
`openflume sweep model.fn --param 'branches[o].component.cd=0.55,0.60,0.65'`
([Command line](cli.md#sweep)) and `openflume.sweep`
([Python package](python.md#parallel-sweeps)) run in parallel on all cores and
take any number of parameters, addressed by path into the model.

Under **Define a sweep**, pick a **Sweep target** from the grouped list of
settings, fluid-node, solid-node, branch, conductor, interface and shaft fields
(with a filter box
for large models), then set **Start**, **End** and **Variants** (1 to 25,
linear spacing including both ends). Values are in SI whatever the display
units. **Run sweep** creates and starts the job, **Create** defines it without
running, and **New sweep** resets the form.

Variants solve one at a time on the editor's solver runner. A failed variant is
recorded and the sweep continues. Each job solves a frozen, hashed snapshot of
the model, so a later edit raises a staleness banner and does not change what is
being compared. A sweep never touches the model, the text buffer, the undo
history or autosave. Each job has **Start**, **Cancel**, **Rerun incomplete**,
**Rerun all**, **Discard**, **Export CSV** and **Export JSON**.

The variant table reports value, status, convergence, solve detail, diary event
count, peak absolute mass flow, pressure and temperature ranges, and duration.
**Promote** on a completed row creates a saved simulation variant named after
the swept value, with the swept field as its patch and the run filed under it.
That is how a sweep result outlives the session.

### 6.10 Model text and model table

**Text view** opens **Model text**, a full-workspace editor over the `.fn` text
of the model. Keystrokes stay local until **Apply** (Cmd/Ctrl+Enter), which
commits valid text as one undoable history entry. Invalid text stays in the
editor with line-level diagnostics under **Text problems** and never reaches
the model. Selection syncs with the diagram both ways.

![The Model text dialog showing the lossless text projection of the spacecraft radiator panel model](figures/user-manual/model-text-view.png)

_Figure 6-3. Model text over the spacecraft radiator panel example, with
**Apply** and **Revert** in the header and an up-to-date status._

**Table view** opens **Model table**, every element in sortable tables,
including a searchable notes table, with a validation summary.

### 6.11 Project outline

The **Outline** tab of the left dock is a searchable tree over the whole project.
A filter box narrows every section at once.

At the top sits the variant picker (section 6.12), which switches the active
variant and marks everything below as belonging to it. Below it:

- **Setup**: Solver, Physics, Fluids (one child row per named fluid), Species,
  Units and Extensibility, each with its current value. A click opens the
  Setup tab on that section.
- **Element sections**: fluid nodes, branches, solid nodes, conductors,
  interfaces, shafts, subnetworks and notes. Each row carries the symbol the canvas draws: a circle
  for an internal node, a rounded square for a boundary, a diamond for a solid
  (dashed when ambient), and the component's P&ID glyph for branches and
  conductors. A click selects the element and brings it into view.
- **Results**: every recorded run, newest first, tagged with the variant that
  produced it.

Hovering an element row opens a summary card: what the element is, its ends,
the two or three parameters that define it and, when a run is displayed, its
solved values.

A row that needs attention carries an icon at its right edge: an amber triangle
when a readiness check flags it, a red circle when a validation error names it.
The icon's tooltip and the row's summary card give the check and its detail
("Connect every node: …") or the error text. Healthy rows carry nothing, so
problems stand out. A collapsed section shows the
worst icon among its rows.

Drag elements to reorder them within their section. Order is presentation: it
round-trips through the `.fn` file and is undoable, but never makes results
stale. Reordering is disabled while the filter is active.

### 6.12 Simulation variants

A model file can carry named **variants**: versions of the same network that
differ in settings, parameters or topology. The file body is the implicit
**Base** variant. Each other variant is a sparse patch of what it changes, so
edits to the base reach every variant that does not override them.

The variant picker at the top of the outline switches between them and offers
**New variant from current**, plus rename, duplicate and delete on each row.
A new variant branches from the active one.

While a variant is active, every edit goes into its patch and the base is left
alone. The one exception is the model name, which identifies the file and always
edits the base. Rows the variant overrides are marked **M**, with the base value
in their hover card, and the picker shows how many changes the variant carries.
The variant's name also appears in the toolbar.

Variants are saved in the `.fn` file and travel with the model.

**Runs and comparison.** Each run is filed under the variant that was active
when it started, and the outline's **Results** list shows that variant's name.
Click a run to display it. Click the star beside another run to pin it as the
comparison baseline; the star stays gold while the pin holds. The baseline can
come from a different variant, which is how variants are compared: the Δ columns
and the dashed chart overlay show one variant against the other.

Loading a different model clears the run list.

**Saving results.** Results are not stored in the `.fn` file, which stays a model
description. They are mirrored into local storage, so a reload keeps them, and
restored runs whose model has changed show as stale. They are also written to a
portable `<model>.runs.json` sidecar beside the model. **Save** in the toolbar
writes both files whenever there are runs. **Save results** in **Run history**,
or **Save runs** in the outline's **Results** section, writes the sidecar alone. Loading a `.runs.json` through **Load**
attaches its runs to the open model. Saving always writes the whole file, base
and every variant.

**Discarding results.** Discard one run from its row in **Run history** or the
outline, or drop the list with **Discard all**. Both ask first,
naming what will go, because discarding is permanent: Undo does not cover it,
and it clears the stored copy too, so a reload does not bring the runs back.
Save the sidecar first if the results matter. The model is never touched.

### 6.13 Keyboard shortcuts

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
| Ctrl/Cmd+Enter     | Model text    | Apply edits                                          |
| Arrow keys         | Focused chart | Step the chart cursor                                |

Canvas shortcuts act only while no text field has focus and no dialog or
command palette is open, so typing a name or a value never places a part. They
appear in the tooltips of the Parts panel and the view cluster, and in the
command palette beside the matching commands. In a text field, Ctrl/Cmd+Z undoes
the field's text, not the model.

### 6.14 Validation messages

Validation runs on every model change, debounced, and again before any solve.
Issues appear in four places: the status bar, whose list selects the offending
element; the **Model table** summary; line-level diagnostics in **Model text**;
and red banners on the canvas for rejected connections. A solver failure that is
not a model defect, such as a user component that raises an error, is reported
as the run's error with the solver's message.

## 7. Example problems

Twenty-eight models ship with the program, under **Examples** in the toolbar.
_Verify-by-inspection_ holds a case whose answer you can check by hand.
_Propulsion_, _Thermal control_, _Cryogenics_ and _Fluid systems_ group the
engineering models by domain. _Benchmarks_ reproduce published results.

Loading an example replaces the open network, so save your work first. Every
example is a plain `NetworkConfig`, and the quickest way to start a model of
your own is to load the nearest example and edit it.

### 7.1 Sanity: orifice hand-calc

_Verify-by-inspection · steady · incompressible_

**Problem.** Water at constant density flows between two fixed-pressure
boundaries through one orifice.

**Model.** Two boundary nodes and one `orifice` branch. A note on the canvas
gives the expected answer.

**Check.** The solved mass flow matches $C_d A \sqrt{2\rho\Delta P} \approx
0.8485$ kg/s within 0.5 %. It is the smallest case that exercises the whole
chain (decode, validate, assemble, Newton solve, report), so run it first after
any change to an installation.

### 7.2 Three-pipe junction

_Fluid systems · steady · incompressible water_

**Problem.** The classic split-flow problem: an inlet at 300 kPa feeds a
junction that discharges through two pipes to two lower-pressure outlets.

**Model.** Four fluid nodes (an inlet boundary, an internal junction, two outlet
boundaries) joined by three `pipe` branches of different length and diameter.
Tolerance 1×10⁻⁹, 500 maximum iterations, relaxation 0.9.

**Check.** Inflow equals the sum of the two outflows to solver tolerance, and the
junction pressure lies between the inlet and outlet pressures. The
smaller-diameter leg carries less flow. Modify this case first when you learn the
program: change a diameter and watch the split move.

### 7.3 Tank blowdown

_Fluid systems · transient · ideal-gas air_

**Problem.** A 0.1 m³ tank of air, initially at 500 kPa and 300 K, vents to
atmosphere through an orifice over 5 s.

**Model.** One internal node with volume, one ambient boundary node and one
orifice branch. Fixed step of 0.01 s.

**Check.** Tank pressure decays monotonically toward 101 325 Pa. Tank
temperature falls well below 300 K, because the internal-energy storage
formulation captures adiabatic expansion cooling, $T \propto m^{\gamma-1}$ for an
ideal gas. A model that holds the tank at 300 K has lost the flow-work term.
Discharged mass agrees with a Runge–Kutta reference to 0.5 %.

![Tank pressure during adiabatic choked blowdown, numerical solution against the Runge–Kutta reference](validation/figures/tank/fig03-blowdown-pressure.svg)

![Tank temperature during adiabatic choked blowdown, numerical solution against the Runge–Kutta reference](validation/figures/tank/fig04-blowdown-temperature.svg)

_Figure 7-1 (top) and 7-2 (bottom). The adiabatic choked-blowdown verification
case of
[`docs/validation/tank-transient-report.md`](validation/tank-transient-report.md):
tank pressure and temperature against the Runge–Kutta reference. An isothermal
model would draw the temperature as a horizontal line._

### 7.4 Water distribution network

_Fluid systems · steady · incompressible water_

**Problem.** A pumped distribution tree serves three demand legs at different
elevations.

**Model.** Eleven fluid nodes and twelve branches: a `pump`, pipes and elevation
changes.

**Check.** The pump runs at the intersection of its curve and the system
resistance, the delivered flow equals the sum of the legs, and the highest leg
sees the lowest pressure. Raising one leg's elevation reduces its flow. Use this
example to see the `elevationChange` sign convention at work.

### 7.5 Heated pipe with radiating wall

_Thermal control · steady · incompressible water, conjugate_

**Problem.** Water flows through a pipe whose wall is resolved as solid thermal
mass. Each of two wall segments carries a 5 kW heat source, convects to the
water inside it, conducts axially to the other segment and radiates to a 300 K
ambient.

**Model.** Four fluid nodes (two boundaries, two internal), two solid wall nodes
and one ambient node, three branches (two pipes and an outlet orifice), and five
conductors: two convection, one conduction and two radiation.

**Check.** The global energy balance closes: of the 10 kW of wall heat, about
9.2 kW convects into the water and about 0.8 kW radiates to ambient. The water
warms along the flow, from 300 K to about 302.6 K, so the downstream wall runs
slightly hotter than the upstream one (about 400.0 K against 399.4 K), and about
15 W conducts from Wall 2 back to Wall 1. It is the smallest model with
conduction, convection and radiation together, and the template to start a
conjugate model from.

### 7.6 Spacecraft radiator panel (ammonia loop heat pipe)

_Thermal control · steady · real-fluid ammonia, conjugate_

**Problem.** An ammonia loop heat pipe rejects 350 W of avionics heat through a
four-pass flat radiator panel to deep space.

**Model.** Twenty fluid nodes (the compensation chamber as a saturated-liquid
boundary at 306 K, nineteen internal), twenty-three solid nodes (twenty-two
walls and fins plus the deep-space sink), twenty branches and sixty conductors
(thirteen convection, twenty-six conduction, twenty-one radiation). The wicked
evaporator is a `flowSource` passing the liquid the heat load can boil,
ṁ = 1.02·Q/h_fg ≈ 0.315 g/s. A loop heat pipe's circulation is limited by
evaporation, and the wick supplies whatever capillary head the loop needs, about
68 Pa here. The face sheet conducts in two dimensions in its plane, and the panel
lies in the x–y plane, so the 3D view is meaningful.

**Check.** The panel radiates about 360 W at steady state: the 350 W boiled in
the evaporator plus about 10 W the compensation-chamber boundary adds by
re-saturating the subcooled returning liquid. The vapor leaves the evaporator at
a quality of about 0.98 and condenses at a nearly constant 306 K along the first
passes, and the last strip subcools the liquid by about 6.6 K. Conduction spreads
heat between passes, so the face-sheet temperature varies in both directions;
click the **Temperature** color chip to see it. Use **View options** to hide the
sixty conductors while you work on the flow path.

### 7.7 LOX/RP-1 thruster (combustor)

_Propulsion · steady · mixed EOS, reacting junction, compressible duct, conjugate_

**Problem.** A small regeneratively cooled LOX/RP-1 thruster. Oxidizer and fuel
feeds meet at a chamber, burn and expand through a choked converging–diverging
nozzle. Chamber pressure, mixture ratio and product-gas properties are solved.

**Model.** Three circuits couple at a reacting junction (`config.junctions`; see
[`combustion.md`](combustion.md)):

- **LOX feed**: tank → injector orifice → chamber;
- **RP-1 feed**: tank → 42-station counterflow regenerative jacket → injector
  orifice → chamber;
- **hot gas**: chamber → 42-station choked CD nozzle → exhaust, with
  `momentumFlux` and `kineticEnergy` on. The `exhaust` boundary is set at the
  matched-expansion pressure. A boundary node imposes a static pressure, and at
  a supersonic outlet any other value propagates back into the last interior
  station.

The chamber energy row is the CEA closure $h = \eta\cdot h(T_0(P_c, O/F))$ with
$\eta = 0.9409$. Every gas station carries a three-layer wall (inner liner,
fins, outer shell) with film coefficients into its own RP-1 coolant node.
Product-gas $R$, $\gamma$, $\mu$ and $c_p$ are updated from the same CEA lookup
between outer iterations.

**Check.** After **Run**, the chamber closes on $T = \eta\cdot T_0$ exactly.
Injector mass flows match the orifice closed form at the solved chamber
pressure. The nozzle chokes, and the profile is monotone through the throat with
the default limited-upwind faces (section 4.1.2). The three-layer wall matches
the series–parallel resistance network. A formula-coupled twin, with the same
plumbing but an ordinary chamber node fed by an imposed total mass flow and
coupled through an outer iteration, lands within about 1–2 % on $P_c$ and the
feed flows even with identical CEA-matched gas properties. The difference comes
from the coupling architecture and discretization. Numbers and figures are in
[`docs/validation/combustion-report.md`](validation/combustion-report.md).

**Scope.** Requires `kineticEnergy`; composition is frozen downstream of the
chamber, and reactants enter at standard state. The nozzle is perfectly expanded
by construction, and there is no shock capture (section 1.7). Section 7.8 runs
the same reacting junction as a transient.

### 7.8 LOX/RP-1 thruster (transient startup)

_Propulsion · transient · mixed EOS, reacting junction, compressible duct_

**Problem.** The thruster of section 7.7, started up. LOX and RP-1 feed pressure
ramps from 100 psi to 1000 psi over the first second and holds for one more
(2 s in all), while chamber pressure, mixture ratio and product-gas properties
evolve as the reacting junction fills.

**Model.** The chamber, feed lines and 42-station regenerative jacket of section
7.7, with two changes: every fluid node, gas path and coolant, has a `volume` so
its mass balance integrates $d(\rho V)/dt$, and the LOX and RP-1 tank nodes carry
a `pressureSchedule` ramp. The `exhaust` boundary is fixed at 30 kPa, a
plausible high-altitude ambient. At the low end of the ramp a sea-level boundary
over-expands the nozzle enough to push an unphysical recompression kink into the
last interior station; 30 kPa keeps the profile monotone at both ends of the
ramp. `settings.tolerance` is `1e-7`, against the steady example's `1e-8`,
because the mass-storage row raises the noise floor of the raw residual, and the
tighter bar costs many extra inner Newton iterations for no gain in accuracy.
Outer-loop convergence is certified separately. See
[`combustion.md`](combustion.md#transient-reacting-junctions).

**Check.** Chamber pressure rises monotonically during the ramp, lagging the
feed-pressure schedule as the chamber fills, then holds nearly constant (spread
below 0.01 %). At every instant the chamber's temperature against $P_c$ stays on
the steady CEA curve of section 7.7, because the energy row has no storage
term. The final held state matches a steady solve at the full feed pressure
within 2 % on $P_c$, $T_0$ and O/F. Numbers and a figure of the ramp are in
[`docs/validation/combustion-report.md`](validation/combustion-report.md). The
property panel's junction summary (Pc, O/F, mass flows, product-gas state)
follows the dock's time control.

**Scope.** As in section 7.7. Transient reacting junctions also need a positive
chamber `volume`, and the exhaust boundary is a fixed pressure chosen for this
ramp's range.

### 7.9 Water-water counterflow heat exchanger

_Benchmarks · steady · incompressible water, conjugate_

**Problem.** The counterflow heat exchanger of Example 5 in the GFSSP version 5
manual.

**Model.** Twenty-eight fluid nodes, twelve solid nodes, twenty-six branches
and twenty-four conductors, at twelve passes.

**Check.** The hot and cold outlet temperatures and the duty (about 25.6 kW)
are compared with GFSSP's published values in the
[benchmarks report](validation/benchmarks-report.md), with gates of 1.0 K,
0.5 K and 3 %. It is the program's main conjugate heat-transfer benchmark
against another code.

The same exchanger as one `heatExchanger` element (section 4.3.20) gives a hot
outlet of 295.66 K and a cold outlet of 291.21 K, the ε-NTU values to 1e-10.
The published GFSSP hot outlet is 295.67 K. The 12-segment wall model reaches
296.11 K and 291.14 K; its remaining difference is segmentation error.

![Axial temperature profiles of both streams and the wall in a segmented counterflow heat exchanger](validation/figures/thermal/fig07-hx-profiles.svg)

_Figure 7-3. Axial temperature profiles from the counterflow heat-exchanger case
of the thermal validation suite, which has the same architecture as this
example: per-segment wall solid nodes convecting to both streams. From
[`docs/validation/thermal-network-report.md`](validation/thermal-network-report.md)._

### 7.10 Entrapped-air line

_Benchmarks · transient · incompressible water with gas cushion_

**Problem.** The entrapped-air problem of Lee and Martin, Figure 10 of the GFSSP
manual: a water line closed by a pocket of trapped air oscillates after a valve
operation.

**Model.** Twelve fluid nodes and eleven branches, with fluid inertia on every
pipe segment and a polytropic gas cushion on the downstream node.

**Check.** The first pressure peak is near the published 1.90 MPa, the period
falls between 0.5 and 0.65 s, successive peaks decay, and the late-time mean
approaches the reservoir pressure. The trace agrees with an independent
fourth-order Runge–Kutta rigid-column reference within 8 % at a refined time
step (see the [benchmarks report](validation/benchmarks-report.md)). The case
tests `inertia` and `gasCushion` together; turn either off and the oscillation
disappears.

### 7.11 Cryogenic line cooldown

_Benchmarks · transient · real-fluid hydrogen, conjugate_

**Problem.** The C&R Technologies validation case drawn from NBS Report 9264,
Figure 2 (Brennan et al., 1966): saturated liquid hydrogen at 75 psia enters a
61 m copper line of 15.9 mm inside diameter, initially at 300 K, venting to
0.82 atm.

**Model.** Twenty axial segments: twenty-two fluid nodes, twenty solid nodes,
twenty-one branches and twenty convection conductors. Each segment has a copper
wall mass with the temperature-dependent NIST OFHC-copper specific heat and
Miropolskii film-boiling convection. Fixed 1 s step.

**Check.** The walls chill in sequence from inlet to outlet, segment 1 well
before segment 20, and the first segment ends below 50 K. The NBS 9264
validation of section 8.4 uses a separate, coarser two-phase line model, not this
example.

It is the most demanding shipped example: real-fluid two-phase flow, a moving
front, temperature-dependent solid properties and film boiling at once. It also
shows why axial discretization matters, because a coarse version cannot resolve
the front.

**Discretization.** The inlet mass flow carries a sawtooth with one tooth per
wall quench. Between 15 s and 45 s it rides on a mean of 24 g/s. With twenty
segments it measures 4.0 g/s peak to peak, with a period of 3.6 s: the time the
front takes to cross one 3.05 m segment. With forty segments the period is
1.8 s, below two 1 s steps, so the trace samples it irregularly, and the
amplitude falls to 1.2 g/s. The outlet flow stays within 0.1 g/s of its trend
at both resolutions. The front converges with refinement: it reaches 30.5 m at
44.5 s with twenty segments and 44.1 s with forty, and the outlet at 60.7 s and
60.4 s. The forty-segment model takes 7.6 s to run on an M-series Mac, the
shipped one 1.9 s. Read the inlet-flow oscillation as an artifact of the
segment length.

### 7.12 Extension: cryo tank vent control

_Cryogenics · transient · real-fluid nitrogen_

**Problem.** A pressurized liquid-nitrogen ullage at about 3.2 bar takes a 400 W
parasitic heat leak. A vent valve must hold pressure inside a band.

**Model.** Two fluid nodes and one branch. Logic rules open and close the vent
on a 5 psi hysteresis band between `P_high` and `P_low`, and registers track
`ventOpen`, peak pressure and a vent-event count.

**Check.** Pressure cycles within the band, the valve toggles at the thresholds,
and the final register values report the peak pressure and the number of vent
events. It is the reference example for registers, logic rules and hysteresis:
control without component code.

### 7.13 LH₂ tank no-vent fill

_Cryogenics · transient · real-fluid parahydrogen, conjugate_

**Problem.** SINDA/FLUINT Sample Problem F, model `TVS`: a half-full, saturated
42-inch liquid-hydrogen tank is filled from a colder 60 psia source while a
thermodynamic vent system bleeds liquid continuously.

**Model.** Four fluid nodes, thirty-eight solid nodes, three branches and
sixty-nine conductors. FLUINT's twinned tanks and moveable ties have no schema
equivalent, so both are emulated with registers, logic rules and register
controllers. The liquid and vapor control volumes are boundary nodes whose
pressure and temperature are integrated in logic and imposed each step, with
densities and enthalpies read back from CoolProp parahydrogen, and nine wall
ties move between the twins as the liquid level changes. The ullage can
superheat, and a condensing film on each subcooled dry wall segment sets the
condensation rate.

**Check.** At 15 minutes the model reproduces the reference deck within about
2 %: fill fraction 73.3 % against 73.9, pressure 59.52 psia against 59.72, vapor
temperature 47.8 R against 47.4, liquid temperature 38.9 R against 38.1, and
thermodynamic-vent flow 0.0512 lbm/hr against 0.0522
(`crates/core/tests/lh2_storage_tank.rs` prints and gates these).

**Caveat.** The vapor-cooled shield and the internal heat exchanger are carried
as solid thermal mass but not resolved as flow paths. Their ducts run at
NTU ≈ 29 per node, beyond what the segregated solid–fluid coupling can solve. The
note on the example's canvas (`examples/lh2-tank-no-vent-fill.fn`) gives the
accounting: each is worth about 1 % of the fill energy over 900 s, and the
thermodynamic vent is kept as a sized orifice. Read it before you use this
example as a template.

### 7.14 Capillary circuit (stop + trigger valve)

_Fluid systems · transient · incompressible water, capillary channels_

**Problem.** A capillary-driven circuit with no pump. A sample wicks from a
loaded inlet into a short channel A and a longer delay channel B, which rejoin at
a junction J, then through an outlet channel into a capillary pump that vents to
atmosphere.

**Model.** Five nodes and five `capillaryChannel` branches (section 4.3.19), all
100 µm × 50 µm except the pump. Channel A has 80° walls and a stop valve where
it opens into J; B has 30° walls and twice A's length. The pump is a 1 mm-wide
region represented by a 4 kPa `capillaryPressure` override. Only `inlet` is
`initiallyWet`.

**Check.** The event log shows A's meniscus pinning at J (its Cho burst pressure
is about 0.9 kPa, and nothing supplies it), B wetting J about 45 ms later, and A
`triggered` at that instant without bursting. The merged liquid then wets the
pump inlet, and the pump keeps wicking. All four circuit channels end `full`,
with no `airTrapped` event.

**Caveat.** At the very start A pins briefly at its own entrance: B's faster
front pushes air into J, and for one step that gas back-pressure exceeds A's
weak capillary pull. A vented gas network does this; it is not a numerical
artifact.

### 7.15 Glycol coolant loop

_Fluid systems · steady · `incompCoolant` (INCOMP::MPG[0.4])_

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
ṁ·Δh = 5 kW on the cold plate to 1e-6; the pump's shaft power
Q·ΔP ≈ 13 W as ṁ·Δh across the pump to 0.4 %; 5 kW plus that power out of
the radiator to 1e-5; ṁ·cp·ΔT (2.48 K rise, cp at the mean temperature)
within 0.2 % of 5 kW; the radiator's ε-NTU duty within 0.2 %; supply and return ΔP (8.38 kPa each, Re ≈ 11,400)
against Darcy–Weisbach with Swamee–Jain and the fitted viscosity to 1e-7; and
the tank-to-suction hydrostatic head ρ̄·g·0.5 m to 1e-7.

### 7.16 Coolant distribution unit (plate heat exchanger)

_Fluid systems · steady · `incompCoolant` (INCOMP::MPG[0.3]) and water_

**Problem.** A coolant distribution unit for a lab rack or a data-center row.
A pump circulates 30 % propylene glycol–water through the rack cold plates,
which take 20 kW, and back through a brazed-plate heat exchanger to facility
water at 18 °C.

**Model.** An expansion-tank boundary (150 kPa) sets the loop pressure. A
`pump` (150 kPa shut-off, 1.8 L/s free delivery), 32 mm supply and return lines
and a `resistance` for the cold plates make the glycol loop; the rack return
node carries the 20 kW `heatInput`. The `heatExchanger` on the glycol side
(counterflow, UA = 4000 W/K) names the water-side `resistance` as its
`otherBranch`. Facility water runs from a 300 kPa supply through a balancing
valve to a 200 kPa return, as the named fluid `facility`.

**Check.** About 1.43 kg/s of glycol and 1.42 kg/s of water. The exchanger duty
equals the rack load plus the pump's 84 W of shaft power to 1e-9, with
ε = 0.43, NTU = 0.72 and a 4.9 K approach.
The glycol leaves the rack at 26.5 °C and returns at 22.9 °C; the water leaves
at 21.4 °C (`crates/core/tests/examples.rs`). The pump curve and K values are
illustrative.

### 7.17 LN₂-cooled gas precooler

_Cryogenics · steady · `realFluid` nitrogen_

**Problem.** Warm nitrogen gas at 1 MPa and 0.05 kg/s is cooled for a
cryogenic test article by liquid nitrogen at 250 kPa and 0.032 kg/s, which
boils and leaves as superheated vapor.

**Model.** Flow sources set both flows. The `heatExchanger` on the gas side
(counterflow, UA = 150 W/K) runs in segmented mode with 40 zones, because the
boiling stream has no finite $c_p$ (section 4.3.20).

**Check.** A duty of about 10.76 kW: the gas leaves at 107 K, the boil-off at
224 K, with a 23 K pinch at the cold end. The zone duty is converged in $N$
(40 and 80 zones agree to 1e-4), and a single zone under-predicts it by 9 %
(`crates/core/tests/heat_exchanger.rs`). The run warns of a temperature cross,
which the single counterflow pass delivers.

### 7.18 CubeSat cold-gas thruster

_Propulsion · transient · ideal-gas nitrogen · nozzle_

**Problem.** A 0.5 L nitrogen tank at 20 bar and 300 K feeds a cold-gas
thruster through a 5 bar regulator and an open valve. The `nozzle` has a
0.3 mm throat and an area ratio of 50 and exhausts to 10 Pa.

**Model.** Tank, regulated-line and plenum internal nodes, a `regulator`, a
`valve` and a `nozzle` to a 10 Pa boundary. Fixed step of 1 s to 150 s.

**Check.** While the tank stays above the set pressure (about 80 s), the
plenum holds 5 bar and the thrust holds 60.9 mN within 0.1 %. After that the
thrust falls with the plenum pressure at a fixed vacuum thrust coefficient
(`crates/core/tests/examples.rs`). The tank gas cools from 300 K to 116 K in
the adiabatic blowdown, so the specific impulse falls from 74 s to 48 s.

### 7.19 N₂O self-pressurizing feed

_Propulsion · transient · real-fluid N₂O · injector_

**Problem.** A 5 L run tank of saturated nitrous oxide at 48 bar (2 % vapor
by mass) drains through a 1 m, 10.9 mm feed line and a Dyer `injector`
(12 mm², $C_d$ 0.66) into a chamber held at 20 bar.

**Model.** The run tank and the injector manifold are lumped two-phase
internal nodes; the chamber is a boundary. The feed line draws liquid
(`"draw": { "from": "liquid" }`, section 4.1.7), so it takes saturated
liquid at the tank pressure while the vapor stays in the tank as ullage.
Fixed step of 0.1 s to 4 s.

**Check.** Run-tank pressure and injector flow fall together, from 0.347 kg/s
at 47.1 bar (t = 0.5 s) to 0.320 kg/s at 40.9 bar (t = 4 s), as liquid flashes
in the tank and its quality rises from 0.02 to 0.13. The manifold receives
saturated liquid that has flashed to 0.3 % quality across the line. Without
the draw the line carries the tank mixture, and the flow falls to 0.254 kg/s
at 39.8 bar. The run tank follows the equilibrium tank model of Zimmerman et
al. (AIAA 2013-4045). The example cites no test data.

### 7.20 Electric pump feed (speed ramp)

_Propulsion · transient · incompressible water · pump speed_

**Problem.** An electric pump feeds water from a 3 bar tank through a 2 m,
12 mm line into an injector orifice, as in a cold-flow test. The pump curve is
given at its rated speed of 30 000 rpm.

**Model.** A logic rule sets the register `n` to
`30000 * clamp(t / 1.0, 0.1, 1)` each step, and a register controller writes
it to the pump through `pumpSpeed`. Fixed step of 0.02 s to 2 s.

**Check.** The injector flow rises from 0.19 kg/s to 0.82 kg/s during the
ramp, and after it the flow equals a steady solve at the rated speed to 1e-6
(`crates/core/tests/examples.rs`).

### 7.21 Heat-pipe cold plate

_Thermal control · steady · conjugate heat transfer_

**Problem.** A 60 W processor sits on a copper cold plate. Two horizontal
6 mm water heat pipes with sintered copper wicks carry the heat 0.12 m to a
fan-cooled fin stack.

**Model.** Three solid nodes (die, plate, fin stack), a thermal-paste
`conduction` conductor, a `heatPipe` with `count` 2, and a `convection`
conductor to an air node fed by a fan.

**Check.** The pipes carry the full 60 W across 0.49 K (G = 122 W/K). The
capillary limit governs at 67.2 W, a margin of 0.108. The other limits are
536 W (sonic) and higher. The die runs at 36.5 °C. A tilt of 20° with the
evaporator up, or 80 W on the die, puts the pipes on the capillary limit
(`crates/core/tests/examples.rs`).

### 7.22 Thermoelectric detector cooler

_Thermal control · transient · conjugate heat transfer_

**Problem.** A detector stage with a 2 W load sits on a 40 mm Peltier module
that rejects heat into a water-cooled base.

**Model.** The `thermoelectric` conductor takes the TEC1-12706 ratings. Its
`currentSchedule` ramps the current from 0 to the rated 6.1 A over 1200 s,
slow enough to follow the steady curve.

**Check.** The stage reaches its lowest temperature, −34.3 °C, near 5.6 A,
below the rated current. Above it, Joule heat outweighs the extra Peltier
cooling. The COP falls from 4.2 at 0.6 A to 0.06 there. At every step the
heat rejected equals the heat pumped plus the electrical power.

### 7.23 Phase-change battery buffer

_Thermal control · transient · logic and controllers_

**Problem.** Two identical 4 kg battery packs carry the same pulsed load:
300 W for 2 minutes in every 10, 40 W between pulses. Pack A carries 0.3 kg of
n-eicosane, a paraffin that melts at 308.84 K (35.7 °C) with a latent heat of
247.05 kJ/kg, from the DSC data of Vélez et al. (2015). Pack B carries none.

**Model.** A logic rule sets the load register from `t`, and two register
controllers apply it as each pack's `heatInput`. The wax is a solid node with
`phaseChange` (2 K melting range), tied to pack A through a graphite matrix.
Both packs lose heat to a fan-cooled air duct.

**Check.** Over the last cycle of two hours, pack A peaks at 37.3 °C and
pack B at 39.8 °C. The wax melts during each pulse and refreezes between
pulses, with the melt fraction cycling from 0.61 to 0.87.

### 7.24 Water hammer accumulator

_Fluid systems · transient · wall compliance · diaphragm interface · variants_

**Problem.** A 50 m DN25 steel line (25 mm bore, 3.4 mm wall) carries water at
1.0 m/s from a 20 bar supply to a valve that closes in 20 ms at $t$ = 0.1 s. A
diaphragm accumulator with 0.7 L of nitrogen sits at the valve inlet. Find the
pressure peak at the valve with and without the accumulator.

**Model.** Ten inertial pipe segments of 5 m. Each line node has a wall
compliance $C = V(1/K + D/(Ee))$ with $K$ = 2.2 GPa and $E$ = 200 GPa, which
sets $a$ = 1430 m/s. The gas is an ideal-gas node joined to the valve-inlet node
by a `diaphragm` interface of 0.01 m². The **No accumulator** variant removes
the gas node and the interface with it.

**Check.** Without the accumulator the valve inlet rises 14.5 bar above its
19.7 bar operating pressure, to 34.2 bar, against the Joukowsky surge
$\rho a \Delta v$ = 14.3 bar. With it the peak is 23.2 bar, and the gas volume
falls from 0.70 L to 0.62 L. The example test holds the bare surge within 10 %
of Joukowsky and the accumulator below half of it.

### 7.25 Piston tank blowdown

_Propulsion · transient · piston interface_

**Problem.** A cold-flow piston tank: 1 L of nitrogen at 30 bar behind a free
piston (80 mm bore, 0.3 kg, 20 N seal friction) pushes 2 L of water through a
run valve, a 1 m feed line and an injector into a 1 bar catch tank. There is no
regulator. Find the delivered pressure and the piston travel.

**Model.** Two internal nodes, the ullage (nitrogen) and the propellant (water),
joined by a `piston` interface with a 0.39 m stroke. The run valve opens from
0.2 s to 0.3 s.

**Check.** The ullage expands adiabatically: $P V^{1.4}$ and $T V^{0.4}$ stay at
their initial values within 0.2 % up to the stop. The delivered pressure falls
from 30 bar to 6.6 bar and the gas cools to 190 K. At 16.6 s the piston bottoms
out with 50 mL of water left, the flow stops, and the stop carries the 2.8 kN
pressure load.

### 7.26 Cold-gas turbopump startup

_Propulsion · transient · shaft · turbine · pump_

**Problem.** A cold-flow turbopump test stand: regulated nitrogen at 20 bar
and 300 K drives an impulse turbine on one shaft with a water pump, which
feeds a 2 m, 12 mm line and an injector orifice from a 3 bar tank. The start
valve opens over 0.1 s from rest. Find the spin-up and the steady speed.

**Model.** A `turbine` with `flowModel: "nozzle"` (4.8 mm throat) and the
velocity-ratio efficiency law (peak 0.5 at $U/c_0 = 0.25$, 80 mm mean
diameter), a `pump` with `ratedSpeed` 30 000 rpm and efficiency 0.5, and a
shaft of $3\times10^{-4}$ kg·m² with 0.02 N·m bearing friction starting at
rest. The turbine and pump figures are parametric, not a particular machine.

**Check.** The nozzle chokes at once and passes 82 g/s. The turbine's stall
torque spins the rotor up, its torque falls with $\nu$ while the pump torque
grows as $N^2$, and the shaft settles at 34 250 rpm with 7.27 kW on the
shaft, 41.7 bar at the pump discharge and 0.926 kg/s through the injector.
The pump's 7.2 kW of shaft power at efficiency 0.5 dissipates 3.6 kW into
the water, which leaves the pump 0.93 K warmer
(`crates/core/tests/pump_work.rs`). The example test checks a monotone spin-up, the final speed within 0.1 % of
the steady solve of the same network, and the steady power balance
turbine = pump + friction to $10^{-6}$.

### 7.27 Single-spool gas turbine (NASA T-MATS maps)

_Propulsion · steady · `thermallyPerfectGas` · `fuelAir` burner · shaft · compressor and turbine maps · nozzle_

**Problem.** A single-spool turbojet at sea-level static conditions: the
NASA T-MATS `GasTurbine_SS` example (Chapman et al. 2014), whose steady point
T-MATS publishes against the NPSS turbojet in Table 4 of NASA/TM-2014-218410.
The inputs are T-MATS's: its compressor and turbine maps and scalers, 0.98
inlet recovery, 3.0 lbm/s of fuel at 18 400 BTU/lbm (42.798 MJ/kg) burnt at
efficiency 1, 5 % burner and 1 % duct pressure losses, and a 110.87 in²
convergent nozzle with $C_d$ = 1 and $C_v$ = 0.99. There are no bleed or
cooling flows. Find the spool speed and the cycle.

**Model.** Dry air from the face to the burner and Jet-A products after it,
both `thermallyPerfectGas` (section 4.2). The burner is a `fuelAir` junction
at s4 (section 3.9.2): it adds the fuel's mass and heating value, and the
products' fuel–air ratio follows from the flows. The losses are orifices
sized to 5 % and 1 % at the NPSS station states (station 3 air at 288.0 psia
and 1315.8 °R, 100 lbm/s; station 48 products at 89.60 psia and 2449 °R,
103 lbm/s), which is sizing, not tuning to the result. The steady shaft
balance finds the speed.

**Check.** Every station is within 1 % of NPSS, and the test
`single_spool_gas_turbine_reproduces_npss_station_by_station` in
`crates/core/tests/examples.rs` holds each to that tolerance:

| Station | Quantity | Unit   | NPSS   | T-MATS  | OpenFLUME | vs NPSS |
| ------- | -------- | ------ | ------ | ------- | --------- | ------- |
| 2       | W        | lbm/s  | 100.0  | 99.97   | 100.55    | +0.55 % |
| 3       | Tt       | °R     | 1315.8 | 1317.0  | 1320.0    | +0.32 % |
| 3       | Pt       | psia   | 288.0  | 288.60  | 290.13    | +0.74 % |
| 3       | Trq      | lbf·ft | 14 650 | 14 660  | 14 763    | +0.77 % |
| 4       | W        | lbm/s  | 103.0  | 103.0   | 103.55    | +0.54 % |
| 4       | Tt       | °R     | 3065.0 | 3079.0  | 3089.6    | +0.80 % |
| 4       | Pt       | psia   | 273.64 | 274.10  | 275.63    | +0.73 % |
| 4       | FAR      | —      | 0.03   | 0.03    | 0.02984   | −0.55 % |
| 48      | Tt       | °R     | 2449.0 | 2454.0  | 2461.6    | +0.52 % |
| 48      | Pt       | psia   | 89.60  | 89.94   | 90.35     | +0.83 % |
| 5       | Pt       | psia   | 88.70  | 89.04   | 89.44     | +0.84 % |
| 9       | Fg       | lbf    | 10 654 | 10 670  | 10 710    | +0.52 % |
| shaft   | N        | rpm    | 10 000 | 9999.79 | 10 033    | +0.33 % |

The spool runs 0.33 % fast, and the flow, pressures and work follow it; the
fuel–air ratio is low by the same 0.55 % as the flow is high, because the
fuel flow is fixed. The paper prints FAR 0.30 at station 48, a typo for
0.03 (the AIAA version, AIAA 2014-3929, has the same table). T-MATS applies $C_v$ to the momentum thrust only,
$F_g = C_v \dot m V + (p_s - p_a) A$, where the `nozzle` applies its
`thrustEfficiency` to both terms; with the choked exit carrying about
3700 lbf of pressure thrust that makes this model's $F_g$ about 0.35 % lower
than T-MATS's convention would. The compressor and turbine powers agree to
$10^{-8}$, the turbine flow is the compressor flow plus the fuel to $10^{-9}$
kg/s, and every node's energy closes to $10^{-9}$.

### 7.28 MESSENGER dual-mode propulsion (Mercury orbit insertion)

_Propulsion · transient · real-fluid helium · hydrazine and N₂O₄ · regulators · diaphragm interfaces_

**Problem.** A model based on the dual-mode propulsion system of NASA's
MESSENGER spacecraft [52], whose schematic is Fig. 6-7 of Sutton and Biblarz
[58]. It is not a flight reproduction. A 67 L helium tank feeds a fuel-side
and an oxidizer-side regulator. The fuel side pressurizes two hydrazine tanks,
FT1 and FT2, through check valves. The oxidizer side pressurizes one N₂O₄
tank, OT, through two parallel check valves. FT1 and FT2 feed a common fuel
manifold, which feeds the fuel valve of the LVA (Leros-1b) bipropellant engine
and sixteen monopropellant thrusters: four 22 N MR-106E (C1–C4) and twelve
4.4 N MR-111C. OT feeds the LVA oxidizer valve. The run is the Mercury orbit
insertion burn of 18 March 2011 [54], from LVA ignition through cutoff at
834 s and the 27 s trim on the C thrusters. FT1 fed the LVA for the first
2 s, and the main fuel tanks then swapped every 20 s [54, p. 18]. Find the
tank pressures, the mixture ratio and the pressurant margin.

**Model.** Thirty fluid nodes, twenty-eight branches, three `diaphragm`
interfaces, two solid nodes and two convection conductors, run at a fixed
0.2 s step for 861 s. Hydrazine is the default
`incompressible` fluid and N₂O₄ a second one; helium is the HEOS real fluid.
Each tank is a helium ullage node and a liquid node joined by a massless
diaphragm with the tank cross-section as its area. Each regulator is a
`regulator` branch from the helium tank to a 0.1 L regulated line, and the
regulated lines feed the ullages through `checkValve` branches. The latch
valves FT1LV and FT2LV are `valve` branches whose position schedules make the
20 s swaps over one step. The LVA valves close at 834 s, and the C thrusters,
`flowSource` branches, open for the 27 s trim. The twelve MR-111C thruster
valves are `valve` branches at position 0. Two solid nodes carry the heat
capacity of the helium tank wall, and two convection conductors tie them to
the gas.

| Quantity | Value | Source |
| --- | --- | --- |
| Helium tank volume; propellant tank volume | 67 L; 200 L | [52] Table 3 |
| Helium minimum operating pressure | 1000 psia | [52] Table 3 |
| Tank inside diameter | 22.14 in | [57] Table 1 |
| Launch loads: helium; FT1, FT2; OT | 2.295 kg; 178.0 kg each; 231.61 kg | [53] p. 3, Table 5 |
| Launch pre-pressurization: main fuel tanks; OT | 220 psia; 150 psia | [53] p. 3 |
| Pre-MOI loads: FT1; FT2; OT | 74.7 kg; 74.1 kg; 91.4 kg | [55] Table 1 |
| Pre-MOI pressures: FT1; FT2; OT; fuel regulator outlet; oxidizer regulator outlet; fuel manifold | 296.8; 288.7; 280.1; 291.8; 285.5; 280.1 psi | [54] Table 10 |
| Post-MOI loads: FT1; FT2; OT | 23.6 kg; 23.4 kg; 7.7 kg | [55] Table 1 |
| MOI propellant used: hydrazine; oxidizer | 101.891 kg; 83.727 kg | [54] p. 18 |
| MOI LVA burn: duration; mean thrust; Isp; mixture ratio | 834 s; 680.8 N; 316.1 s; 0.843 | [56] p. 16 |
| MOI planning model, LVA thrust over the first 2 min | 709 N to 683.5 N | [72] p. 67 |
| LVA valve inlet pressure | 250 psia | [52] p. 10 |
| LVA chamber pressure | 125 psia | [58] Table 6-5 |
| MR-106E thrust; Isp | 22 N; 230 s | [52] p. 10 |
| MR-111C thrust; Isp | 4.4 N; 220 s | [52] p. 10 |
| Hydrazine at 298.15 K: ρ; μ; $c_p$ | 1003.7 kg/m³; 0.913 mPa·s; 3078 J/(kg·K) | [59] p. 2.3-1 |
| N₂O₄ at 298.15 K: ρ; μ; $c_p$ | 1433 kg/m³; 0.396 mPa·s; 1582 J/(kg·K) | [60] §2.3.1 |
| In-burn pressures, 300–800 s: PFREG; POREG; PFT; POT; PFF | 283.8; 282.9; 275.8; 275.45; 264.4 psi | read from [54] Fig. 10 |
| Regulator | Stanford Mu P/N 0111000-501 | [52] p. 10 |
| Stanford Mu Precision Helium Series Redundant Regulator: inlet range; outlet range; flow range (GHe) | 5000 to 400 psig; 240 to 320 psig; 0 to 1.36 g/s | [73] |
| Stanford Mu Helium Series Redundant Regulator: inlet range; outlet range; flow range (GHe) | 5000 to 360 psig; 320 to 240 psig; 0 to 2.5 g/s | [75] |
| Helium tank: part number; mass | P/N 80445-1, qualified under P/N 80446; 10.5 kg | [61] |
| P/N 80400 construction | CP titanium liner, T1000 carbon fiber, Epon 826 epoxy | [62] |
| P/N 80400 weight breakdown: CP-3 Ti liner; CP-70 Ti bosses; T1000 fiber; Epon 826 epoxy; film adhesive | 4.93; 1.09 + 0.96; 9.88; 4.69; 0.43 lb | [62] Table 3 |
| Titanium (cr) $c_p$ at 200 K; 298.15 K; 300 K | 22.367; 25.238; 25.276 J/(mol·K) | [63] |
| T1000G carbon fiber $c_p$ | 0.752 J/(g·K) | [64] |
| Helium tank heater power | 10.1 W | [52] p. 11 |

The regulator set points are the PFREG and POREG readings. PFREG agrees with
the text of [54], which puts the regulated fuel pressure 1 psi below 284.7 psi
at MOI, inside the 282 ± 5 psi specification.

**Derived values.** The LVA flows follow from the MOI thrust, specific impulse
and mixture ratio: $\dot m = F/(g_0 I_{sp})$ = 0.2196 kg/s, 0.1192 kg/s fuel
and 0.1005 kg/s oxidizer. No flow area, valve coefficient or orifice size is
published. Each $C_dA$ below (with $C_d$ = 1) is sized by
$C_dA = \dot m/\sqrt{2\rho\,\Delta P}$ to reproduce one published pressure
drop at the flow it carries:

| Element | $C_dA$ (m²) | Reproduces |
| --- | --- | --- |
| FT1F + FT1LV, FT2F + FT2LV (tank filter and latch valve) | 9.487e-6 | PFT − PFF at the fuel flow |
| LVAF (LVA fuel latch valve) | 8.441e-6 | PFF − 250 psia at the fuel flow |
| LVA fuel valve and injector | 2.865e-6 | 250 − 125 psia at the fuel flow |
| OTF + OTLV + MR orifice | 4.480e-6 | POT − 250 psia at the oxidizer flow |
| LVA oxidizer valve and injector | 2.021e-6 | 250 − 125 psia at the oxidizer flow |
| FCKV + FT1CKV, FCKV + FT2CKV (fuel check valves) | 3.074e-7 | PFREG − PFT at half the fuel-side helium flow |
| OCKV1, OCKV2 (oxidizer check valves, with OPIF and OPILV) | 1.881e-7 | POREG − POT at half the oxidizer-side helium flow |
| FREG, OREG (`maxCdA`, with the high-pressure filter and latch valve) | 4.743e-7, 4.727e-7 | the 1.36 g/s rating of [73] from 400 psig to the set point |
| MR-111C thruster valves (closed) | 3.371e-8 | the rated MR-111C flow from PFF to vacuum |

The helium flows replace the propellant volume drawn, at the helium density
of the tank (3.6e-4 kg/s fuel side, 2.1e-4 kg/s oxidizer side). One fuel tank
draws at a time and both refill, so each fuel check valve carries half the
fuel-side helium on average. The two oxidizer check valves are one part
number in parallel, so each carries half the oxidizer-side helium. A C
thruster flows $F/(g_0 I_{sp})$ = 9.754 g/s, an MR-111C 2.039 g/s. The
MR-111C valves stay closed, so their $C_dA$ moves no result; it lumps the
thruster valve, injector and chamber into one restriction for a user who
opens one.

The flow capacity of the flight regulator, P/N 0111000-501 [52], is not
published. Each `maxCdA` takes Stanford Mu's lowest published rating for its
300 psi-class helium regulators instead: 0 to 1.36 g/s GHe over an inlet
range of 5000 to 400 psig [73]. That is a generic rating of the vendor's
product class, not the capacity of the flight part. The regulator has to
deliver it over the whole inlet range, so at full open it passes 1.36 g/s
from the 400 psig minimum inlet (414.696 psia, where HEOS helium at
298.15 K has $\rho$ = 4.5546 kg/m³) to its set point:

$$(C_dA)_\text{max} = \frac{\dot m}{\sqrt{2\rho\,(P_\text{in} - P_\text{set})}} = \frac{1.36\times10^{-3}}{\sqrt{2 \cdot 4.5546 \cdot 130.896 \cdot 6894.757}} = 4.743\times10^{-7}\ \text{m}^2$$

for FREG, and 4.727e-7 m² for OREG across 131.796 psi. Stanford Mu's
heritage pages list the two MESSENGER regulators [74], and its other pages
rate the same class at 0 to 2.5 g/s over 5000 to 360 psig [75], so 1.36 g/s
is the conservative figure. The burn draws at most 0.40 g/s through FREG and
0.24 g/s through OREG (0.49 and 0.29 g/s in the adiabatic bound). The
regulator law is incompressible (section 4.3.14). At the 400 psig inlet the
set points are 0.68 of the inlet pressure, above the critical ratio of
helium, $(2/(\gamma+1))^{\gamma/(\gamma-1)}$ = 0.487 for $\gamma$ = 5/3, so
the rated flow is unchoked.

**Helium tank wall.** The MESSENGER tank is P/N 80445-1 [61]. [52] describes
it as the A2100 helium tank with a second outlet added, and [61] lists the
A2100 tank as P/N 80400-1; both are qualified under P/N 80446 [61]. The wall
nodes take the titanium and the fiber of the P/N 80400 breakdown [62]
Table 3: liner and bosses
6.98 lb (3.166 kg), with the JANAF titanium $c_p$ [63] over the molar mass
47.867 g/mol (467.3, 527.3 and 528.0 J/(kg·K)), and fiber 9.88 lb
(4.4815 kg) at 752 J/(kg·K) [64]. [64] is the data sheet of T1000G; [62]
names T1000. No $c_p$ is published for the cured Epon 826 resin or the film
adhesive (5.12 lb together), and the 1.17 lb between the 80445-1 mass and the
80400 breakdown is not itemized; both are left out of the wall.

No OpenFLUME correlation covers natural convection of a gas in a closed tank
(section 4.4), and no gas-to-wall coefficient is published. The model does
not pick one. It bounds the wall heat instead. Each tie has $hA$ = 3000 W/K,
so the wall time constants are 0.6 s (titanium) and 1.1 s (fiber) and gas
and wall stay within 0.1 K: this is the isothermal-wall limit. At 1000 W/K
the bottle at cutoff moves by 0.3 psia. Delete the two wall nodes for the
adiabatic bound.

The initial state is the pre-MOI state: the loads of [55] Table 1 and the
pressures of [54] Table 10. The ullages are the tank volume less the liquid
volume. Both regulators start locked up, with their outlets above the set
points. The helium bottle holds the launch helium less the helium that went
into the ullages, 2.295 kg + 0.174 kg − 1.233 kg = 1.235 kg, with every gas
at 298.15 K, which puts it at 1751 psia. [54, p. 6] gives 250 psia for the
main fuel tanks' pre-pressurization against the 220 psia of [53]; 250 psia
raises the bottle by 22 psia. The diaphragm stops sit at the post-OCM-8 loads
of [55] Table 1 (FT1 0.6 kg, FT2 5.2 kg, OT 1.9 kg); the run does not reach
them.

**Model limits.**

- The main tanks hold propellant with surface tension and baffles. A massless
  diaphragm stands in for the gas–liquid surface, which keeps helium and
  liquid in separate nodes.
- The `checkValve` has no cracking pressure. Before ignition the regulated
  lines of the flight sat 3.1 psi above FT2 and 5.4 psi above OT [54]
  Table 10. In the model both lines fall onto those tanks in the first step.
  FT1 sits above the fuel line for the first 67 s, and FT1CKV blocks it with
  the reverse flow of its regularization (section 4.3.7), at most 8.3e-7
  kg/s and 2.9e-5 kg of helium in all.
- The C thrusters are `flowSource` branches at their rated flow, and the LVA
  chambers are fixed 125 psia boundaries. The twelve MR-111C thruster valves
  stay closed. The C thrusters' pulsing for thrust vector control during the
  burn is not published and is left out.
- The auxiliary fuel tank, the settle, refill and tweak segments and the
  cross-strap pyro valves, which stayed closed, are left out.
- The helium tank wall is lumped, one temperature per material, at the
  isothermal-wall limit, with the resin and adhesive left out. Its 10.1 W
  heater [52], the brackets and radiation are left out.
- The ullages exchange no heat with their tanks or the propellant. Tying
  each ullage at the same limit to a titanium shell of 19.0 lb (the
  qualification tank weighed less than 19.00 lb [57]) with the titanium
  $c_p$ of [63] raises the bottle at cutoff by 34.3 psia, keeps the fuel
  regulator locked up to 17.2 s, and narrows the fuel tank swings after
  220 s to 274.6–278.8 psi; both regulated lines hold their set points to
  cutoff.
- The 0.1 L regulated-line volumes are not published. Between 0.01 L and 1 L,
  after the first 30 s, no tank or line pressure moves by more than 0.02 psi
  and the bottle by no more than 0.15 psia.

**Check.** The fuel regulator stays locked up, passing no flow, until its
line falls to the set point at 12.6 s; the oxidizer line falls onto OT in the
first step. Both regulated lines then sit on their set points within 1 Pa to
LVA cutoff and through the trim. In flight the regulated pressures of [54]
Fig. 10 hold to the end of the burn as well. The bottle reaches 945 psia and
263 K at cutoff, below the 1000 psia minimum operating pressure of [52]. The
bottle pressure and temperature of the flight are not
published.

The LVA flows at the mean $I_{sp}$ give 710.3 N at ignition and 682.8 N at
120 s, within 0.2 % of the 709 N to 683.5 N of the MOI planning model over the
first 2 min [72]. That model also varied $I_{sp}$, which the flows here do not
carry. After 220 s the fuel tanks swing between 273.6 and 278.4 psi with each
swap and OT holds 274.8–275.6 psi; the flight trace swings between 274 and
278 psi. The LVA mixture ratio rises from 0.802 at ignition, where FT1 sits
16.7 psi above OT, and stays within 0.835–0.848 after 150 s, inside the
0.8–0.9 qualification box [55] throughout. The oxidizer the LVA uses,
83.82 kg, is 0.11 % above the 83.727 kg of [54]. The end loads are FT1
24.9 kg, FT2 23.2 kg and OT 7.6 kg, against 23.6, 23.4 and 7.7 kg after MOI
[55]; the fuel is 2.3 % high by the settle, refill and tweak draws the model
leaves out (`crates/core/tests/examples.rs`).

In the adiabatic bound the regulated lines also hold their set points to
cutoff. The bottle reaches 702 psia and 207 K at cutoff, the fuel tanks swing
between 272.1 and 278.3 psi after 220 s and OT holds 273.3–275.4 psi.

### 7.29 N₂O self-pressurizing feed (two-zone tank)

_Propulsion · transient · real-fluid N₂O · two-zone tank_

**Problem.** The feed of section 7.19, with the 5 L run tank 90 % full of
saturated N₂O at 48 bar, run to 14 s so that the tank empties of liquid.

**Model.** The run tank is a two-zone tank (section 3.16): a 4.5 L liquid
zone and a 0.5 L ullage in a sphere, fill limits 2 % and 98 %, with no heat
across the liquid surface ($h = 0$ on both sides). The feed line leaves the
liquid zone at the tank bottom and sees the liquid head. Fixed step of
0.1 s.

**Check.** While liquid remains, the tank follows the lumped tank of
section 7.19: the ullage pressure and the injector flow agree with it to
0.001 bar and 2e-4 kg/s at every sample to 4 s, as flashing liquid
separates into the ullage at 0.08 kg/s at 0.4 s, falling to 0.004 kg/s at
10 s. At 10.4 s the
liquid reaches the 2 % limit and the tank reports `liquidDepleted`. The feed
line then ingests ullage gas, the injector flow drops from 0.25 kg/s to
0.07 kg/s, and the tank blows down to the 20 bar chamber by 14 s.

Both zones stay saturated throughout, so the surface carries no heat at any
coefficient: with $h$ = 1e5 W/(m²·K) on both sides the ullage pressure
agrees with $h = 0$ to 1e-9 relative at every sample
(`crates/core/tests/tanks.rs`).

**Caveat.** Surface coefficients matter once a zone leaves saturation, in a
heated or pressurized tank; they are empirical, so set them for your tank.
The example cites no test data.

### 7.30 LH₂ tank no-vent fill (two-zone tank)

_Cryogenics · transient · real-fluid parahydrogen · two-zone tank, wall bands_

**Problem.** SINDA/FLUINT Sample Problem F, as in section 7.13.

**Model.** The emulation's registers, logic and controllers are replaced by
one two-zone tank: a 1.0668 m sphere, fill limits 1 % and 99 %, surface
coefficients 0.750 W/(m²·K) on the liquid side and 0.0637 W/(m²·K) on the
vapor side. Nine wall bands of $D/9$ each tie a wall node to both zones at
113.6 W/(m²·K) to the liquid and 22.7 W/(m²·K) to the ullage, with a
condensing film of 113.6 W/(m²·K) on the dry part below saturation. These
are the emulation's coefficients. The tank starts half full and saturated at
245.5 kPa.

**Check.** At 15 minutes, against the deck: fill 72.6 % (73.9), pressure
59.40 psia (59.72), vapor temperature 48.37 R (47.39), liquid temperature
38.83 R (38.10) and thermodynamic-vent flow 0.0512 lbm/hr (0.0522). Fill,
pressure, liquid temperature and vent flow are within 2 %, the emulation's
agreement with the deck. The vapor temperature is 2.08 % high, a recorded
disagreement (`crates/core/tests/lh2_two_zone_tank.rs`). Against the
emulation the native tank is within about 1 %.

**Caveat.** The deck's nucleate-boiling enhancement on wetted walls above
saturation is not modeled. The vapor-cooled shield and the internal heat
exchanger are thermal mass only, as in section 7.13.

### 7.31 N₂O helium-pressurized feed (two-zone tank)

_Propulsion · transient · real-fluid N₂O, helium · two-zone tank with a non-condensable gas_

**Problem.** The feed of section 7.29 from a run tank topped up with
helium: 5 L, 80 % full of N₂O liquid at 288 K, the ullage 17 bar of helium
over 43 bar of N₂O vapor, 60 bar in all.

**Model.** The ullage node is a `realMixture` of helium and N₂O, the
liquid node the named fluid N₂O (section 3.16). Both sides of the surface
take the `naturalConvection` law. Fixed step of 0.1 s to 8 s.

$\rho D_{12}$ = 8.70e-5 kg/(m·s) is a Chapman–Enskog estimate. The first
approximation [69, Eq. 8.2-44] gives $D_{12}$ = 0.572 cm²/s for
helium–N₂O at 288 K and 1 atm. It takes the Lennard-Jones parameters of
Svehla [70, Table I]: 2.551 Å and 10.22 K for helium, 3.828 Å and
232.4 K for N₂O. The pair values follow the combining rules $\sigma_{12} = (\sigma_1 + \sigma_2)/2$ and
$\epsilon_{12} = \sqrt{\epsilon_1 \epsilon_2}$ [69, Eqs. 8.4-8, 8.4-9], so
$T^* = kT/\epsilon_{12}$ = 5.91 and $\Omega^{(1,1)*}$ = 0.815,
interpolated in [69, Table I-M]. Dilute-gas theory makes $\rho D_{12}$
independent of density. The ideal-gas density at 1 atm and 288 K of the
ullage's composition, 20 % helium by mole, is 1.52 kg/m³, which turns
0.572 cm²/s into 8.70e-5 kg/(m·s). The ullage at 60 bar is far
from an ideal gas: at the start, Z = 0.72 at 125.3 kg/m³. Enskog's
rigid-sphere theory [69, Eq. 9.3-41] puts $\rho D_{12}$ 9–15 % below its
dilute value at this density, a correction the estimate leaves out. The
film conductance $\rho D_{12}/\delta$ stays fixed as the ullage expands
from 125 kg/m³ to 77 kg/m³ by 8 s.

The film thickness $\delta$ = 1.66 mm is $k_U/h_U$ at the start: the
ullage's film conductivity, 0.0329 W/(m·K), over its natural-convection
coefficient, 19.9 W/(m²·K). A stagnant film of thickness $\delta$ has
$h = k/\delta$ [71, Eq. 11.87], and the evaporation law carries the vapor
across the same film, the heat and mass transfer analogy at a Lewis number
of 1. The ullage's Lewis number is 0.20, and the Chilton–Colburn form of
the analogy [71, Eq. 11.73] gives a diffusion film of 2.8 mm. $\delta$ is
held at its starting value while $h_U$ changes. Halving or doubling
$\delta$ moves the surface temperature at 8 s by −0.30 K or +0.43 K and
the surface vapor pressure by −0.8 % or +1.1 %. The ullage pressure and
the injector flow move by less than 1e-5 relative: the evaporation,
2.3e-4 kg/s at 8 s, is 2 % of the vapor the flashing liquid sends to the
ullage.

**Check.** The liquid starts subcooled: the surface sits at 43.4 bar of
N₂O vapor and 286.6 K, below the liquid's 288 K. The liquid side is
unstable from the start, at $Ra$ between 3e9 and 2e10 on $L^*$, and its
coefficient rises from 385 W/(m²·K) to 698 W/(m²·K) at 1 s. The ullage
starts 1.4 K above the surface, stably stratified at 19.9 W/(m²·K). The
expanding helium cools it below the surface by 0.1 s, and the vapor side
turns unstable at 37–87 W/(m²·K), $Ra$ up to 1.1e9. From 0.2 s N₂O rains
out of the ullage. By 1 s the tank pressure, 42.6 bar, is below the
liquid's vapor pressure, and the liquid flashes. At 8 s the fill is
15.7 %, the ullage pressure 32.1 bar with 28.9 bar of N₂O at the surface,
and the injector flow 0.27 kg/s. The helium mass in the ullage is
constant to 2e-13 relative.

**Caveat.** The run ends before the liquid reaches its 2 % fill limit:
there the feed line would ingest helium, which stops the solve. The
stable start of the vapor side assumes free circulation at the edges of
the surface, which the tank wall blocks. $\rho D_{12}$ and the film
thickness are inputs; set them for your tank. The example cites no test
data.

### 7.32 Additional configurations

More networks are kept as test fixtures and golden configurations
(`crates/core/tests/golden/builders/*.fn`, `crates/core/tests/fixtures/`) and
left out of the menu, because they exist to be asserted on: further
hand-checkable sanity cases (hydrostatic column, 50/50 flow split,
equal-temperature mixing, tank equalization, conduction ladder with lumped
cooldown), a pump-startup transient, a passive gas-cooled reactor loop, more
GFSSP benchmark cases, single-phase and two-phase chilldown models, and a
nitrous-oxide cavitating venturi in steady and transient form. The validation
suites of section 8 and the research examples in
[`crates/validation/examples/`](../crates/validation/examples/) use them.

## 8. Verification and validation

### 8.1 Approach

Three kinds of evidence appear below, and the difference matters when you cite a
result. **Analytic verification** compares with a closed-form solution; the
program should reproduce it to near machine precision, and any error is a code
defect. **Code-to-code benchmarking** compares with another program's published
output; agreement supports the implementation but inherits the other code's
assumptions. **Validation against experiment** compares with measured data;
disagreement can come from the model, the closure correlation, the
discretization or the experiment.

Each case below is labeled by kind. Where a correlation has research status or
is not validated, the manual says so and reports no agreement figure.

### 8.2 Analytic verification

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
| Heat-exchanger effectiveness            | Incropera et al. (2007) Table 11.3 and Mason's (1955) crossflow series; GFSSP Example 5 (`crates/core/tests/heat_exchanger.rs`) | Closed forms to 1e-13 relative (series 1e-12); network duty to 1e-10 of ε-NTU |
| Reacting-junction LOX/RP-1 thruster     | CEA identities; chamber and injector closed forms; quasi-1-D RK4 nozzle ODE; exact wall resistance network. Full report: [`docs/validation/combustion-report.md`](validation/combustion-report.md)                                                                                                                           | Chamber closure to machine precision; injector error ≤0.18 %; local nozzle profile error ≤4.87 %; wall temperatures to machine precision                                                                                                                                                                      |
| Two-phase HEM path                      | Nitrogen boiling and condensation staircases across the dome, and saturated LN₂ blowdown against a Runge–Kutta reference (`crates/core/tests/two_phase_flow.rs`); the experimental leg is the NBS/GFSSP two-phase chilldown benchmark (section 8.4)                                                                      | $T$ tracks $T_\text{sat}(P(t))$ within 0.5 K; pressure within 3 %; mass conserved to 0.5 %; latent-heat and flow-boiling energy balances within 1 %                                                                                                                                                           |

![Mach number along the converging-diverging nozzle, friction-only and friction-plus-heat cases against the analytical reference](validation/figures/compressible/fig14-nozzle-mach.svg)

_Figure 8-1. One of the sixteen figures of the compressible-duct validation
report: Mach number along the TFAWS-2007 converging–diverging nozzle, for the
friction-only and friction-plus-heat cases, against the Runge–Kutta reference._

The other analytic families have their own reports, each regenerated from live
solves: incompressible hydraulics
([`docs/validation/incompressible-hydraulics-report.md`](validation/incompressible-hydraulics-report.md)),
transient tanks
([`docs/validation/tank-transient-report.md`](validation/tank-transient-report.md)),
conjugate thermal networks
([`docs/validation/thermal-network-report.md`](validation/thermal-network-report.md)),
rigid-column fluid transients
([`docs/validation/fluid-transient-report.md`](validation/fluid-transient-report.md)),
microfluidics
([`docs/validation/microfluidics-report.md`](validation/microfluidics-report.md))
and reacting-junction combustion
([`docs/validation/combustion-report.md`](validation/combustion-report.md)).

The thermal report includes a transient conjugate case with an exact solution:
the Anzelius–Schumann chilldown of an aluminum tube cooled by a constant cold
flow. It verifies the advective wall–fluid coupling, the time integration and
the upwind discretization, and its error falls at the scheme's first order under
joint refinement of segments and time step. Because the film coefficient is
constant, it tests no boiling closure.

### 8.3 Code-to-code benchmarks

The [benchmarks report](validation/benchmarks-report.md) is generated from live
solves (`openflume-report run benchmarks`). For every gated quantity it gives the
reference, the reference type, the error the current solver achieves and the CI
gate. The gates are pass bands; the achieved errors in the report are the
agreement. Not every reference is another code's output:

| Benchmark                                        | Reference (type)                                                                                                                                | Gate                       |
| ------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| GFSSP Example 13, conduction rod with convection | NASA/TM-2013-217492 §6.13 (Example 11, §5.11 of the v5 Educational manual): the analytic fin solution (analytic verification)                   | 3.0 K; 7 %; 0.5 %          |
| N₂–N₂ counterflow heat exchanger                 | JANNAF 2024, Majumdar and LeClair: duty against ε-NTU (analytic); outlet temperatures against GFSSP output                                      | 5 %; 2.5 K                 |
| GFSSP Example 5, water-water heat exchanger      | GFSSP v5 manual (GFSSP output)                                                                                                                  | 1.0 K; 0.5 K; 3 %          |
| Lee and Martin entrapped air                     | GFSSP Figure 10 (GFSSP output); independent Runge–Kutta rigid column                                                                            | ±15 %; 0.5–0.65 s; 8 %     |
| SINDA/FLUINT Sample F, LH₂ no-vent fill          | C&R Technologies sample deck (SINDA/FLUINT output); emulated with logic rules (section 3.8)                                                     | ±5 % each; ±0.5 % pressure |
| NURETH-16 gas-cooled reactor loop                | NURETH-16 paper 13066                                                                                                                           | Qualitative: published trends only; the geometry is representative |

The Lee and Martin gas-cushion polytropic index (1.03) was chosen to recover the
published first peak and period at the default step, so its GFSSP-figure rows are
partly calibrated; the Runge–Kutta rows are not. Sample F is reproduced only
through an emulation of FLUINT's twinned tanks and moveable ties built from
registers, logic rules and boundary-node controllers (the example's canvas note
lists what is emulated). It does not show that the core formulation represents a
non-equilibrium no-vent fill (section 8.4).

### 8.4 Validation against experiment

The cryogenic chilldown corpus comes from NBS Report 9264. Table 6 of the GFSSP
Version 6 paper (Majumdar et al., AIAA 2015-3850) lists eighteen chilldown times
from that report for saturated and subcooled liquid hydrogen and nitrogen, with
GFSSP's predictions. Eleven digitized oscillograph figures of the report supply
forty-four station traces with 10 195 samples, loaded from the source CSVs in
`validation/data/digitized` (`openflume_validation::data::nbs_trace`; a source
hash is pinned by `tests/nbs_trace_corpus.rs`).

Trust levels come from the experimental record alone, never from the model's
error. A digitized run is **diagnostic only** when its record is compromised as
a whole: the cold tails of several stations overlap so that they cannot be
assigned, or the valve opened before the chart's zero time. That applies to four
subcooled hydrogen runs (Figs. 3, 4, 6 and 7). The other seven runs, twenty-eight
traces, saturated and subcooled, are **trusted**. Per-trace QC flags (curve
crossings, truncated cold tails, an oscillatory segment) restrict which features
of a trusted trace may be compared. A Table 6 row inherits the trust level of the
digitized run of the same test, which makes fourteen rows trusted and four
diagnostic only. Every row is solved and reported with its energy closure.
`openflume-report check` regenerates the report and compares it with the
committed text, number by number, within a stated tolerance. That is a
regression check, not an agreement criterion.

The line model follows GFSSP's layout (AIAA 2015-3850 §4.3): N pipe segments
between N + 1 internal fluid nodes, each with its own wall node, and the dewar
and the outlet as boundary nodes on short branches (`endNodeLayout:
"internal"`), so every wall node convects to a solved fluid node at its own
position and the total wall mass, wetted area and fluid volume are the line's.
The copper wall has the temperature-dependent OFHC specific heat and
conductivity. The model includes the longitudinal inertia term of GFSSP's
chilldown formulation (Cross et al. 2002, Eq. 17; without it the outlet flow is
supersonic) and a K = 2 inlet restriction for the dewar valve and entrance
(GFSSP's coefficient is not published; K = 1 and 5 are the sensitivity). One
knee definition serves the model and the data: the first crossing of T_sat at
the station's late-time pressure plus 15 K. Each solve starts from the measured
initial wall temperature of its run (the first samples of the digitized traces,
271–307 K), not 300 K.

The [chilldown report](validation/chilldown-report.md) solves all eighteen
Table 6 rows at 3 segments and a representative subset at 6, 12 and 30
segments (GFSSP used 30), and tabulates each against experiment and GFSSP's
published prediction. It also compares the knees of the digitized traces with
the model's and gives the sensitivity to time step, inertia, inlet restriction,
outlet pressure, knee margin, initial wall temperature and layout. Saturated
nitrogen and hydrogen and subcooled hydrogen are early, and subcooled nitrogen is
late; the model's quench front is several times broader than the measured one.
Cryogenic chilldown is the least mature area of the code.

**Caveat on the subcooled liquid-nitrogen rows.** Read these rows as sensitive,
not as point values, and not as agreement. They depend on GFSSP's exit
restriction, whose coefficient is not published, and on the outlet pressure:
at the documented 12.05 psia the outlet node stays two-phase and the knee moves
much later. They are also numerically chaotic. The outlet wall sits on a
film-boiling shelf at near-zero quality until the outlet node turns liquid. At
that handoff a round-off-level choice between unsettled outer iterates puts the
solve on one of several branches, and a relative perturbation of 10⁻¹⁵ to 10⁻⁴
of the initial wall temperature spreads the 3-segment knee by a standard
deviation of 6–19 s. The report's section "Outlet pressure and the exit
restriction" gives the ensemble. One subcooled hydrogen cell at 6
segments (86.73 psia) is branch-sensitive in the same way.

The [choked-flow report](validation/choked-flow-report.md) compares the
restriction closures with 326 nozzle and 26 sharp-edged-orifice measurements of
the maximum mass flux of nitrogen and methane (NASA TP-1484, TM X-71760),
segmented by inlet regime. With C_d = 1, the `cavitatingVenturi` closure agrees
for subcooled liquid nozzle inlets (P₀ ≥ 2P_v) and the `orifice` closure for
gaseous inlets. Near-saturated liquid inlets are under-predicted, because
neither closure represents thermal non-equilibrium, and the `orifice` closure,
whose isentropic exponent is frozen at the inlet state, over-predicts dense
supercritical inlets. The same report checks the venturi's throat pressure
against Hord's liquid-hydrogen cavity data (NASA CR-2054): the measured
leading-edge cavity pressure lies well below P_v(T₀), so for choked hydrogen
venturis near the normal boiling point the closure under-predicts flow.

The [tank self-pressurization report](validation/tank-self-pressurization-report.md)
heats a lumped 4.89 m³ liquid-hydrogen tank at the three wall heat fluxes of
NASA TM-103804. The lumped tank matches an analytic homogeneous calculation and
the paper's homogeneous model. The measured pressure rise is one to three times
faster, because the real tank stratifies.

The [Shuttle radiator report](validation/mrs-report.md) is a small system-level
check of the thermal network. It recreates two measured series chains of the
1973 Modular Radiator System thermal-vacuum test (LTV T169-28, NASA CR-140269)
with a resolved panel model built before the run. The Freon-21 coolant is
declared `transport = "external"`, so its viscosity and conductivity come from
the model, not from the fluid library. Panel outlet temperatures are compared
with the test, the 1973 model's tabulated predictions and an independent hand
calculation. The case verifies conduction, radiation, convection to the fluid
and the series and parallel bookkeeping of imposed flows. The flows are imposed,
so it does not verify hydraulics.

The [A-1 engine balance report](validation/engine-balance-report.md) is a basic
code-to-code check against a published design example: the 750 klbf LOX/RP-1
gas-generator-cycle A-1 stage engine of NASA SP-125 (Table 3-2). The network has
square-law feed-line restrictions sized from the printed pressure drops, two
pumps with a stated head-flow shape, a reacting-junction chamber with a choked
throat, and a choked turbine orifice with the book's gas state. The report
predates the `turbine` component and shafts (sections 4.3.23 and 3.15): turbine
power, pump powers and the balance residual are post-processed, and a
script-level iteration on shaft speed closes the power balance. The case is nested, not a simultaneous solve.
The design-point flows and station pressures follow largely from the sizing of
effective areas, so the case verifies the bookkeeping of the pressure budgets
and the post-processed power balance. It does not verify turbomachinery physics,
the gas-generator thermochemistry (the CEA tables do not reach its mixture
ratio) or any measured engine behavior.

### 8.5 Correlation status

| Correlation              | Source                                                     | Status                                                                                                                      |
| ------------------------ | ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| Swamee–Jain friction     | Swamee & Jain (1976)                                       | Standard explicit approximation                                                                                             |
| Dittus–Boelter           | Dittus & Boelter (1930)                                    | Standard; conductivity spot-checked against CoolProp within 3 %                                                             |
| Miropolskii film boiling | Miropolskii (1963) via Cross, Majumdar et al. (2002)       | As used by GFSSP for chilldown; single-phase fallback to Dittus–Boelter                                                     |
| Darr–Hartwig             | Darr & Hartwig (2020), NTRS 20190029114                    | Verified structurally against the published equations; fitted envelope is LH₂, vertical upflow, 1 g                         |
| TT-WF                    | In-tree design                                             | **Research status, not validated**; transient-only                                                                          |
| Custom expression        | User-supplied                                              | No published range; the user owns its validity                                                                              |
| Solid property catalog   | NIST cryogenic, ANL-75-55, NASA/CR-2000-210055, and others | Per-material validity ranges with end-value clamping; see [`docs/solid-properties-results.md`](solid-properties-results.md) |

### 8.6 Test tiers

| Command                                                                 | Scope                                                                                      |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `cargo test`                                                            | Fast pull-request tier; excludes expensive scientific suites                               |
| `cargo test --workspace --features scientific`                          | Adds the scientific, benchmark and real-fluid suites                                       |
| `cargo test --workspace --features scientific -- --include-ignored`     | Adds the slow sweeps and convergence studies                                               |
| `cargo run -p openflume-validation --bin openflume-report -- check`     | Regenerates every validation report from live solves and compares it with `docs/validation` (`--quick` skips the slow ones) |

[`docs/testing-slow.md`](testing-slow.md) describes what each tier contains and
why each opt-in block is opt-in.

### 8.7 Result provenance

Every run hashes the configuration that produced it. Results from a model that
has since been edited are marked **stale** beside the run title, in the property
panel and on the canvas, and the editor warns that a stale number should be
rerun before it informs a decision. Sweep jobs freeze and hash their snapshot at
creation, so a later edit raises a staleness banner and does not change the basis
of a comparison. Channel exports, table exports, sweep CSVs and solver diaries
carry the model name, a solver-settings summary and the config hash. The hash
excludes notes, so documenting a model never invalidates a run.

## Appendix A. Branch component quick reference

Editor labels are grouped **Common**, **Advanced** and **Custom** in the
**Component type** selector. Areas are m², lengths m, pressures Pa.

| `type`              | Label               | Parameters                                                                                           | Relation | Restrictions                                                   |
| ------------------- | ------------------- | ---------------------------------------------------------------------------------------------------- | -------- | -------------------------------------------------------------- |
| `pipe`              | Pipe                | `length`, `diameter`, `roughness`, `elevationChange?`, `inertia?`, `frictionFactor?`, `diameterOut?` | §4.3.1   | `inertia` transient-only                                       |
| `valve`             | Valve               | `area`, `cd`, `position`, `positionSchedule?`, `leakage?`                                            | §4.3.6   | `position` on [0,1]; `leakage` on (0,1); shut at 0 without `leakage` |
| `orifice`           | Orifice             | `area`, `cd`                                                                                         | §4.3.2   | $Y(r,\kappa)$ from the branch fluid; chokes when $r < r_*$     |
| `pump`              | Pump                | `curve` as $(Q,\Delta P_\text{rise})$ pairs, `ratedSpeed?`, `speed?` (rpm), `efficiency?`, `lockedRotorK?`, `lockedRotorArea?` | §4.3.10  | rise must decrease monotonically; locked-rotor fields at `speed` 0 and on a shaft |
| `checkValve`        | Check valve         | `area`, `cd`                                                                                         | §4.3.7   | —                                                              |
| `dynamicCheckValve` | Dynamic check valve | `area`, `cd`, `discArea?`, `mass`, `springRate`, `preload`, `damping`, `stroke`, `initialPosition?`, `leakage?` | §4.3.8   | `mass`, `springRate`, `stroke` > 0; `initialPosition` on [0,1]; `leakage` on (0,1); seated poppet shut without `leakage` |
| `reliefValve`       | Relief valve        | `crackPressure`, `fullOpenPressure`, `area`, `cd`                                                    | §4.3.9   | full-open > crack                                              |
| `flowSource`        | Flow source         | `massFlow`, `massFlowSchedule?`                                                                      | §4.3.13  | —                                                              |
| `cavitatingVenturi` | Cavitating venturi  | `throatArea`, `cd`, `recoveryFactor?`                                                                | §4.3.3   | requires `realFluid` or `realMixture`                          |
| `resistance`        | Resistance          | `k`, `area`                                                                                          | §4.3.4   | $k \ge 0$                                                      |
| `bend`              | Bend                | `diameter`, `angle`, `rOverD`, `roughness?`                                                          | §4.3.11  | angle on (0,180]                                               |
| `areaChange`        | Area change         | `areaIn`, `areaOut`                                                                                  | §4.3.12  | both positive                                                  |
| `regulator`         | Regulator           | `setPressure`, `maxCdA`                                                                              | §4.3.14  | both positive                                                  |
| `heatedPipe`        | Heated pipe         | pipe fields plus `ua`, `wallTemperature`, `boilingModel?`                                            | §4.3.15  | $UA \ge 0$                                                     |
| `dpTable`           | Pressure drop table | `points`, `extrapolate?`                                                                             | §4.3.16  | ≥2 points, $\dot m$ increasing                                 |
| `customResistance`  | Custom resistance   | `k` or `{kTable}`, `area`, `diameter?`                                                               | §4.3.5   | `kTable` requires `diameter`                                   |
| `rectChannel`       | Rectangular channel | `width`, `height`, `length`, `roughness?`, `elevationChange?`                                        | §4.3.18  | dimensions positive                                            |
| `capillaryChannel`  | Capillary channel   | rect fields, `contactAngle` (+ per-wall), `surfaceTension?`, `stopValve?`, `initialFill?`, …         | §4.3.19  | incompressible fluid; angles on [0,180]                        |
| `heatExchanger`     | Heat exchanger      | `otherBranch`, `arrangement`, `ua`, `k`, `area`, `segments?`                                         | §4.3.20  | internal outlet nodes; `segments` counter/parallel only; no species |
| `userComponent`     | Local component     | `component`, `params?`, `area?`                                                                      | §4.3.17  | must exist in the library                                      |
| `injector`          | Injector (two-phase) | `area`, `cd`, `model?` (`dyer`, `spi`, `hem`)                                                       | §4.3.21  | requires `realFluid` or `realMixture`                          |
| `turbine`           | Turbine             | `speed`, `map?` or `flowModel?` with design point or `nozzleArea`, `efficiency?`, `meanDiameter?`    | §4.3.23  | `idealGas`, `thermallyPerfectGas`, `realFluid` or `realMixture`; no species; shaft member (§3.15) |
| `compressor`        | Compressor          | `speed`, `map` (β lines: `speeds`, `betas`, `flow`, `pressureRatio`, `efficiency`, scalers)          | §4.3.24  | `idealGas`, `thermallyPerfectGas` or `realFluid`; no species; shaft member (§3.15) |
| `nozzle`            | Nozzle              | `throatArea`, `areaRatio`, `dischargeCoefficient?`, `thrustEfficiency?`                              | §4.3.22  | `idealGas`, `thermallyPerfectGas`, `realFluid` or `realMixture`; `areaRatio` ≥ 1; efficiencies on (0,1] |

`pump`, `capillaryChannel` and `compressor` cannot touch a `realMixture`
node (section 3.9.3).

## Appendix B. Conductor quick reference

| `kind`       | Label      | Parameters                         | Relation                                     | Endpoints              |
| ------------ | ---------- | ---------------------------------- | -------------------------------------------- | ---------------------- |
| `conduction` | Conduction | `k`, `area`, `length`              | $\dot Q = \dfrac{kA}{L}\Delta T$             | both thermal           |
| `convection` | Convection | `area`, `h` or `correlation`       | $\dot Q = h_c A \Delta T$                    | one fluid, one thermal |
| `radiation`  | Radiation  | `emissivity`, `area`, `viewFactor` | $\dot Q = \varepsilon\sigma A F \Delta(T^4)$ | both thermal           |
| `heatPipe`   | Heat pipe  | `fluid`, `wickType`, lengths, diameters, wall and wick | $\dot Q = \min(G\Delta T, \dot Q_\max)$ | both thermal |
| `thermoelectric` | Thermoelectric module | `current`; `seebeck`, `resistance`, `conductance` or ratings | $\dot Q_c = \alpha I T_c - \tfrac12 I^2R - K\Delta T$ | both thermal; `from` cold |

Convection `correlation.model` accepts `dittusBoelter`, `miropolskii`,
`darrHartwig` (needs `axialPosition`), `ttWf` (needs `axialPosition` and
`segmentLength`; transient-only), or `custom` (needs `expression`). All named
models require `realFluid`.

## Appendix C. The `.fn` file format

A saved model is a line-oriented text projection of the canonical
`NetworkConfig`. The browser autosave stores the same schema as JSON. The
projection is lossless and includes `groups`, `notes`, `variants` and node group
membership.

```
header       ::= "// Fluid Network config v2"
networkLine  ::= "network " jsonString " {"
nodeRec      ::= "node " jsonString " " nodeType
                 " @ (" num ", " num [", " (num | "null")] ") data: " jsonObject
branchRec    ::= "branch " jsonString ": " jsonString " -> " jsonString
                 " " componentType " data: " jsonObject
conductorRec ::= "conductor " jsonString ": " jsonString " -> " jsonString
                 " " conductorKind " data: " jsonObject
interfaceRec ::= "interface " jsonString ": " jsonString " -> " jsonString
                 " " interfaceType " data: " jsonObject
tankRec      ::= "tank " jsonString " " tankType " data: " jsonObject
```

One record per line, with LF newlines. Values are read and written as JSON and
never evaluated. Numbers are always SI; a unit preset may appear but is ignored on
load. Empty optional collections are written explicitly, so a round trip is
byte-stable.

A record's `data` object carries every field not already on the record line. For
a branch that is `{ label?, initialMdot?, draw?, ...component fields except type }`, so
the Newton mass-flow warm start survives a save and load with the geometry. The
central momentum-flux scheme needs it for near-choked compressible ducts
(section 4.1.2).

Parsing never panics on malformed input. It returns diagnostics with line
numbers, and a file that fails to parse never replaces the open network. A parsed
file then goes through the same decode and validation pipeline as any other input
(section 5.2). The implementation is `openflume_core::text`
([`crates/core/src/text/`](../crates/core/src/text/)).

## Appendix D. Glossary

**Adaptive stepping.** Time-step control by local error estimation through step
doubling.

**Ambient node.** Fixed-temperature thermal reservoir of unbounded capacity.

**Boundary node.** Fluid node with imposed pressure and temperature; an infinite
reservoir that fixes the network's pressure level.

**Branch.** Directed connection between two fluid nodes carrying one mass-flow
unknown.

**Channel.** A named scalar time series or steady value in a result; the unit of
selection and export in the results dock.

**Conductor.** Directed thermal link carrying heat by conduction, convection or
radiation.

**Config hash.** Fingerprint of the model that produced a result, used to detect
staleness. Excludes notes.

**Conjugate heat transfer.** Simultaneous solution of fluid and solid energy with
implicit coupling at their interface.

**Gas cushion.** Trapped compressible gas volume in a liquid node, obeying
$PV_g^n = \text{const}$.

**Globalization.** Strategy that makes a Newton step reduce the residual:
trust-region dogleg or backtracking line search.

**HEM.** Homogeneous equilibrium model; a two-phase mixture treated as a single
fluid in thermodynamic equilibrium.

**Internal node.** Fluid node whose pressure and temperature are solved.

**Momentum flux.** Optional convective acceleration term in branch momentum.

**PTC.** Pseudo-transient continuation; regularization of a steady Newton solve
by an artificial time term that vanishes at convergence.

**Solid node.** Lumped thermal mass with finite capacity $m c_p$.

**Solver diary.** Bounded record of a run's convergence history, with
provenance.

**Stale result.** A result whose model has been edited since the run.

**Subnetwork (group).** Visual container with no effect on results.

**Upwinding.** Taking a convected property from the upstream node according to
the sign of the mass flow.

**Variant.** A named sparse patch over the base network, stored in the `.fn`
file as `config.variants`. The solver never sees variants; the editor resolves
the active one first. Runs are filed under the variant that produced them.

## Appendix E. References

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
16. Incropera, F. P., DeWitt, D. P., Bergman, T. L., and Lavine, A. S.,
    _Fundamentals of Heat and Mass Transfer_, 6th ed., Wiley, 2007, Table 11.3.
17. Mason, J. L., "Heat Transfer in Cross Flow," _Proceedings of the Second
    U.S. National Congress of Applied Mechanics_, ASME, 1955, pp. 801–803.
18. Nellis, G., and Klein, S., _Heat Transfer_, Cambridge University Press,
    2009, sections 8.5.2 and 8.6.3. ISBN 978-0-521-88107-4.
19. Dyer, J., Zilliac, G., Sadhwani, A., Karabeyoglu, A., and Cantwell, B.,
    "Modeling Feed System Flow Physics for Self-Pressurizing Propellants,"
    AIAA 2007-5702, 2007. doi:10.2514/6.2007-5702.
20. Solomon, B. J., _Engineering Model to Calculate Mass Flow Rate of a
    Two-Phase Saturated Fluid Through an Injector Orifice_, MS report, Utah
    State University, 2011.
21. Waxman, B. S., _An Investigation of Injectors for Use with High Vapor
    Pressure Propellants with Applications to Hybrid Rockets_, PhD thesis,
    Stanford University, 2014.
22. Waxman, B. S., Zimmerman, J. E., Cantwell, B. J., and Zilliac, G. G.,
    "Mass Flow Rate and Isolation Characteristics of Injectors for Use with
    Self-Pressurizing Oxidizers in Hybrid Rockets," AIAA 2013-3636, 2013.
    NTRS 20190001326.
23. Sutton, G. P., and Biblarz, O., _Rocket Propulsion Elements_, 9th ed.,
    Wiley, 2017.
24. Anderson, J. D., _Modern Compressible Flow_, 3rd ed., McGraw-Hill, 2003.
25. Ames Research Staff, _Equations, Tables, and Charts for Compressible
    Flow_, NACA Report 1135, 1953.
26. Karassik, I. J., Messina, J. P., Cooper, P., and Heald, C. C., _Pump
    Handbook_, 4th ed., McGraw-Hill, 2008.
27. Chi, S. W., _Heat Pipe Theory and Practice: A Sourcebook_, Hemisphere,
    1976.
28. Busse, C. A., "Theory of the ultimate heat transfer limit of cylindrical
    heat pipes," _International Journal of Heat and Mass Transfer_, Vol. 16,
    1973, pp. 169–186. doi:10.1016/0017-9310(73)90260-4.
29. Faghri, A., _Heat Pipe Science and Technology_, 2nd ed., Global Digital
    Press, 2016.
30. Reay, D. A., Kew, P. A., and McGlen, R. J., _Heat Pipes: Theory, Design
    and Applications_, 6th ed., Butterworth-Heinemann, 2014.
31. B&K Engineering, _Heat Pipe Design Handbook_, NASA contract NAS5-23406,
    1979. NTRS 19810065690.
32. Ioffe, A. F., _Semiconductor Thermoelements and Thermoelectric Cooling_,
    Infosearch, London, 1957.
33. Lee, H., _Thermoelectrics: Design and Materials_, Wiley, 2016.
    doi:10.1002/9781118848944.
34. Lee, H., "The Thomson effect and the ideal equation on thermoelectric
    coolers," _Energy_, Vol. 56, 2013, pp. 61–69.
    doi:10.1016/j.energy.2013.04.049.
35. Weera, S. L., Lee, H., and Attar, A., "Utilizing effective material
    properties to validate the performance of thermoelectric cooler and
    generator modules," _Energy Conversion and Management_, Vol. 205, 2020,
    112427. doi:10.1016/j.enconman.2019.112427.
36. Voller, V., and Cross, M., "Accurate solutions of moving boundary problems
    using the enthalpy method," _International Journal of Heat and Mass
    Transfer_, Vol. 24, 1981, pp. 545–556. doi:10.1016/0017-9310(81)90062-4.
37. Vélez, C., Khayet, M., and Ortiz de Zárate, J. M., "Temperature-dependent
    thermal properties of solid/liquid phase change even-numbered n-alkanes:
    n-Hexadecane, n-octadecane and n-eicosane," _Applied Energy_, Vol. 143,
    2015, pp. 383–394. doi:10.1016/j.apenergy.2015.01.054.
38. Facchinei, F., and Pang, J.-S., _Finite-Dimensional Variational
    Inequalities and Complementarity Problems_, Springer, 2003.
    doi:10.1007/b97543.
39. Wylie, E. B., and Streeter, V. L., _Fluid Transients in Systems_,
    Prentice Hall, 1993.
40. Saravanamuttoo, H. I. H., Rogers, G. F. C., Cohen, H., Straznicky,
    P. V., and Nix, A. C., _Gas Turbine Theory_, 7th ed., Pearson, 2017.
41. Dixon, S. L., and Hall, C. A., _Fluid Mechanics and Thermodynamics of
    Turbomachinery_, 7th ed., Butterworth-Heinemann, 2014.
42. Stodola, A., _Steam and Gas Turbines_, McGraw-Hill, 1927.
43. Cooke, D. H., "On prediction of off-design multistage turbine pressures
    by Stodola's ellipse," _Journal of Engineering for Gas Turbines and
    Power_, Vol. 107, No. 3, 1985, pp. 596–606. doi:10.1115/1.3239778.
44. Chapman, J. W., Lavelle, T. M., May, R. D., Litt, J. S., and Guo,
    T.-H., _Toolbox for the Modeling and Analysis of Thermodynamic Systems
    (T-MATS) User's Guide_, NASA/TM-2014-216638, 2014.
45. Fritsch, F. N., and Carlson, R. E., "Monotone piecewise cubic
    interpolation," _SIAM Journal on Numerical Analysis_, Vol. 17, No. 2,
    1980, pp. 238–246. doi:10.1137/0717021.
46. Chapman, J. W., Lavelle, T. M., May, R. D., Litt, J. S., and Guo,
    T.-H., "Propulsion System Simulation Using the Toolbox for the Modeling
    and Analysis of Thermodynamic Systems (T-MATS)," AIAA 2014-3929, 2014;
    also NASA/TM-2014-218410.
47. Stepanoff, A. J., _Centrifugal and Axial Flow Pumps_, 2nd ed., Wiley,
    1957.
48. Brennen, C. E., _Hydrodynamics of Pumps_, Oxford University Press,
    1994.
49. McBride, B. J., Zehe, M. J., and Gordon, S., _NASA Glenn Coefficients
    for Calculating Thermodynamic Properties of Individual Species_,
    NASA/TP-2002-211556, 2002.
50. Chase, M. W., Jr., _NIST-JANAF Thermochemical Tables_, 4th ed., Journal
    of Physical and Chemical Reference Data Monograph 9, 1998.
51. White, F. M., _Viscous Fluid Flow_, 3rd ed., McGraw-Hill, 2006.
52. Wiley, S., Dommer, K., and Mosher, L., "Design and Development of the
    MESSENGER Propulsion System," AIAA 2003-5078, 2003.
    doi:10.2514/6.2003-5078.
53. Wiley, S., Dommer, K., Engelbrecht, C., and Vaughan, R., "MESSENGER
    Propulsion System Flight Performance," AIAA 2006-4689, 2006.
    doi:10.2514/6.2006-4689.
54. Wilson, M. N., Engelbrecht, C. S., and Trela, M. D., "Flight Performance
    of the MESSENGER Propulsion System from Launch to Orbit Insertion,"
    AIAA 2012-4333, 2012. doi:10.2514/6.2012-4333.
55. Wilson, M. N., Engelbrecht, C. S., and Jaekle, D. E., Jr., "MESSENGER
    Propulsion System: Strategies for Orbit-Phase Propellant Extraction at
    Low Fill Fractions," AIAA 2013-3757, 2013. doi:10.2514/6.2013-3757.
56. McAdams, J. V., Moessner, D. P., Williams, K. E., Taylor, A. H.,
    Page, B. R., and O'Shaughnessy, D. J., "MESSENGER – Six Primary
    Maneuvers, Six Planetary Flybys, and 6.6 Years to Mercury Orbit,"
    AAS 11-546, 2011.
57. Tam, W., Wiley, S., Dommer, K., Mosher, L., and Persons, D., "Design and
    Manufacture of the MESSENGER Propellant Tank Assembly," AIAA 2002-4139,
    2002. doi:10.2514/6.2002-4139.
58. Sutton, G. P., and Biblarz, O., _Rocket Propulsion Elements_, 9th ed.,
    Wiley, 2017.
59. Marsh, W. R., and Knox, B. P., _USAF Propellant Handbooks: Hydrazine
    Fuels_, Vol. I, AFRPL-TR-69-149, Bell Aerospace, 1970.
60. Wright, A. C., _USAF Propellant Handbooks: Nitric Acid/Nitrogen
    Tetroxide Oxidizers_, Vol. II, AFRPL-TR-76-76, Martin Marietta, 1977.
61. Northrop Grumman, _Pressurant Tanks Data Sheets — Sorted by Part
    Number_, COPV table, P/N 80445-1 (Messenger).
    [https://www.northropgrumman.com/what-we-do/space/mission-enabling-products/pressurant-tanks/data-sheets-sorted-by-part-number](https://www.northropgrumman.com/what-we-do/space/mission-enabling-products/pressurant-tanks/data-sheets-sorted-by-part-number)
62. Kawahara, G., and McCleskey, S. F., "Titanium-Lined, Carbon Composite
    Overwrapped Pressure Vessel," AIAA 96-2751, 1996. doi:10.2514/6.1996-2751.
63. Chase, M. W., Jr., _NIST-JANAF Thermochemical Tables_, 4th ed., J. Phys.
    Chem. Ref. Data Monograph 9, 1998; table Ti-001, titanium (cr).
    [https://janaf.nist.gov/tables/Ti-001.html](https://janaf.nist.gov/tables/Ti-001.html)
64. Toray Composite Materials America, _TORAYCA T1000G Technical Data
    Sheet_, 2024.
    [https://toraycma.com/wp-content/uploads/T1000G-Data-Sheet_02.16.2024.pdf](https://toraycma.com/wp-content/uploads/T1000G-Data-Sheet_02.16.2024.pdf)
65. Deuflhard, P., _Newton Methods for Nonlinear Problems: Affine Invariance
    and Adaptive Algorithms_, Springer, 2004, section 1.2.
66. Henry, R. E., and Fauske, H. K., "The Two-Phase Critical Flow of
    One-Component Mixtures in Nozzles, Orifices, and Short Tubes," _Journal
    of Heat Transfer_ 93(2), 1971, pp. 179–187.
    [https://doi.org/10.1115/1.3449782](https://doi.org/10.1115/1.3449782)
67. Kunz, O., and Wagner, W., "The GERG-2008 Wide-Range Equation of State
    for Natural Gases and Other Mixtures: An Expansion of GERG-2004,"
    _Journal of Chemical & Engineering Data_ 57(11), 2012, pp. 3032–3091.
    [https://doi.org/10.1021/je300655b](https://doi.org/10.1021/je300655b)
68. Huber, M. L., "Models for Viscosity, Thermal Conductivity, and Surface
    Tension of Selected Pure Fluids as Implemented in REFPROP v10.0," NISTIR
    8209, National Institute of Standards and Technology, 2018, section
    6.11.2.
    [https://doi.org/10.6028/NIST.IR.8209](https://doi.org/10.6028/NIST.IR.8209)
69. Hirschfelder, J. O., Curtiss, C. F., and Bird, R. B., _Molecular
    Theory of Gases and Liquids_, Wiley, 1954: Eqs. 8.2-44, 8.4-8, 8.4-9
    and 9.3-41, Table I-M.
70. Svehla, R. A., _Estimated Viscosities and Thermal Conductivities of
    Gases at High Temperatures_, NASA TR R-132, 1962, Table I.
    [https://ntrs.nasa.gov/citations/19630012982](https://ntrs.nasa.gov/citations/19630012982)
71. Lienhard, J. H., V, and Lienhard, J. H., IV, _A Heat Transfer
    Textbook_, 6th ed., Phlogiston Press, 2024, sections 8.4 and 11.7–11.9.
    [https://ahtt.mit.edu/](https://ahtt.mit.edu/)
72. McAdams, J. V., Bryan, C. G., Bushman, S. S., Engelbrecht, C. S.,
    Flanigan, S. H., and Hill, T. A., "Spacecraft Trajectory Planning and
    Execution for the MESSENGER Mission," _Johns Hopkins APL Technical
    Digest_, Vol. 34, No. 1, 2017, pp. 56–70.
73. Stanford Mu Corporation, "Precision Helium Series Redundant Regulator,"
    stanfordmu.com, Internet Archive capture of 19 October 2016.
    [https://web.archive.org/web/20161019082859/http://stanfordmu.com:80/smc/index.php?option=com_content&view=article&id=19&Itemid=119](https://web.archive.org/web/20161019082859/http://stanfordmu.com:80/smc/index.php?option=com_content&view=article&id=19&Itemid=119)
74. Stanford Mu Corporation, "Scientific Spacecraft" (Heritage & Programs),
    stanfordmu.com, Internet Archive capture of 17 October 2016.
    [https://web.archive.org/web/20161017015514/http://stanfordmu.com/smc/index.php?option=com_content&view=article&id=30&Itemid=130](https://web.archive.org/web/20161017015514/http://stanfordmu.com/smc/index.php?option=com_content&view=article&id=30&Itemid=130)
75. Stanford Mu Corporation, "Feature Work," stanfordmu.com, Internet
    Archive capture of 17 January 2021: Helium Series Redundant Regulator.
    [https://web.archive.org/web/20210117064821/https://stanfordmu.com/feature-works/](https://web.archive.org/web/20210117064821/https://stanfordmu.com/feature-works/)

## Companion documentation

| Document                                                                                 | Contents                                                                                                               |
| ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| [`README`](../README.md)                                                                 | Project overview, quick start and documentation index                                                                  |
| [`Architecture`](architecture.md)                                                        | Module boundaries, APIs, configuration lifecycle                                                                       |
| [`User extensibility`](usercode.md)                                                      | User components, registers, logic, controllers, trust model                                                            |
| [`Parameter bindings`](parameter-bindings.md)                                            | Formula-bound fields, convection models, solid property models                                                         |
| [`Solver convergence`](solver-convergence.md)                                            | Known convergence behavior                                                                                             |
| [`Real-fluid performance`](real-fluid-performance.md)                                    | Derivatives and performance of the real-fluid backend                                                                  |
| [`Fluid catalog`](fluid-catalogue.md)                                                    | 124-fluid CoolProp HEOS catalog and the pure-Rust backend                                                              |
| [`Solid properties`](solid-properties-results.md)                                        | Material catalog sources and validation                                                                                |
| [`Fluid-front transport`](fluid-front-transport.md)                                      | Front transport model and verification                                                                                 |
| [`Combustion`](combustion.md)                                                            | CEA-coupled reacting junctions, table generation and model limitations                                                 |
| [`Testing tiers`](testing-slow.md)                                                       | Fast, scientific and slow test tiers and validation commands                                                           |
| [`Command line`](cli.md)                                                                 | `openflume solve`, `validate`, `convert`, `sweep`, `fluids`, `serve`                                                   |
| [`Python package`](python.md)                                                            | `pip install openflume`: API, sweeps, results                                                                          |
| [`Validation reports`](validation/index.md)                                              | Index of the generated verification and validation reports                                                             |
