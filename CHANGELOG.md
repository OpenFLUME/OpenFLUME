# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
Dates follow [ISO 8601](https://www.iso.org/iso-8601-date-and-time-format.html)
(`YYYY-MM-DD`).

## [Unreleased]

## [0.5.3] - 2026-12-29

### Added

- `valve` and `dynamicCheckValve` take an optional `leakage`: the seat leakage of the closed valve as a fraction of the open CdA, in (0, 1). A closed valve then passes at most that fraction of its open flow at the same pressure drop.
- Branches take an optional `draw`, `{ "from": "liquid" }` or `{ "to": "vapor" }`: the end draws saturated liquid or saturated vapor at the pressure of a lumped two-phase `realFluid` node instead of its mixture, for a tank outlet below the liquid level or a vent above it. The node's energy balance is charged with the drawn enthalpy and the node downstream receives it. A node that holds none of the phase feeds its own state, and a transient step draws at most the phase its node holds at the start of the step. Steady solves ignore `draw`. Transient results report `drawnEnthalpy` and `drawnQuality` for each drawing branch. The editor sets it in the branch panel. A liquid-drained N₂O tank follows the equilibrium tank model of Zimmerman et al. (AIAA 2013-4045) with first-order convergence in the time step.
- Real fluids mix at a node of a `realMixture` fluid: a named fluid whose `components` are named `realFluid` entries, for example helium pressurizing a nitrous-oxide tank. Properties are Dalton's law at partial density on HEOS, with no cross terms; a component inside its dome at the mixture state is fog. Against GERG-2008 the density of helium with N₂, O₂ or H₂ is within 3 % up to 50 bar and up to 14 % high at 200 bar. Each node of the mixture gives `massFractions` keyed by component, or on an internal node `partialPressures` with `temperature` in place of `pressure`. A branch joins two nodes of the mixture, or a mixture node and a node of one of its components; flow from a mixture into an internal node of a pure component stops the solve with `SolverError::MixtureIntoPureNode`. The mass fractions are Newton unknowns with their own species balances, steady and transient, and a step converges only when every species balances to the tolerance of its node's mass. A component that no node holds initially, no branch brings from a node of the pure component and no tank surface exchanges is 0 exactly everywhere and has no unknown, so a model that lists it gives the results of the same model without it. Mixture nodes report `massFractions`, `moleFractions`, `partialPressures` and `condensateFractions`. Validation refuses `kineticEnergy`, `momentumFlux`, phase draws, convection correlations, gas cushions, `species`, reacting junctions, `compressor` and `capillaryChannel` at a mixture node. A mixture state with a condensed phase next to a gas is `twoPhase`, at a quality equal to its mass fraction in the gas phase, and reports no conductivity, sound speed or Mach number, as a two-phase real fluid does; a liquid carrying a trace of helium is two-phase at the helium's mass fraction. A mixture in one phase is `supercritical` only when every component it holds is above its critical point, and `vapor` when it holds a component that can still condense: helium with N₂O vapor at 288 K and 60 bar is `vapor`. Heated pipes, heat exchangers, nozzles, turbines and pumps read the mixture at its current composition; a heated pipe at a mixture node takes no `boilingModel`, a stream with a single present component follows that component's saturation dome along the pipe, as a real fluid does, and a stream of one condensable component with gases, such as nitrogen with helium, heats between its bubble and dew edges at the stream's composition. A `cavitatingVenturi` or `injector` at a mixture node takes the vapor pressure of the mixture's condensable component; a mixture of two condensable components stops the solve there with an error. An `orifice` or `valve` fed by a two-phase mixture node takes the homogeneous-equilibrium law on the mixture's isentrope at the node's composition, as at a two-phase real-fluid node. At a helium fraction of 0 each component a mixture node takes gives the pure fluid's result on N₂ and N₂O, from liquid to supercritical inlets, to 1e-9 relative or to the solve tolerance. A steady mixture solve of an `areaChange`, `regulator`, `heatedPipe`, `injector` or `nozzle` fed inside the dome can fail to converge where the pure fluid's converges, and a mixture solve at a tolerance of 1e-10 can stop within a few ulps of the pressure above it. The (P, h), (P, s) and (P, u) states of a mixture converge from any starting point in the gas, the fog and the compressed liquid, a subcooled nitrogen or nitrous-oxide tank at 1–2 bar included. A mixture with a component that has no viscosity model, such as xenon, has viscosity 0. Python adds `Fluid.mixture`; the editor offers **Mixture of real fluids (Dalton)** for a named fluid and the composition fields on its nodes, and plots and exports each component's mass and mole fraction, partial pressure and condensate fraction, colors the diagram by them from **More** under **Composition**, and shows them as columns of the **Nodes** result table. A helium-pressurized ullage that expels a liquid across a diaphragm follows an RK4 integration of the lumped tank equations to 1.4e-4 relative at dt = 0.01 s (mixture-tank report).
- `openflume fluids props --mixture Helium:0.005,NitrousOxide:0.995 -P 6e6 -T 293` evaluates a Dalton mixture of real fluids on HEOS at (P, T) or (P, h), from mass fractions, `--mole-fractions` or `--partial-pressures` at `-T`. It prints the mixture's density, enthalpy, internal energy, entropy, cp, cv, frozen sound speed, viscosity and conductivity, and each component's mass and mole fraction, partial pressure and condensate fraction. A viscosity or conductivity a component has no model for is `n/a`, `null` in JSON. Fractions that do not sum to 1 within 1e-6 and `--backend tabular` are refused.
- Nitrous oxide has viscosity and thermal conductivity: the extended corresponding-states models of REFPROP 10 (Huber, NISTIR 8209, 2018, doi:10.6028/NIST.IR.8209), which CoolProp does not have. They reproduce REFPROP 10 to 2e-6 relative; their stated uncertainty is 5 % in the gas, 10 % for the saturated-liquid viscosity and 5 % for the liquid conductivity above 277 K below 35 MPa. N₂O pipes and bends take their Darcy friction factor from the Reynolds number instead of the fully rough limit, convection correlations on N₂O read k, a `realMixture` with N₂O has a Wilke viscosity, and N₂O results report `viscosity` and `thermalConductivity`. `openflume fluids props` prints them, and N₂O networks draw no transport warning.
- A top-level `tanks` list adds two-zone tanks: a liquid zone and an ullage zone of one `realFluid`, each an internal node, at one pressure with the liquid surface at saturation. The ullage can superheat and the liquid subcool. Heat crosses the surface by the laws `interface.liquidSide` and `interface.vaporSide`, which are required with no default: a constant coefficient `{law: "constant", h}`, or `{law: "naturalConvection"}`, the horizontal-plate correlations of Lienhard, *A Heat Transfer Textbook* 6th ed. §8.4 (eqs. 8.35, 8.37 and 8.39), with the zone's properties at the film temperature, β from the equation of state and the tank's acceleration in place of g. The natural-convection law picks the unstable or the stable correlation by the sign of β·ΔT on each side, goes to zero heat continuously at ΔT = 0 and needs a sphere, spheroid or vertical-cylinder geometry. On the unstable side it applies the thick-layer correction of eq. 8.37b at every Nusselt number and switches from eq. 8.37 to eq. 8.35 where the two cross, so h is continuous in Ra; the crossing depends on Pr and lies outside Lienhard's stated Rayleigh ranges except at Pr = 17.6 and 447, by up to 830× below 10⁷ at Pr = 0.024 (user manual §4.5.5). An unstable side at a Prandtl number outside 0.024–2000, the range of eq. 8.35, stops the solve with an error. Vapor formed in the liquid and condensate formed in the ullage cross to the other zone within the step. `geometry` is a `sphere`, a `spheroid`, a `verticalCylinder` with flat or ellipsoidal heads, or a `table` of surface area and level against fill, and the tank volume is the sum of the two node volumes. `fillLimits` are required: the liquid stops at the upper limit, and at the lower limit the liquid zone's outlets ingest ullage gas, the tank reports `liquidDepleted` and the solve continues. Branches at the liquid zone see the liquid head at the tank's `acceleration` or `accelerationSchedule`, one of which is required with no default. `wallBands` scale a solid node's convection ties to the two zones by the band's wetted fraction and condense ullage vapor on a dry band below saturation. Tanks are transient-only. Transient results report `tanks` with the fill fraction, level, surface area and temperature, the evaporation, separation, rain-out, gas-ingestion and wall-condensation rates, the surface and film heat, the acceleration, the liquid head and the two limit flags; the command-line summary prints a row per tank, CSV output a column per series, and Python reads `result.tanks`. In the editor, **Two-zone tank** under **Nodes** in **Parts** creates both zones and the tank, the canvas draws the tank around its zones with the level after a run, and the property panel edits the geometry, limits, surface laws, acceleration and wall bands, with **Pick on canvas** for a band's solid node and conductors. A drained N₂O tank steps like a lumped node with a liquid `draw` to 1e-8 in pressure and approaches the heated lumped tank as 1/h; an adiabatic ullage follows its isentrope. Networks without tanks give the same results.
- A two-zone tank's ullage can hold a non-condensable gas: a `realMixture` of the liquid's named fluid and one gas whose critical temperature is below the liquid's triple point, such as helium over N₂O, LOX or LH₂. Only the liquid's fluid crosses the surface, and the gas neither condenses nor dissolves. The surface is at the saturation temperature of the vapor's partial pressure there, and the vapor diffuses to the bulk ullage through a stagnant film of the gas, ṁ″ = (ρD₁₂/δ)·ln[(1 − y_∞)/(1 − y_s)]. `interface.massTransfer` gives `rhoD12`, the product ρD₁₂ of density and diffusion coefficient [kg/(m·s)], which dilute-gas theory holds independent of density, and the film thickness δ [m]; both are required with a gas and have no default. Rain-out keeps the vapor at or above saturation at the ullage temperature. Tank results add `surfaceVaporPressure`, the command-line summary a `P_s` column and the editor a **Surface vapor pressure** plot channel. A tank whose outlets would ingest the gas at the lower fill limit stops the solve with `SolverError::TankIngestsMixture`. Wall-band condensation is refused with a gas. With a helium fraction of 0 or 1e-12 the tank matches the tank of one fluid to 1e-9.
- **N₂O helium-pressurized feed (two-zone tank)** drains a run tank of N₂O topped up with helium to 60 bar for 8 s: the liquid starts subcooled under the helium, the expanding ullage rains out N₂O, and the liquid flashes once the tank pressure falls below its vapor pressure. Both sides of its surface take the natural-convection law. Its helium–N₂O ρD₁₂ is the dilute-gas Chapman–Enskog value, and its film thickness is the ullage's thermal conductivity over the vapor-side coefficient at the start.
- **N₂O self-pressurizing feed (two-zone tank)** runs the N₂O feed with a two-zone run tank to 14 s: it follows the lumped tank while liquid remains, reaches the 2 % fill limit at 10.4 s, ingests ullage gas and blows down to the chamber.
- **LH₂ tank no-vent fill (two-zone tank)** is SINDA/FLUINT Sample Problem F with a native two-zone tank, nine wall bands and condensing films at the coefficients of the logic emulation. At 15 minutes fill, pressure, liquid temperature and vent flow are within 2 % of the deck and the vapor temperature is 2.08 % high.
- **MESSENGER dual-mode propulsion (Mercury orbit insertion)** runs the whole burn from LVA ignition at the published pre-burn pressures, with both regulators locked up until their lines fall to the set points, `checkValve` branches on the pressurant lines and the twelve 4.4 N thruster valves as closed `valve` branches. Its LVA thrust at the mean Isp falls from 710 N at ignition to 683 N at 120 s, against 709 N to 683.5 N in the MOI planning model. Each regulator's `maxCdA` passes Stanford Mu's 1.36 g/s rating for its 300 psi-class helium regulators from the 400 psig minimum inlet to the set point: 4.743e-7 m² (fuel) and 4.727e-7 m² (oxidizer) instead of 3.501e-8 and 2.063e-8 m². The capacity of the flight regulator is not published. Both regulated lines hold their set points to cutoff, with and without the tank wall, where they used to lose authority at 823 s; the bottle, which cools from ignition, reaches 945 psia at cutoff instead of 1009 psia.
- **N₂O self-pressurizing feed** draws liquid from the run tank into the feed line. The injector flow falls from 0.347 kg/s at 47.1 bar to 0.320 kg/s at 40.9 bar over 4 s; with the tank mixture in the line it fell from 0.328 kg/s at 47.0 bar to 0.254 kg/s at 39.8 bar.

### Fixed

- **More** in the canvas header's **Color** chips is named for screen readers by the quantity it holds, "Color by Density" and selected, as the chips are. It kept the name "More color quantities" whatever it held.
- A `heatedPipe` integrates the wall heat along a path that enters, crosses or starts in the saturation dome, for a real fluid and for a `realMixture` stream with a single present component. In the dome the stream stays at the saturation temperature until it dries out (or condenses to liquid) or the pipe ends, and the next single-phase region continues from the saturated state. A two-phase inlet used to take UA·(T_wall − T_sat) at any flow, zero flow included, and a 0.2 g/s nitrogen stream at quality 0.5 in a 2 W/K pipe at 120 K picked up 73 W where drying it out takes 19 W; it picks up 27.6 W, 8.6 W of them in the vapor. The heat is continuous where the inlet crosses a dome edge, where it used to jump from the effectiveness-NTU value to UA·(T_wall − T_sat). Pipes whose path stays in one single-phase region give the same results.
- **More** in the canvas header's **Color** chips scrolls. Its list is taller than a laptop window, and the quantities at its end could not be reached.
- `regulator` locks up when its outlet is above the set point: it passes no flow and the outlet pressure follows the downstream side, then reopens and holds the set point once the outlet falls to it. A transient with the line prepressurized above the set point did not converge: the regulator neither closed nor held the set point. Regulators that never see their outlet above the set point give the same results.
- `checkValve` passes the orifice flow of its CdA in forward flow at any flow rate. A switch of fixed width 1e-3 kg/s added a blocking resistance to forward flows below a few g/s, and a check valve that should pass 1.8e-4 kg/s of helium passed 0.6 % of it. Reverse flow is blocked as before.
- `solve_steady` and `solve_transient` refuse a model that `validate_network` rejects with a typed `SolverError::InvalidModel` that carries the validation issues. They used to solve it, and some invalid models converged to a non-physical state: a `ceaTable` reacting junction with `settings.kineticEnergy` off gave an 80.7 K combustion chamber. The command line, Python and the editor validated before solving and are unchanged. `openflume solve --mode` and Python `solve(mode=…)` validate the model in its own `settings.mode`, as before.
- A convection conductor between a `solid` node with heat capacity and a fluid node conserves energy at any hA, in steady and transient solves and for every fluid model: the heat the fluid gains equals the heat the solid loses. At large hA the fluid used to gain more than the solid gave, by 32 % for a helium tank at hA = 1e5 W/K, and a steady wall heat input of 1000 W could be reported as converged with none of it in the fluid. Results of models with such ties move toward the fully converged solution: the **Cryogenic line cooldown** first step by 6.2 K, **Phase-change battery buffer** by up to 0.40 K, **MESSENGER dual-mode propulsion** by up to 15 mK and the **Spacecraft radiator panel** loop by 6.4 mK; the other shipped examples by less than 1 mK. A step is reported converged only when each fluid balance agrees with the heat its wall ties carry, to at most `tolerance`·1e7 W and, in a transient step, to `tolerance`·1e3 of the tie heat. Transient chilldown steps at the saturated-liquid dome edge that have no reachable fixed point used to be reported converged with up to 230 kW of wall heat outside the fluid balances; they report non-converged. In the chilldown validation report all five subcooled-LN₂ rows and the subcooled-LH₂ rows at 61.74, 86.73 and 136.72 psia are flagged for it, the mean absolute error against NBS 9264 over the eighteen rows is 22.0 % instead of 19.7 %, and the energy closure of the rows other than subcooled LN₂ is within ±0.1 % instead of up to +9.1 %.
- A `valve` at position 0 and a seated `dynamicCheckValve` without `leakage` pass no flow. They leaked through a 1e-9 m² flow-area floor, up to 10 % of the open flow of a small valve. A steady model whose closed valves cut nodes off from every boundary is refused with a validation error that names the nodes and the valves; it used to converge to whatever pressure the leak left there. The **Extension: Cryo tank vent control (transient)** vent leaked 1.8e-5 kg/s closed: three of its six vent openings now come one 0.2 s step earlier and the peak tank pressure is 3.2274 bar instead of 3.2241 bar. **Water hammer accumulator**, **MESSENGER dual-mode propulsion (Mercury orbit insertion)**, **Piston tank blowdown** and **Entrapped-air line** move below their quoted precision. In the K-Site tank self-pressurization and two-tank equalization validation reports the lumped tanks agree with their analytic references to 4.1e-10 % and 2.1e-7 %, against 0.15 % and 1.1e-3 % with the leak.
- The `ttWf` and `fluidFront` histories of a fixed-step transient stay aligned with `times` when a step does not converge: that step commits no TT-WF or fluid-front state and its entry repeats the previous one. The histories used to skip the step and end one entry short per such step.
- A small gas volume drained through an orifice in a network whose flows are below 1 g/s follows its blowdown. From the second transient step on its state used to stay where the first step left it while the orifice kept reporting its flow, so every step lost ṁ·dt from the mass balance, and the steps were reported converged: a 0.1 L helium line at 2.1 MPa draining through a 3e-9 m² orifice into 1.5 MPa held 2.0946 MPa for 5 s instead of falling to 1.8627 MPa. A transient step is reported converged only when the mass balance of every node closes to `tolerance`·1e3 of the mass flow through it. Of the shipped examples, **CubeSat cold-gas thruster** moves by up to 2.5e-8 relative and takes 3 % fewer Newton iterations; the others give the same results.
- An `orifice` or `valve` fed by a two-phase node chokes. Its flow is the homogeneous-equilibrium law on the real-fluid isentrope through the upstream state, ṁ = CdA·G(P_down), and below the critical pressure the flow is CdA·G* whatever the back pressure. It used to be the Bernoulli law on the mixture density with no critical flow: 0.0525 kg/s of nitrogen at 5 bar and quality 0.2 through a 1e-5 m², Cd 0.61 orifice into 1 bar, where the choked flow is 0.0232 kg/s. HEM is the equilibrium limit and a lower bound for short restrictions at low inlet quality. Liquid and gas inlets keep their laws.
- An `orifice` or `valve` uses the density of its upstream node in every solve mode. With `kineticEnergy` on, steady solves and transients of analytic fluids used the harmonic mean of the upstream and downstream densities, so a liquid-fed restriction discharging into vapor saw the vapor density: a valve passing 20 bar, 300 K water into 1 bar steam gave 0.0124 kg/s instead of 0.376 kg/s. Pipe friction keeps the harmonic mean. No shipped example changes.
- A transient or steady solve no longer stops with a property error when a Newton iterate drives a two-phase node to a pressure where the saturation state cannot be evaluated. The finite-difference Jacobian skips that column, as it skips a column whose perturbed state fails, and the step continues: it converges or reports non-convergence. A liquid-hydrogen line on the tabular backend used to stop with "rhomolar is less than zero".
- A transient with `species` conserves the mass of every species. The composition update weighted the step-start composition with the end-of-step node mass and renormalized ΣY = 1, which hid the error: filling a 10 L nitrogen tank at 1 bar with oxygen from 3 bar through a 1 mm² orifice for 2 s left 3.6e-4 too little oxygen in the tank at `dt` 0.01 s and 3.6e-3 at 0.1 s, and the nitrogen inventory grew by 3.2e-7 kg and 3.2e-6 kg with no nitrogen entering. Each species balances to the node mass balance, and the compositions sum to 1 to rounding. Transient species results move wherever a node's mass changes; a node at constant mass gives the same compositions. No shipped example uses `species`.
- A fixed-step transient step that does not converge holds the best iterate its Newton iterations reached. Where no Newton step improved on its starting point, the step published the previous step's state unchanged, which breaks every node mass balance by ṁ·dt: a cryogenic chilldown line whose inlet flow reversed repeated its pressures and flows bit for bit over the rest of the run. A transient result reports `stepConverged`, one flag per fixed step (Python `TransientResult.step_converged`), so a run with `converged: false` names the steps that missed the bar. When no retry of a step converges, the step keeps the retry with the smallest scaled residual instead of the smallest raw residual. Steps that converge give the same results, and so do all shipped examples.
- A node's `massFractions` gives 0 to every species it leaves out. A species absent from the map used to default to 1 when it was the first of `species.names`, so with species N₂ and O₂ a node given `{ "O2": 1 }` started as half N₂ and half O₂ after normalization, steady and transient, and validation accepted it because the given fractions sum to 1. A node without `massFractions` is the first species alone, as before. Maps that name every species give the same results. No shipped example uses `species`.
- **Split…** on a pipe in a network with `species` gives each inserted node the `massFractions` of the end it takes its initial pressure and temperature from. The inserted nodes had no `massFractions` and started as the first species alone.
- `openflume solve --mode` and `sweep --mode` against a model's `settings.mode` print a warning that names what the override leaves out of that model: for a steady solve of a transient model its controllers, gas cushions, thermoelectric current schedules, TT-WF wetted-fraction evolution and interface dynamics; for a transient solve of a steady model the transient-only checks of node volumes and initial states, solid mass and cp, and shaft inertia. Python `solve(mode=…)`, `solve_steady()`, `solve_transient()` and `sweep(mode=…)` raise the same text as a `UserWarning`. Results and exit codes are unchanged.

## [0.5.2] - 2026-12-18

### Added

- `heatExchanger` branch component: a two-stream exchanger (counterflow, parallel flow, single-pass crossflow) that couples its branch to an `otherBranch` by ε-NTU, with an optional segmented mode for cryogens, near-critical fluids and boiling streams. Both streams' energy balances are solved in one Newton system, so it converges at any NTU. Results report duty, effectiveness, NTU, outlet temperatures and the approach temperature, and warn on a temperature cross. A stream below 1e-12 kg/s carries no duty. A stream whose flow reverses into a boundary node stops the solve with an error that names it. Examples: **Coolant distribution unit (plate heat exchanger)** and **LN2-cooled gas precooler**.
- Pump speed: `ratedSpeed` and `speed` (rpm) scale the pump curve by the affinity laws, and a register or PID controller drives the speed through the `pumpSpeed` output. Pumps without `ratedSpeed` give the same results as before.
- `injector` component: two-phase injector orifice for self-pressurizing propellants such as N₂O and CO₂, with the Dyer non-equilibrium model (default), single-phase incompressible or homogeneous-equilibrium flow, including critical flow, on the real-fluid isentrope.
- `nozzle` component: converging–diverging rocket nozzle with choked mass flow, thrust, specific impulse, c*, thrust coefficient and exit Mach number and pressure for ideal-gas or real-fluid expansion, downstream of a tank or a reacting junction. A normal shock inside the nozzle gives a warning and no thrust. Reversed flow reports the regime `reverse`. A transient's t = 0 sample reports the regime and no thrust, because the flow there is the `initialMdot` guess.
- Examples: CubeSat cold-gas thruster, N₂O self-pressurizing feed and electric pump feed (speed ramp).
- Example: **MESSENGER dual-mode propulsion (Mercury orbit insertion)**, a helium-regulated hydrazine and N₂O₄ system based on the published MESSENGER design, with two fuel tanks swapping every 20 s, the LVA engine, sixteen monopropellant thrusters and the helium tank wall at the isothermal-wall limit. Its unpublished flow areas are sized to reproduce published flight pressures and flows.
- `heatPipe` conductor: a cylindrical capillary heat pipe (water, ammonia, methanol, ethanol or propane; screen, sintered or measured wick) whose heat rate is its wall, wick and vapor conductance capped at the smallest of the capillary, sonic, entrainment, boiling and viscous limits. A C¹ blend over 1 % of the limit rounds the cap, at most 0.25 % below it. Results name the governing limit and the margin left. Example: **Heat-pipe cold plate**.
- `thermoelectric` conductor: a Peltier module from lumped Seebeck coefficient, resistance and conductance or from vendor ratings (Imax, Vmax, ΔTmax), with a formula-bindable current and a transient current schedule. Results report heat pumped and rejected, electrical power, voltage and COP. Example: **Thermoelectric detector cooler**.
- Interfaces: a piston, bellows or diaphragm between two fluid nodes, which may hold different fluids. Its displacement and velocity are transient states with mass, spring, preload, damping, seal friction and hard stops; steady solves place it by force balance. Results report position, velocity, both chamber volumes, the pressure and stop forces and a bottomed-out flag.
- Node `compliance` (m³/Pa): an elastic wall whose volume follows the node pressure. Variable-volume nodes store mass at their current volume and include the boundary work −P·dV/dt in the gas and real-fluid energy balance. Models without interfaces or compliance give the same results as before.
- Examples: **Water hammer accumulator** and **Piston tank blowdown**.
- The editor creates, selects and edits interfaces: **Piston**, **Bellows** and **Diaphragm** under **Moving boundaries** in **Parts**, an **Interface** property panel with its validation messages, delete, duplicate, copy and paste, the outline, the model table, the command palette and sweep targets.
- `turbine` and `compressor` branch components. A turbine runs on a corrected-flow and efficiency map, or without one on the Stodola ellipse or a choked stator nozzle with a fixed efficiency or a blade-to-spouting velocity-ratio law. A compressor runs on a β-line map with surge and choke flags and the surge margin. Maps carry the NPSS / T-MATS scalers and are interpolated by monotone cubics. Both use the ideal-gas or HEOS isentrope, add their shaft work to the energy balance, and report power, torque, efficiency, corrected flow and speed, and outlet temperature. A compressor below pressure ratio 1 expands the flow with Δh = η·Δh_s and warns. A turbine with reversed flow does no work and warns. A transient's t = 0 sample holds the speed, corrected speed and pressure ratio and NaN for the quantities that need a solved flow.
- Shafts: a top-level `shafts` list links pump, turbine and compressor branches on a rotor with inertia, bearing friction, damping and an optional motor torque. Transient solves integrate the speed; steady solves find the speed that balances the torques. Pumps take a shaft torque from a new `efficiency`. Pumps without a shaft give the same results as before.
- The editor creates, selects and edits shafts: **Shaft** in **Parts** (from selected machines or click by click), **Link on a new shaft** for a selection, a badge with spokes to the members on the canvas, a **Shaft** property panel with members, gear ratios, rotor fields, validation messages and the torque balance, a **Shaft** section in each machine's panel, delete with its cascade, duplicate, copy and paste, the outline, the model table, the command palette, sweep targets and speed, torque and per-member **Shaft power** channels. Transient results record `memberTorques` for each shaft. Each shaft sample holds the speed the step was solved at and the torques of that step. Python results have `shafts`, and `TransientResult.series` reads shaft histories.
- The editor shows a heat exchanger and the branch of its other stream as one device: a dashed thermal link between the two passes, an exchanger badge on the other pass, a highlight of both on hover or selection, and a hover card with the duty, ε, NTU and approach after a run. A new exchanger asks for its other stream on the canvas, **Pick on canvas** re-pairs it, the other pass's panel names its exchanger, both panels show the pairing's validation messages, deleting the other pass clears `otherBranch`, and the duty, effectiveness, NTU and approach are plot and **Color by** channels. Validation reports an empty `otherBranch`. The coolant distribution unit example's glycol loop is drawn as a rectangle beside the water pass.
- Pump locked-rotor resistance: `lockedRotorK` on `lockedRotorArea` makes a stopped pump a square-law resistance in forward and reverse flow, blended smoothly into the affinity-scaled curve below 10 % of rated speed. The fields are required on shaft pumps and at `speed` 0. Pumps without them give the same results as before.
- Validation warning: a `pumpSpeed` controller that can drive a pump without `lockedRotorK` and `lockedRotorArea` to zero speed (no `limits.min` above 0) is flagged in the readiness checklist and by the CLI.
- Steady results report `newtonIterations`, the Newton iterations of the whole solve with every network solve of a shaft speed search, and `openflume solve` prints it with the number of speed-search solves. Python: `SteadyResult.newton_iterations`.
- `openflume serve --port 0` binds a free port and names it on the first stdout line.
- Examples: **Cold-gas turbopump startup** and **Single-spool gas turbine (NASA T-MATS maps)**.
- `thermallyPerfectGas` fluid model: an ideal gas with cp(T), h and s from the NASA Glenn polynomials, as dry air or as Jet-A combustion products at a `fuelAirRatio`, with Sutherland viscosity and conductivity. A `params` key other than `fuelAirRatio` and `fuel` is a validation error. Pipes, orifices, nozzles, turbines, compressors and heat exchangers use it, the turbomachines and nozzles on its exact isentrope. Air matches NASA CEA to 1e-7 and JANAF to 0.03 % at 300–2000 K, and a frozen CEA nozzle expansion to 0.002 %.
- `fuelAir` reacting junction: a burner that adds a formula-bindable fuel flow with its heating value and efficiency at a node. Mass and energy close exactly, the products' fuel–air ratio follows from the flows, and it needs no `kineticEnergy`. Results report the fuel–air ratio. An unknown field in a `fuelAir` or `ceaTable` model, such as a misspelt `efficiency`, is a decode error with its path.
- Validation warning: a steady `settings.tolerance` below 1e-9 on a model with a `realFluid`, `incompCoolant` or `thermallyPerfectGas` fluid, whose residuals are in pascals, so the tolerance is below rounding.
- The **Single-spool gas turbine (NASA T-MATS maps)** example runs on the thermally perfect gas with a `fuelAir` burner at the T-MATS fuel flow of 3.0 lbm/s, and every station agrees with the NPSS turbojet of NASA/TM-2014-218410 within 0.9 %.
- Phase-change solid nodes: `phaseChange` (melting temperature, latent heat, melting range) solves a solid node in enthalpy form and reports its melt fraction. The corners of the melt-fraction ramp are blended over 1 % of the melting range; the latent heat is exact. Solids without it give the same results as before. Example: **Phase-change battery buffer**.

### Changed

- The **Examples** menu groups models by domain: Verify-by-inspection, Propulsion, Thermal control, Cryogenics, Fluid systems and Benchmarks. The Applications and Extensibility groups are gone; their models moved into the domain groups.

### Fixed

- Pump work enters the fluid energy balance. A pump adds its shaft power Q·ΔP/η to the outlet node, so a turbopump's turbine work reaches the pumped liquid. In 0.5.1 and earlier, real-fluid and `incompCoolant` pump outlets were isenthalpic: water pumped by 10 MPa from 300 K left 2.2 K colder than it entered instead of 0.21 K warmer, and liquid hydrogen pumped from 20 K was held at its triple point instead of leaving 4.5 K warmer. The analytic liquids (`incompressible`, `expandableLiquid`, h = cp·T) take only the dissipation: Q·ΔP·(1/η − 1) while the pump does work, so none at the default efficiency of 1, and the hydraulic power the flow gives up where it runs against the curve's rise. In the shipped examples the glycol loops run 0.02–0.04 K warmer, the cold-gas turbopump discharge 0.93 K warmer and the electric pump feed's steady solve at 3000 rpm 5 mK warmer (#83).
- Steady solves with a solid heat input into fluid nodes that start at the solid's temperature converged without the solid heat (energy closure 1.0). The outer iteration settles only once the wall solve stops moving the solids.
- Readiness warnings in the outline are accurate and explained. A node attached only through a piston, bellows or diaphragm interface is connected. The missing-viscosity warning flags only elements that read μ, so the student N₂O feed (fixed-f pipe, Dyer injector) is clean. The row tooltip names the check and its detail.

## [0.5.1] - 2026-12-17

### Added

- Desktop packages on the release page: a .dmg per Mac architecture, a Windows .msi, a Linux .deb and an AppImage. Each holds the editor and the `openflume` command line. The .msi adds `openflume.exe` to your PATH and the .deb installs `/usr/bin/openflume`. On macOS, Windows and Linux (.deb), double-clicking a `.fn` file opens it in the editor, and on a Mac OpenFLUME is listed under **Open With**.
- **Install command-line tool** and **Uninstall command-line tool** (macOS, command palette and About box) link `/usr/local/bin/openflume` to the command line inside the app, asking for your password when that folder is protected.
- `openflume-app model.fn` opens that model at startup.

### Changed

- The editor runs on egui 0.38. Text renders more crisply, dialogs move only by their title bar, and dragging with a mouse no longer scrolls (touch still does).
- Building from source needs Rust 1.95 or newer.

### Known limitations

- The desktop packages are not code-signed. On a Mac, open OpenFLUME the first time with right-click → Open, or System Settings → Privacy & Security → Open Anyway. On Windows, SmartScreen may ask you to confirm the installer.

## [0.5.0] - 2026-12-16

OpenFLUME is written in Rust. It ships as a desktop editor for macOS, Linux and Windows, the same editor in the browser, an `openflume` command line and a native Python wheel. Models in the `.fn` format load unchanged except as listed under Breaking changes. Results equal 0.4.1's within the tolerances in the [verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md), which also lists every deliberate deviation.

### Breaking changes

- User components are Rhai scripts (`*.component.rhai`). A component defines `const metadata = #{ ... };`, `fn pressure_drop(args)` and optionally `fn heat(args)`. JavaScript components must be rewritten ([User code](docs/usercode.md)). Components run in a sandbox with no file system, network or clock, and each call is limited to 1,000,000 operations, 10,000 fluid-property calls, call depth 32, 4 KiB strings and 256 KiB of source. A component cannot keep state between calls.
- Models are decoded strictly. An unknown field, a wrongly typed value or an unknown enumeration value (for example `closureFluidState: "sometimes"`) is an error with its path.
- Fixed-step transients are limited to 10,000,000 steps (`endTime / dt`). A non-finite `endTime` or `dt` is a validation error. Use adaptive stepping for longer runs.
- Real fluids use the tabular backend by default: bicubic (P, h) tables over the equation of state, with HEOS answering near the critical point and outside the tables. Single states agree with HEOS to 1e-7 relative in T and ρ and 1e-6 in cp, μ and k. On the shipped examples the largest difference is 7.7e-5 in a ParaHydrogen conductivity. Set `fluid.params.backend: "heos"` to evaluate the equation of state directly.
- Python: `find_node` and `CoreError.js_stack` are removed; use `CoreError.kind`. `Session`, `default_session`, `shutdown`, `BridgeError`, the `session=` keywords and `CoreError.js_type` are deprecated and are removed in 0.6. Failed validation exits with code 2. There is no source distribution, and on a platform without a wheel pip installs 0.4.1: require `openflume>=0.5` ([Python package](docs/python.md)).
- `openflume serve` reads its bind host from `OPENFLUME_HOST`. On a loopback bind it refuses requests whose `Host` header is not loopback.
- Editor: charts export SVG and CSV, not PNG. On the canvas a plain mouse wheel pans; pinch or Ctrl/Cmd + scroll zooms.

### Added

- Desktop editor for macOS, Linux and Windows, with the same features as the web build. Solves run on a worker thread, and canceling a transient keeps its partial trajectory.
- `openflume` command line ([docs/cli.md](docs/cli.md)): `solve`, `validate`, `convert` (`.fn` to JSON and back), `examples`, `fluids`, `sweep` (on all cores) and `serve`. `--set PATH=VALUE` edits any field of the model before a run. Exit codes: 0 success, 1 not converged, 2 invalid input, 130 interrupted.
- Incompressible coolants from CoolProp's INCOMP library: 74 pure heat-transfer fluids and 52 solutions (MEG, MPG, brines), with ρ, cp, h, s, μ and k as functions of temperature and concentration. Validation checks the fit range, the freezing point and the concentration. New example "Glycol coolant loop".
- Every steady result reports its energy closure, global and worst node, in `openflume solve`, Python `SteadyResult.energy_closure` and the editor's run summary. A converged result that closes worse than 1e-4 of the network's throughput carries a warning.
- A validation warning when a real fluid has no viscosity or conductivity model (for example NitrousOxide): the solver then runs it frictionless, with k = 0 in convection correlations.
- Python: native extension with no Node.js dependency; `Network.sweep`, `of.sweep` and `Network.assign`; `Network.example` accepts the example slug; `CoreError.kind`; musllinux wheels. Solves release the GIL, and Ctrl-C cancels a running solve.
- `--backend tabular|heos` on `openflume solve` and `fluids props`, `backend=` in Python, and a **Property backend** setting in Setup > Fluids.
- Autosave recovery: an autosave that no longer decodes is backed up, opened without its unknown fields where possible, and never overwritten silently.
- The editor's About box (version, license, credits) and the "O" window and Dock icon.

### Changed

- Solves are 1.6× to 109× faster than in 0.4.1 on the shipped examples (median 3.9×).
- Results are bit-identical on macOS, Linux, Windows and in the browser.
- Steady real-fluid solves take the soft-convergence exit only when the energy balance closes within 1e-4 of the network's throughput, globally and at every node. Solves that stopped early with an open balance now iterate further; transient steps are unchanged.
- The validation reports are generated by `openflume-report` on the tabular backend. The subcooled-LN₂ rows of the chilldown report change: they are numerically chaotic in 0.4.1 and 0.5.0 alike, and the report quotes them as bands ([chilldown report](docs/validation/chilldown-report.md), "Outlet pressure and the exit restriction").
- Editor:
  - **Run** colors the network by pressure and opens a results dock under the canvas: tables for a steady run, a plot for a transient one. Quantity views (Pressure, Temperature, Mass flow, Quality, Profile, Custom) replace the plot tabs.
  - One time control in the dock drives the canvas colors, the labels and the plot cursor.
  - Selecting an element previews its series on the plot; **Keep** pins it.
  - A searchable **Parts** panel replaces the canvas tool rail. There are no canvas modes: dragging on empty canvas draws a selection box, and dragging from a port connects with the last-used component.
  - Overlapping connections fan out into separate curves.
  - Setup pages have a label column, help under each control, a reason on every control that has no effect, and Advanced groups that show what differs from the published values.
  - An IDE-style window: editor tabs, a status bar with the run state and issues, a tree outline and a property-sheet inspector, on one design system with perceptual color maps checked for color-vision deficiency.

### Fixed

- A steady real-fluid solve could be certified converged with its energy balance open. On a closed water loop, 0.4.1 stopped with 43.8 W of a 20 kW throughput unaccounted for and loop temperatures 0.12 K low.
- Inspecting a canvas selection also listed the results of any branch or conductor that shared a selected node's id.

### Known limitations

- The subcooled-LN₂ chilldown rows are numerically chaotic: a relative perturbation of 1e-15 of the initial wall temperature moves their knee by seconds. Read them as bands ([verification record, finding 1](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md#3-findings)).
- Rhai's `**` operator is not bit-reproducible across platforms; `pow()` is.
- Nitrogen PT states below the triple pressure are refused, as in 0.4.1; PH states there solve.
- A real fluid without a transport model runs frictionless; the editor warns.
- There is no Python wheel for Windows ARM64, ppc64le, s390x, 32-bit platforms or Pyodide.

## [0.4.1] - 2026-11-11

Transient performance fixes and two transient solver settings whose defaults keep the previous behavior. With default settings, solutions are bit-identical to 0.4.0; transient results gain the diagnostic fields `stepOuterIterations` and `outerCapSteps`.

### Added

- `settings.closureFluidState: "lagged"` (transient; default `"current"`, bit-identical to 0.4.0). Every convection correlation, named models and custom expressions alike, is evaluated with the fluid-node inputs of the start-of-step state: pressure, enthalpy and everything derived from them (T, quality, phase, density, transport and saturation properties), and the branch flows behind G and Re. The wall temperature stays the current iterate, so regime switches on wall superheat stay implicit, and the conductor heat rate is still h·A·(T_wall − T_fluid) at the current iterate. Within a step h then depends only on the wall temperature. This removes the outer-loop feedback of a correlation that depends steeply on the iterate's own fluid state, such as a custom h with a dry-out taper `smoothstep(0.95, 1, quality)`, where the iteration swung between a wet and a dry state, ran to the 1000-outer cap and returned its lowest-residual iterate. It costs an O(Δt) lag in h's response to the fluid state. Retries and adaptive half steps lag to the start of their own (sub)step, the recorded `heatTransferCoeff`/`heatRate` use the same inputs, and steady solves ignore the setting ([user manual §4.4.1](docs/user-manual.md), [`solver-convergence.md`](docs/solver-convergence.md) §3.3). On the 7 m LN₂ chilldown line (10 segments, dt = 0.25 s), 0 to 40 s takes 10 s instead of 208 s and no step reaches the cap (18 did; at most 32 outers per step, median 3); the full 200 s run takes 69 s. Wall-temperature histories differ from the default mode by 0.53 K RMS on average over the wall nodes (largest 15 K, at the inlet wall as the quench front passes); at dt = 0.125 s the difference halves (0.27 K, largest 7.2 K), as an O(Δt) lag should. On this line the lag is the larger time-step error: halving dt in the default mode moves the wall temperatures by 0.09 K RMS. On a 15-segment liquid-hydrogen line (0 to 2 s), 6.5 s instead of 37 s, no cap hit (1 before), wall temperatures within 1.6 K.
- `settings.maxOuterIterations` (transient, positive integer, default 1000) exposes the cap on the outer coupling iterations of one step attempt, as a safety net. Fixed-step results report the outer iterations of each step in `stepOuterIterations` (summed over the retry attempts, like `stepNewtonIterations`), and every transient result reports `outerCapSteps`, the number of steps (adaptive stepping: candidate solves) in which an attempt ran to the cap. Both settings are validated in every mode and pass through the Python package's `settings` dict unchanged.
- `scripts/transient-perf-harness.ts --set key=value` overrides a `settings` field for a run (for example `--set closureFluidState=lagged --set dt=0.125`) and prints the outer-iteration summary.

### Performance

- Transient real-fluid steps whose coupled outer iteration falls into an exact periodic orbit no longer grind to the 1000-outer cap. With a discontinuous custom h correlation (a liquid/vapor branch switch), every inner Newton certifies but the state swings between the same iterates forever, so neither the settle test nor the above-bar progress detector fires. The outer loop now snapshots the state it carries between outer iterations (`src/core/solver/outerCycle.ts`). When a snapshot repeats bit for bit, the remaining outers would replay the recorded ones exactly, so the loop stops and adds up their iteration counts. The returned state, every history and `stepNewtonIterations` are bit-identical to the full run. On a 7 m LN₂ chilldown line (10 segments, dt = 0.25 s, 200 s) 11 steps hit such an orbit; they took about 12 to 22 s each and now take 1.5 to 8 s. Orbits that repeat only up to round-off (113 steps of the same run, about 14 s each) are not detected and still run to the cap. With `settings.closureFluidState: "lagged"` (see Added) no step of that run reaches the cap.
- Expressions (custom h correlations, logic rules, parameter formulas) are evaluated over a hash-consed DAG, and a repeated subexpression is computed once per evaluation instead of at every occurrence, with bit-identical results. Only subexpressions built from literals, variables and built-in functions are shared; one that calls a function supplied by the caller's scope is re-evaluated, and such a call clears the shared values. Generated correlations repeat subtrees heavily: the 1 MB chilldown h expression has 143,573 nodes but only 1,388 distinct subtrees, and the liquid branch now evaluates 17 to 43 times faster (0.5 to 1.7 ms down to 30 to 40 µs). `buildSolverContext` parses a custom h source that several conductors share once.
- `scripts/transient-perf-harness.ts` prints per-step wall time, residual, Jacobian, linear-solve, custom-h and property-call counts for any transient `NetworkConfig`. `scripts/compare-transient-results.ts` compares two saved results element by element. `setPerfEnabled(true, { trackUniqueKeys: false })` turns off the exact-key sets, which grow without bound on long runs.

## [0.4.0] - 2026-11-10

### Added

- Catalog fluids with no built-in viscosity or conductivity (for example R21, the Shuttle radiator coolant) can now be used in a network that carries its own transport. Declare `fluid.params.transport = "external"` on a `realFluid`. Density, specific heat and enthalpy still come from CoolProp, imposed-flow (`flowSource`) branches need no viscosity, and a `custom` convection expression supplies its own mu(T) and k(T). Validation protects the promise (`src/core/validate/externalTransport.ts`). On such a fluid every branch component that reads viscosity (`pipe`, `heatedPipe`, `bend`, `rectChannel`, `capillaryChannel`, `customResistance`, `userComponent`) is rejected, a named convection model is rejected, and a custom expression that reads the absent `mu`, `k`, `Pr` or `Re` is rejected, each with a message that says why. Fluids without the declaration behave exactly as before and are still rejected with a zero-transport error that now names the opt-in. Used by the MRS radiator validation case (`src/validation/mrsRadiator.ts`).
- Shuttle Modular Radiator System (MRS) thermal-vacuum case, a deliberately small system-level test of the thermal network ([report](docs/validation/mrs-report.md), pre-registered in [`mrs-protocol.md`](docs/validation/mrs-protocol.md)). It recreates two measured series chains (test points 1A and 54 of LTV T169-28, NASA CR-140269, 16 panel outlet temperatures) with a resolved panel model (`src/validation/mrsRadiator.ts`: eleven tubes, fins, radiation to a -280 F sink, imposed leg flows, R21 transport from the REFPROP R21 model) and compares them with the test, the 1973 model's tabulated predictions and an independent hand calculation (`scripts/reference/mrs_hand_calc.py`). The report is regenerated by `scripts/mrs-validation-report.ts`, the CI gate (`src/validation/__tests__/mrsRadiator.test.ts`) solves one chain of four panels at 4 segments in about 6 s. It verifies conduction, radiation, convection to the fluid with external transport, and the series and parallel bookkeeping of imposed flows, with energy and mass closure of every panel. It does not verify hydraulics (the flows are imposed), the prime tube, the low-load frozen-tube regime, or the other nine primary points of the protocol.
- NASA SP-125 A-1 stage engine balance, a basic code-to-code balance against a published design example ([report](docs/validation/engine-balance-report.md), pre-registered in [`engine-balance-protocol.md`](docs/validation/engine-balance-protocol.md)). A 750 klbf LOX/RP-1 gas-generator-cycle engine is built from existing components (`src/validation/a1Engine.ts`): square-law feed-line restrictions sized from the printed drops, two pumps with a stated head-flow shape through the design point and affinity scaling, a reacting junction chamber with a choked throat, the gas generator lines and the turbine as a choked orifice with the book's gas state. Turbine power, pump powers and the balance residual are post-processed, because OpenFLUME has no turbine component and no shaft speed unknown. The balance is closed by a script-level iteration on the common shaft speed with an inner root find on the gas generator pressure, so it is nested and not a simultaneous solve. The report compares 31 printed values with the model, lists the book's own internal inconsistencies, and states which numbers are reproduced by sizing. The CI gate (`src/validation/__tests__/a1Engine.test.ts`) runs in about 6 s. It verifies the pressure-budget bookkeeping and the post-processed power balance of a design example. It does not verify any turbomachinery physics, the gas generator thermochemistry, or a simultaneous pump and turbine solve. Regenerated by `scripts/engine-balance-report.ts`.
- Anzelius–Schumann analytic verification of transient conjugate wall–fluid heat transfer, as case 6 of the [thermal network report](docs/validation/thermal-network-report.md). The closed form (`src/validation/schumann.ts`, wall θ_w = J(τ, ζ) with J the Marcum Q₁ function) is evaluated without scipy as a positive Poisson-mixture series, held to 1e-10 relative against an 80-digit decimal evaluation and scipy over arguments up to 1200 and results down to 1e-54. The network builder and comparison (`src/validation/schumannConjugate.ts`) set up the 26 in, 3/16 in ID aluminum tube of Cross et al. (2002) with constant h, an incompressible fluid and constant mass flow. CI gates (`schumann.test.ts`, `schumannConjugate.test.ts`) check the closed form against reference values and limits, the wall temperature at three stations within 1.5 times the measured error at N = 20 and Δt = 0.25 s (b = 0.94 and 4 1/m: 7.1e-3 and 2.1e-2 of the initial wall–inlet difference measured), first-order convergence under joint refinement of N and Δt (observed order 0.8 to 1.2), no stalled steps, and the global energy balance. The report sweeps N = 10, 20, 40 against Δt = 2 to 0.03125 s (3.0e-3 and 1.0e-2 at the finest corner, observed order 0.94 to 0.99) and plots the closed form against OpenFLUME at three stations. The case verifies the advective coupling, time integration and upwind discretization, not any boiling closure.
- Fixed-stepping transient results carry `stepNewtonIterations`, the inner Newton iterations (Jacobian evaluations) of each step summed over its outer iterations. The residual series do not show cost: a step can certify after running every inner loop to `maxIterations`.
- `#example=<slug>` in the app URL opens a built-in example directly (for example `#example=tank-blowdown`). If the browser already holds a model, you are asked before it is replaced.
- Documentation website at https://openflume.github.io/, built with VitePress (`site/`) from `docs/` and published by the `OpenFLUME/openflume.github.io` repository. It adds getting-started and tutorial guides, an examples gallery, notes for GFSSP and SINDA/FLUINT users, comparison pages, a verification overview, teaching labs, a blog, and a citation page. CI builds the site on every pull request to catch dead links.
- OpenGraph/Twitter card metadata, `SoftwareApplication` structured data, and a social preview image (`public/og-image.png`, rendered by `scripts/brand/render-og-image.ts`) for the app. The docs site also publishes an `llms.txt`.
- Three validation-against-experiment reports, generated from live solves with CI gates: [cryogenic chilldown](docs/validation/chilldown-report.md) (NBS 9264 Table 6 compared three ways — experiment, GFSSP's published predictions, OpenFLUME — with grid and definition sensitivity and the trusted wall-temperature traces), [choked flow and cavitation](docs/validation/choked-flow-report.md) (nitrogen and methane through four nozzles and a sharp-edged orifice, NASA TP-1484 and TM X-71760, segmented by inlet regime; Hord's liquid-hydrogen venturi cavities, NASA CR-2054), and [tank self-pressurization](docs/validation/tank-self-pressurization-report.md) (NASA TM-103804). The datasets are transcribed into `src/validation/generated/experimentalData.ts` by `npm run gen:experimental-data`, with a source hash checked in CI.
- [Code-to-code benchmarks report](docs/validation/benchmarks-report.md) (`scripts/benchmarks-report.ts`): for each benchmark of user manual §8.3, the reference type (GFSSP output, SINDA/FLUINT output, analytic fin solution, ε-NTU, independent RK4), the error the solver achieves, and the test gate. Example 13 is labeled analytic verification and SINDA/FLUINT Sample F as emulated with logic rules. The benchmark tests log the achieved values.

### Fixed

- Transient steps at the edge of the saturation dome could stall in every tier of the retry cascade: all tiers start from the same predictor, and where a node's step solution lies just outside the dome the kink of ρ(P, h) at the saturation line can hold the iteration inside it. When every tier fails, one more attempt now starts each in-dome node 5 % of the latent heat outside its nearer saturation edge. The NBS 9264 subcooled LN₂ 74.97 psia row (3 segments) stalled at t = 85 s on Node 22.13, the CI version, and the slow chilldown baseline failed on `main`; on Node 22.13 the restart removes all stalled steps of the eighteen 3-segment rows, and rows that already converged are unchanged. `.nvmrc` is now 22.13.0, the `engines` minimum used by CI (was 22.9.0). The chilldown report's per-solve limit is 1200 s (was 420 s; the 30-segment subcooled LH₂ 86.73 psia solve took about 420 s on Node 22.13). The validation reports were regenerated on Node 22.13; only the chilldown numbers moved. Over the eighteen Table-6 rows the mean absolute error is 20.0 % (signed mean +5.4 %, 5 of 18 late; was 19.3 %, +6.3 %, 6 late), against 7.6 % for GFSSP, and no row is flagged (was three); without the subcooled LN₂ rows it is 10.2 % over 13 rows (GFSSP 8.3 %). Subcooled LH₂ 36.75 psia is 120.9 s (−18.3 %; was 139.0 s, flagged), subcooled LH₂ 111.72 psia 40.0 s, subcooled LN₂ 36.75 psia 320.5 s (+44.4 %). The subcooled LN₂ 61.74 psia case now reaches the knee at 30 segments, 208.4 s (+61.6 %) with one stalled step, so the 30-segment subset is four cases at 25.5 % (GFSSP 5.6 %; was three cases at 13.5 %, GFSSP 4.6 %). At the documented 12.05 psia outlet that case is +174.3 % at 3 segments (was +102 %, flagged). The report's text on flagged rows, the 30-segment outlet-pressure solves and stopped solves is now generated from the results.
- Transient inner Newton loops ran to `maxIterations` when the raw residual settled on a floating-point floor just above `tolerance` (#54). The Anzelius–Schumann network at N = 60 and tolerance 1e-10 spent 500 Jacobian evaluations per step, 39 s for 20 steps, and then certified each step on the scaled residual anyway. The no-progress bail did not cover the band between `tolerance` and 100 times `tolerance`. In a transient step the inner loop now also stops after two iterations without a 1e-4 relative improvement when the raw norm is in that band and the certifying scaled residual at the best iterate is below `tolerance` itself (mass rows judged against the flow-scaled floor). A later outer iteration of the same step that starts at or below that floor is accepted without iterating. The 20 steps now take 0.24 s at N = 60 and 0.39 s at N = 80 with bit-identical results, and N ≤ 50 is unchanged.
- A gas or single-phase real-fluid `orifice` with flow against its declared direction converged to zero flow: the closure picked its upstream state by the sign of the flow and never returned a negative flow. It is now evaluated at the higher-pressure node and signed by the pressure difference, and its momentum row is written in pressure units so that Newton does not cycle at a zero-flow (dead-end) orifice.
- Steady solves of a dead-end gas node behind a compressible `orifice` (the Tank blowdown example solved steady) ran to the 1 Pa pressure floor once the orifice residual was signed by the pressure difference: the first Newton target lay far below zero, the clamp left the node where the orifice chokes into it, and its pressure column was empty. The pseudo-transient shift now has the physical sign on mass rows (net inflow raises pressure), an empty pressure column gets a unit pseudo-storage term instead of the dense solver's arbitrary pivot, steady solves limit the per-iteration pressure drop of a gas node on an orifice branch to 20 % (damping only; the root is unchanged), and a node with no inflow, heat or convection keeps its temperature. The solve now converges to equal pressures and zero flow.
- `areaChange`: the reversible term ½ρ(v_out² − v_in²) was unsigned, so under flow reversal a declared geometry and its mirror image gave different pressure drops; it is now odd in ṁ like the loss. With `momentumFlux` on, a contraction also received a second reversible acceleration term (and an expansion none), because the momentum-flux code read the component's areas as taper end areas; it now adds only the density-change acceleration.
- NBS 9264 chilldown validation: the cases use temperature-dependent OFHC copper wall properties (`wallMaterial: "ofhc-copper"`), and the report solves all eighteen Table-6 rows with GFSSP alongside.
- NBS 9264 chilldown line model: the end wall nodes had no fluid node of their own, and the outlet wall (the wall that defines the station-4 chilldown time) was chilled by fluid a segment length L/N upstream of it. At a 10 s step the subcooled LN₂ knee of the 61.74 psia case grew by 44 s from 3 to 12 segments for that reason alone. `buildChilldownTwoPhase` has a new `endNodeLayout: "internal"` option that reproduces GFSSP's layout (AIAA 2015-3850 §4.3: N segments between N + 1 internal fluid nodes, each with a wall node, and the boundary nodes on short branches), so every wall node convects to a solved fluid node at its own position; with it the same knee moves by 5 s. The default is unchanged (`endNodeLayout: "boundary"`); the validation solves use the new layout through `NBS_LINE_WALL_MODEL`. The end wall nodes carry half a segment and the end fluid nodes half a segment of volume, so the total wall mass, wetted area and fluid volume are the line's.
- NBS 9264 chilldown validation, knee definition: the Table-6 chilldown times used T_sat at the late-time local pressure plus 15 K while the digitized-trace comparison used the inlet temperature plus 15 K, a threshold 15–19 K higher for saturated nitrogen, which reversed the sign of the error for the same run. One definition (`localSaturationThreshold`) is now applied to the model and to the digitized trace of the run.
- NBS 9264 chilldown validation, initial temperature: the solves started from 300 K although the digitized traces start between 269 and 307 K. Each solve now starts from its run's measured initial wall temperature (`nbsInitialTemperature.ts`; the nine rows without a digitized run use the mean of the eleven runs, with the lowest and highest as the sensitivity bracket).
- CoolProp flashes aborted on compressed liquid: the P–h clamp could leave a single-phase state below the property library's range, the flash threw, and a few hundred thrown exceptions ended in a WebAssembly abort that made the module unusable for the rest of the process (refined subcooled chilldown solves). `clampToValidPH` now floors the enthalpy at the compressed-liquid minimum inside the band where that floor can bind, with unit tests.
- NBS 9264 chilldown report: bounded and honest about cost. All eighteen rows are solved at 3 segments and a four-case subset (saturated and subcooled LN₂ and LH₂) at 3, 6, 12 and GFSSP's 30 segments, with a time-step study; each solve is a child process with a 300 s limit and failures and non-converged solves are listed. The mean absolute error over the eighteen rows was 24.3 % (GFSSP 7.6 %) before the flow-model changes below; subcooled LN₂ is not quoted at 30 segments. The earlier 13.5 % was computed with a 300 K start, a threshold that differed between the table and the traces, and the earlier layout. The CI gate on the subcooled 74.97 psia case no longer asserts that it is shorter than the saturated case (the model's is longer), and it keeps the factor-of-1.6 band.
- NBS 9264 chilldown validation, flow model: the solves ran without longitudinal inertia, which GFSSP's chilldown formulation includes (Cross, Majumdar, Bennett and Malla 2002, Eq. 17), and the outflow of the vapor-filled line was supersonic at the outlet node (Mach up to 1.93 at 30 segments, now at most 0.72). `buildChilldownTwoPhase` has a new `longitudinalInertia` option (the momentum-flux and kinetic-energy terms) and a new `inletRestrictionK` option that replaces the short inlet branch by a K-factor `resistance` on the line's area, standing for the dewar valve and entrance (GFSSP's inlet restriction coefficient is not published; K = 2 from a sharp-edged entrance plus an open valve, with K = 1 and 5 as the sensitivity, never fitted). Without it the first fluid node sat at the dewar pressure and a subcooled inlet flipped it between liquid and two-phase, which stalled six of the eighteen N = 3 solves (three with it). Defaults are unchanged; the validation solves use both through `NBS_LINE_FLOW_MODEL`. The outlet stays at 101 325 Pa: at the documented 12.05 psia the subcooled LN₂ outlet node stays two-phase without GFSSP's exit restriction, whose coefficient is not published, and the 61.74 psia knee goes from +49 % to +102 %. Over the eighteen rows the mean absolute error is now 19.3 % (GFSSP 7.6 %); without the three flagged rows 19.7 %, and without the subcooled LN₂ rows as well 10.1 % over eleven rows (GFSSP 8.7 %). The report flags every solve with stalled steps, lists the energy closure of every row and excludes flagged rows from the summary statistics, and the solve harness counts the kinetic energy in the closure and returns the partial histories of a solve stopped at its time limit. The CI gates keep their bands (saturated 74.97 psia now 129.4 s, slow-suite saturated mean 7.8 %).
- Report charts: a non-finite point (a failed solve) no longer blanks the whole chart; it is left out as a gap. The subcooled LN₂ grid-study figure of the chilldown report was empty.
- NBS 9264 trust levels are assigned from the experimental record alone (overlapping cold tails, or a valve opened before the chart's zero time), not from the model's error. Four subcooled hydrogen runs are diagnostic only and seven runs, saturated and subcooled, are trusted.
- Tank-transient report: the two-tank and scheduled-valve RK4 references modeled the orifice as incompressible Bernoulli while the solver applies the isentropic gas-orifice closure; both now use the same closure. The report states that every pressure and temperature trace agrees within 1.5 % and the scheduled-valve flow trace within 5.6 % of its peak. The hydraulics report counts all 51 compared quantities.
- Validation figures: report captions are no longer drawn inside schematic images, and axis labels and titles use readable text (p/p\*, Pv, Cd, frozen γ, psia in the chilldown trace titles).
- User manual: fourteen shipped examples and nineteen branch types (#21); the friction-factor transition as implemented, 64/Re below Re 2300 and a smoothstep blend to Swamee–Jain at 4000 (#22); the heated-pipe and radiator examples as they ship (#24); reacting junctions run in transients; the compressible duct cases are analytic verification; the Darr & Hartwig (2020) title. The README's experimental-validation statement now names only the datasets that reports compare (#23).
- Steady central-scheme (`momentumFluxScheme: "central"`) solves of constant-area compressible ducts could report "converged" on an expansion-shock root with no warning. A uniform 20-segment Fanno duct started cold at relaxation 0.5 jumped from M 0.70 to M 1.40 mid-duct and left the last internal node at 122 kPa, M 1.25. The second-law audit treated every node of a constant-area duct as an area minimum, which put the whole duct in the relaxed near-sonic tolerance, and a jump that includes the branch's friction can raise entropy. The audit now requires a strict area minimum and also rejects subsonic-to-supersonic crossings away from one (unless the downwind node is cooled or the passage widens there). Re-seeded re-solves are capped at 12 instead of 2, so a jump can be walked out of a long duct; the same duct now reaches the physical root (mass flow within 0.05 % of the Fanno value) at every relaxation tested.

## [0.3.1] - 2026-11-03

### Added

- `openflume` Python package (`python/`, `pip install openflume`). It provides load/validate/solve for `.fn` and JSON models, steady and transient results with numpy/pandas conversion, fluid properties and CEA combustion lookups, the built-in examples, and an `openflume` CLI. It runs the unmodified core in a bundled Node.js runtime (`npm run build:python`). The wheel is tested on Linux, macOS, and Windows in CI and published to PyPI from release tags with trusted publishing. See [docs/python.md](docs/python.md).

## [0.3.0] - 2026-11-03

### Added

- **Microfluidic networks.** New `rectChannel` branch: a rectangular
  microchannel with the exact laminar duct resistance for any aspect ratio
  (Fourier series summed to machine precision; reproduces Shah & London f·Re
  to 0.02 %), blending to Swamee–Jain on the hydraulic diameter above Re 2300.
  Reported Reynolds numbers use D_h. See user manual §4.3.18.
- **Capillary-driven flow.** New `capillaryChannel` branch and node
  `initiallyWet`: partly filled rectangular channels with Young–Laplace
  capillary pressure (per-wall contact angles), displaced-gas resistance,
  hydrostatics, stop (burst) valves using the Cho et al. (2007) burst
  pressure, trigger valves, hydrophobic-entrance pinning and air-trap
  detection. Meniscus motion is integrated against a Thevenin equivalent of
  the surrounding network, exact for reservoir-driven (Washburn) and
  syringe-driven filling. `TransientResult.capillary` /
  `SteadyResult.capillary` record fill, status, node wetness and an event
  log; Results plots gain **Liquid fill** and **Wetted (0/1)** channels. New
  example **Capillary circuit (stop + trigger valve)**. See user manual
  §4.3.19 and §7.14.
- Display units µm, µm², mL, µL, nL, mL/min, µL/min and nL/min.
- **Microfluidics validation report** (`docs/validation/microfluidics-report.md`,
  `scripts/microfluidics-validation-report.ts`) and a scientific-tier suite
  (`src/validation/__tests__/microfluidics.test.ts`) rebuilding six published
  microfluidic networks from their open-access papers (Vasilakis 2019,
  Tan & Takeuchi 2007, Guermonprez 2015, Reis 2021, Olanrewaju 2016,
  Lee 2012).

### Fixed

- **Microfluidic compliance transients no longer freeze.** The Newton
  stopping test compared an absolute `tolerance` with a residual whose mass
  rows are in kg/s; at microfluidic flows (~1e-8 kg/s) every mass imbalance
  already passed, so storage-driven steps (gas cushions) were accepted at
  their warm start. Below 1e-3 kg/s the mass-flow rows are now weighted by
  the network's flow scale; at or above it the solver is unchanged bit for
  bit. A bubble-damped syringe network now matches its exact ODE to 1e-3 at
  both tol 1e-9 and the UI default 1e-6 (previously 1.2 % and 37 % error).

### Changed

- Length, area and volume auto-scaling now include µm / µm² / mL / µL / nL,
  so a 0.2 mm dimension displays as 200 µm.
- `BranchComponent` gains optional `hydraulicDiameter`, `defaultInitialMdot`
  and `exactNearZeroFlow`; components that set `exactNearZeroFlow` skip the
  residual wrappers' 1e-7 kg/s zero-flow secant, which would otherwise erase
  any constant pressure offset at microfluidic flow rates. Existing
  components are unchanged.

## [0.2.2] - 2026-09-14

### Added

- Transient reacting junctions: CEA-coupled chambers now run in transient
  mode (coupled `[P, ṁ, h]` system for ideal-gas/incompressible
  `kineticEnergy` networks). Chamber mass storage is genuine (`d(ρV)/dt`);
  the energy closure stays quasi-steady. `TransientResult.junctions` records
  a per-step summary trajectory, shown in the property panel. New example
  **LOX/RP-1 thruster (transient startup)**. See [`docs/combustion.md`](docs/combustion.md).
- **Repeat and Split — discretizing a line is a command, not a chore.**
  Select the nodes of one repeated unit and choose **Repeat…** from the
  canvas selection-actions menu: the unit is chained end-to-end into N total
  instances (`src/core/repeat.ts`), with the seam branch cloned per instance,
  boundary-crossing conductors tied to the same external node, `{ expr }`
  formulas rewritten to reference each copy's own members, and — via the
  **Link parameters to the first instance** checkbox, on by default — copied
  literal parameters bound to instance 1 as `{ "expr": "pipe('seg1').length" }`-style
  formulas, so retuning the first segment retunes the whole line. A pipe or
  heated pipe can instead be split in place via **Split…** in the canvas
  selection-actions menu, which divides the extensive fields (length,
  elevation change, and a heated pipe's `ua`) across the segments rather than
  duplicating them. Each operation is a single undo step. Known limitations
  (series chaining only; controllers, logic rules, and reacting junctions are
  not cloned; the count is not stored) are stated in the user's manual,
  §3.13.

### Changed

- **The formula tokenizer moved to `src/core/usercode/`** so core-side
  authoring transforms (`core/usercode/rewriteIds.ts`, used by Repeat and
  Duplicate) can share it without a ui→core dependency inversion;
  `src/ui/formulaTokens.ts` remains as a re-export shim, so existing UI
  imports keep working.
- Adaptive step-doubling error control now covers every dynamic state: the
  mass flow of fluid-inertia branches (new `adaptive.absTolMdot`, default
  1e-4 kg/s) and the integrated state of stateful components (a dynamic check
  valve's opening). Components are advanced along both candidate trajectories
  and rolled back on rejection — the two-half-step path sees the mid-step
  valve position — so slam-shut and chatter now drive the step size instead
  of being integrated once after the fact. Fixed stepping is unchanged.
- Library API (`src/core/index.ts`): `FluidModel` gains a required
  `capabilities: { twoPhase, enthalpyState }` member that the solver dispatches
  its formulation on (`ANALYTIC_FLUID_CAPABILITIES` is exported for
  constant-property models); `BranchComponent` gains optional `snapshotState` /
  `restoreState` / `dynamicState` hooks alongside `advanceState` for
  components with integrated state; `validateReferences` (editor-level
  referential integrity) is exported beside `validateNetwork`; and the text
  projection's `ParseResult` now carries `document` (editable) as well as
  `config` (solvable), with every `ParseError` tagged by `stage`.
- CoolProp is now loaded only inside the solver worker. The toolbar used to
  initialize a second instance on the main thread to show a "CoolProp ready"
  pill, costing a duplicate 6.5 MB WASM fetch and a duplicated chunk; the
  health pill now reports "Loading fluid properties…" from the worker's own
  status while a run initializes.

### Fixed

- **Duplicate now retargets formulas at the copies.** Duplicating entities
  whose fields held `{ expr }` references to fellow copied members (a node
  whose volume is `pipe('p1').volume`, duplicated together with `p1`)
  previously produced copies that silently kept pointing at the _originals_;
  the expressions are now rewritten through the duplicate's id map.
- Adaptive time stepping no longer attempts a ~1e-16 s step when the
  accumulated time lands a few ulps short of `endTime`. With a fluid-inertia
  branch that degenerate step could not converge and the whole run was
  reported unconverged at its own end time.
- A saved work-in-progress model that the solver would reject (no boundary
  node yet, a transient without volumes, …) now reopens. Load used to run
  full solver validation and refuse the file, while Save had written it
  without complaint; the editor now opens it and shows the remaining issues.
  Files with dangling references or duplicate ids — states the editor
  itself can never produce — are still rejected.
- Transient steps of incompressible / ideal-gas / compressible-liquid networks
  are now certified `converged` only when the inner Newton actually met the
  row-floor-scaled residual bar, the same test real-fluid steps already used.
  They were previously certified unconditionally, which hid unsolvable steps:
  the **Entrapped-air line** example's first step could not balance its
  momentum rows (the pipes' `initialMdot` warm start was being used as ṁ(0)
  in the fluid-inertia term behind a closed valve) and was reported converged.
  The example now starts its water column at rest, and `initialMdot` is
  documented as a true initial condition for inertia pipes.
- A transient step whose reaction sub-step (Arrhenius kinetics, integrated
  after the transport solve) fails to integrate is no longer reported
  `converged`. The failure was silently swallowed, leaving the node at its
  pre-reaction state inside a certified step; the step now reports
  `converged: false` (and adaptive stepping rejects and shrinks it).
- A step during which a real-fluid property evaluation fell through to the
  last-resort fabricated state (`T = 300 K, ρ = 100 kg/m³`, kept only to
  avoid a WASM crash) is no longer certified. Steady solves report
  `converged: false` with a `propertyFallbacks` count; transient steps discard
  the affected retry tier and re-solve, so a fabricated value can never reach
  an accepted state unnoticed.
- Variant patches now record every top-level document edit (`fluids`,
  `species`, `controllers`, `notes`, `groups`, `logic`, `registers`,
  `junctions`, `closureParams`, `componentLibrary`) via a new `patch.fields`
  bucket, and deleted fields use a JSON-safe `null` marker. Previously such
  edits were displayed while a variant was active but silently dropped from
  the saved patch, so they vanished on the next variant switch or reload.
  Renaming the model while a variant is active now edits the file rather than
  being lost.
- Manual runs are filed under the variant that was active when the run
  _started_. Switching variants mid-solve used to misfile the completed run
  under the newly active variant; loading another model mid-solve used to
  push the old model's run into the new model's history.
- Run history now survives a reload after the model has been edited. The
  localStorage mirror was keyed on the config hash, which every edit moved
  past, so any edit after a run silently orphaned the session's history on
  the next reload. It is now keyed on a per-document session token.

### Security

- Sweeps now pass through the same preflight as a manual run before any
  variant reaches the solver worker: embedded user-component code must be
  trusted, referenced components must be embedded, and the model must
  validate. Previously a sweep could execute embedded component code that the
  manual Run button would have blocked pending the user's approval.

## [0.2.1] - 2026-08-23

### Added

- **Results tab overhaul: plots you compose, instead of views we chose.**
  - The tab now holds any number of **plots**, each its own tab (add, rename by
    double-click, close). A plot is an **x axis** plus a **list of channels** —
    that is the entire model. Two questions can be on screen at once instead of
    one replacing the other, and plots live in the store so leaving the tab
    does not discard them.
  - **The x axis is the only mode there is**: Time (transient), Station along a
    flow path, Position X/Y/Z, or Element order. It decides what a channel
    means, and the distinction is load-bearing: on a time axis a channel is a
    SERIES (three node pressures draw three lines), on any spatial axis it is a
    POINT (three node pressures draw one line across the network, because what
    varies along the axis is the element, not the sample). Getting that
    backwards is what makes a generic plotter useless for network results.
  - Plotting node pressures against **Station** is therefore the hydraulic
    grade line, answering "where is my pressure going" rather than "how big is
    each value".
    - Flow direction is a RESULT, not a declaration: `type: "boundary"` marks a
      reservoir and a branch's `from → to` is only a sign convention. New
      `src/ui/flowPath.ts` orients the network by the solved `mdot` signs and
      walks it downstream, so reverse flow renders the right way round.
    - The path selector offers every candidate, best first by throughput (the
      narrowest segment, not the first — paths out of one inlet share their
      opening run). A tee contributes one path per outlet, two uncoupled
      streams contribute their own, a closed circulation loop with a single
      boundary is offered as a loop, and a discharging tank seeds a path from
      the internal node the mass is leaving.
    - Per-span quantities (a branch's mass flow or ΔP) draw as stairs, because
      a component's value does not vary along itself.
  - **Axes degrade honestly**: Station is real meters when every component on
    the path carries a length or its endpoints carry physical positions, and an
    index that says so when even one does not. An element with no coordinate on
    the chosen axis is left out and named, never placed at zero.
  - **A new plot is EMPTY.** Nothing is pre-selected: which of several hundred
    channels matters is not something the tool can guess.
  - **The x axis is chosen AT the axis**: the label under the chart is the
    control, with the flow-path selector beside it. Exports still name the
    axis in their title line, so a downloaded image loses nothing.
  - **The channel picker states what is plotted.** A **Plotted** block at the
    top lists the plot's channels with their values and an × to drop each,
    because "what am I looking at" should never require scrolling a list.
    Below it, one line of familiar controls narrows everything the result
    carries: a search box, a sort menu (by quantity, the default, or by
    element) and a filter menu (element types, each with its canvas glyph).
    The previous row of bare toggle buttons read as neither a filter nor a
    sort. Presets became one compact control rather than the front door.
  - **Findings** (`src/core/resultFindings.ts`, the post-run companion to
    `modelAdvisor.ts`) — deterministic readings with their reasons: the
    component that dominates the pressure drop, branches running backwards,
    near-sonic and sonic flow, mass that does not balance at a steady junction,
    and solver advisories passed through verbatim. Each selects the element it
    names. Silent when the result reads cleanly. "Dominant" requires both half
    the total loss AND twice the runner-up, so an even 50/50 split is not
    reported as domination.
  - `src/core/graph.ts` — the adjacency, traversal and station-axis primitives
    both this and `geometry.ts` needed; `geometry.ts`'s private pipe-path
    helpers now come from there, so there is one implementation.
  - **The Results tab's title IS the run selector.** The sticky run strip is gone;
    the heading that said "Plots" now names the displayed run, switches to any
    record, and carries the outcome badge, the run's evidence and its
    partial/baseline flags. A heading that says nothing over a bar that repeats
    itself was two lines of chrome for one fact. The strip's jump buttons go
    with it — each section already opens from its own header.
  - **Charts label their axes like charts**: the y quantity is written down the
    y axis rather than in a header line above the plot, which pairs with the x
    axis selector already sitting in the x label's place.
  - **Any number of runs on one plot.** A plot's **Results** row names the run it
    reads and offers **+ Compare run…** for every other record; the same
    channels are resolved against each and drawn on the same axes, dashed and
    color-matched to the channel they mirror, each labeled with its run. This
    is the comparison run history exists for — "which design was better?" — and
    it is per-plot, so one tab can compare two designs while the next reads the
    latest run alone (cap: four overlays).
    - Each overlay is resolved against **its own captured config**, so a
      variant that moved a node or lengthened a pipe plots on the geometry it
      actually ran.
    - `resampleOnto` (`plotSeries.ts`) interpolates an overlay onto the plot's
      x grid instead of reading it off by index, which would silently slide a
      run sampled on a different timestep along the axis — the exact error a
      comparison plot exists to prevent. Per-span quantities hold their value
      rather than sloping, and nothing is extrapolated past what a run covers.
    - The pinned baseline now renders through this same path rather than its
      own one-off overlay.
  - `InteractiveChart` gained per-series stepped rendering, and now skips
    non-finite samples instead of letting one `NaN` invalidate the whole
    polyline and drop the series.
- **Simulation variants** — a model file can now carry named alternatives to
  its network, so one `.fn` holds the design and the cases you want to compare
  against it.
  - Stored inside the `.fn` file as a new `variants:` field holding SPARSE
    patches (settings, per-element field overrides, added and removed
    elements) rather than copies, so the file stays small and readable as a
    diff and base edits keep propagating into every variant that does not
    override them. Files without variants serialize byte-identically, so the
    format extension is backwards compatible with no header bump.
  - `src/core/variants.ts` owns `applyVariant` / `diffVariant` as exact
    inverses (property-tested round trip). Patches naming elements the base no
    longer has are skipped and reported rather than thrown, because base edits
    and variant patches are authored independently.
  - Editing while a variant is active records into that variant's patch and
    leaves the base network untouched. Variants are excluded from the
    provenance hash, so adding one cannot stale another's results.
  - A **variant picker** at the top of the project outline switches variants
    and labels every section below it; rows the active variant overrides are
    marked, and the variant name also appears in the toolbar so it stays
    visible when the outline is hidden (Ctrl+\).
- **Runs are scoped to their model and variant.** Each run records the variant
  that produced it and appears in a flat, chronological, variant-tagged
  **Results** list; the ring-buffer cap is now per variant. Loading a different
  model clears the history, fixing runs from a previous file appearing in the
  new one's Results tab. A run from _another_ variant can be pinned as the
  comparison baseline, which is how variants are compared — the existing delta
  columns and dashed chart overlay do the work.
- **Results sidecar** — results are no longer session-only. They are mirrored
  into browser storage (so a reload resumes the session) and written to a
  portable `<model>.runs.json` containing each run's config snapshot, result,
  and diary. **Save** in the toolbar writes the model and, when there are runs,
  the sidecar with it, so one action captures the whole session; **Save** in
  the outline's Results section writes the sidecar alone. **Load** accepts a
  sidecar and attaches its runs to the open model.
- **Results can be discarded.** The **×** on a run row discards that run and
  **Discard** in the Results section header drops the whole list. Both confirm
  first, naming the run or counting the runs at stake, and both clear the
  browser-storage mirror — which also fixes the per-run delete in the Results
  tab: it used to leave the run in storage, so a reload brought it back.
  Neither is undoable, which the confirmations say.
- **Project outline polish**
  - Element rows now carry the **same symbol the canvas draws** — circle
    (internal node), rounded square (boundary), diamond (solid, dashed when
    ambient), and the component's P&ID glyph for branches and conductors — via
    a new shared `EntityGlyph` that the canvas creation rail also uses, so the
    two can no longer drift. Text badges (`PIPE`, `BND`) are gone.
  - **Instant hover summary cards**: hovering a row opens a panel naming the
    element, its endpoints, the two or three parameters that define it (with
    formula bindings shown as their expression), and its solved values when a
    run is displayed.
  - **Drag-reorder** within a section. Ordering round-trips through the `.fn`
    file and is undoable, but never marks results stale — see below.
  - Larger rotating chevrons and status icons in place of the tiny Unicode
    triangles and 7px dots.
- **Studio shell — a docked-IDE window layout** (COMSOL/FLACS direction)
  replaces the floating-panel layout. Three prototype shells (docked IDE,
  guided workflow stages, canvas-first minimal chrome) were built behind a
  `?shell=` flag, evaluated side by side, and the docked IDE won with the
  canvas-first prototype's command palette folded in; the flag and the losing
  shells were then removed. The new window is:
  - **Project outline** (left, Ctrl+\ toggles): one searchable tree over the
    whole project — Setup (solver / physics / fluids with named-fluid
    children / species / units / extensibility, each annotated with its
    current value; clicking opens the Setup tab on that section),
    every model entity (click to select and zoom), and the run history.
    Rows carry status icons fed by the readiness checks and validation errors,
    so "what is wrong and where" is answered by the tree.
  - **Docked properties inspector** (right, resizable) replacing the floating
    overlay — the panel no longer occludes the canvas, and it mounts only when
    something is selected so the canvas keeps the width otherwise.
  - **Setup as a workspace tab** replacing the modal settings dialog
    (see Changed).
  - **Command palette** (Cmd/Ctrl+K): run/cancel, place elements, open views,
    and jump to any element by id.
- **Full-detail zoom is now density-aware** — small models (≤50 elements)
  keep their canvas readout chips down to zoom 0.6 (dense models keep the
  conservative 0.75), compensating for the narrower canvas pane between the
  docks.
- **Problem-type templates in the New-model flow** — New now opens a template
  picker: Blank network (default, preserving the historical flow) plus six
  seeded starting points (liquid distribution, gas blowdown, conjugate heated
  pipe, counterflow heat exchanger, cryogenic chilldown, thruster feed) that
  pre-configure fluid, solver mode and numerics, physics flags, and a runnable
  starter topology, each labeled with what it seeds.
- **Deterministic solver-settings advisor** — `suggestSolverSettings()` in the
  core inspects the model (schedules → transient with derived dt/end time, gas
  through area changes → momentum flux + kinetic energy, two-phase-prone setups
  → extra under-relaxation, stiff transients → adaptive stepping) and the
  Solver settings tab shows each suggestion with its reason and a one-click
  Apply all. Silent when current settings already match.
- **Model readiness checklist** — `assessModelReadiness()` plus a checklist
  panel that combines advisory setup checks (topology, boundary conditions,
  connectivity, fluid, solve settings) with the live validation errors;
  each row click-selects the offending element. Hosted in the Studio drawer,
  the Guided Solve stage, and summarized in the canvas-first status strip.

- **Sectioned global settings** — six horizontal sections (Solver, Physics,
  Fluids, Species, Units, Extensibility) instead of one scrolling column of
  grids. It opens on Solver and returns there when you leave, so the basics
  stay one click away while the advanced surfaces get room.
- **Compressible formulation in the UI** — `settings.momentumFlux`,
  `kineticEnergy`, `momentumFluxScheme`, and `transonicAdmissibility` are
  editable on the new Physics tab, with the interlocks made visible (the scheme
  select is inert without momentum flux, the second-law audit is enabled only
  for the steady central-scheme case it applies to) and a derived line naming
  the formulation the current flags select. Previously these were reachable only
  by hand-editing the model text.
- **Newton strategy in the UI** — `settings.steadySolver`, `globalization`,
  `jacobian`, and the experimental `certifyAfterCoupling`, plus the adaptive
  absolute floors `adaptive.absTolP` / `absTolT`, behind an Advanced numerics
  disclosure on the Solver tab.
- **Closure-calibration editor** — `config.closureParams` (Dittus–Boelter,
  Miropolskii, Swamee–Jain constants plus the `solidCpScale` material
  multiplier) with published defaults as placeholders. Clearing a field deletes
  the key and an emptied group is dropped, so a network that overrides nothing
  stays bit-identical to one that never carried the field.
- **Species editor** — `config.species` gets a Settings tab: the species roster
  with optional whole-column cp / formation-enthalpy / viscosity properties, and
  an Arrhenius reaction list whose stoichiometry is entered per declared species
  so a reaction cannot name an unknown one. Node `massFractions` become editable
  in the property panel once species exist, with a running sum and a normalize
  action; removing a species purges its fractions.
- **Property-panel fields that had no control** — `branch.initialMdot` (as
  _Initial flow guess_, reading _Auto (0.1 kg/s)_ when unset),
  `pipe.frictionFactor` behind a Correlation/Constant-f mode selector (absent and
  zero are different configurations, so the mode is explicit),
  `pipe.diameterOut` behind a _Tapered outlet_ toggle,
  `heatedPipe.boilingModel`, `node.quality` behind a realFluid-only state-variable
  selector that keeps it mutually exclusive with temperature, and
  `node.fluidFrontInlet` on boundary nodes once a conductor opts into front
  transport.

### Changed

- **One orifice, one mass-flow law.** `orifice` and `orificeCompressible` are
  a single component. Mass flow is $\dot m = C_d A Y(r,\kappa)\sqrt{2\rho\Delta P}$
  with the ISO/AGA expansibility factor $Y$: $Y=1$ for liquids, $Y(r,\kappa)$
  (and choking at $r_*$) for gases. $\kappa$ is $\gamma$ for an ideal gas and
  $a^2\rho/P$ for a real fluid. Saved models that still say `orificeCompressible`
  load as `orifice`.

- **The steady bar charts are gone.** They normalized every channel to the
  largest value in the set, so the ordering carried no meaning and a tee
  rendered like a twenty-station chilldown: everything about how the components
  relate was lost. Plot against an axis instead — Element order gives the same
  comparison without pretending to be more.
- **The View dropdown and the preset/custom duality are gone**, along with the
  pinned set, the "primary" channel and follow-the-selection. A plot owns its
  channel list outright, so there is nothing to cap and nothing to derive;
  `src/ui/channelExplorer.ts` shrank to formatting and search.
- **The run overview cards are gone** — solve outcome, pressure and temperature
  envelopes, peak mass flow, numerical evidence, mass balance. Every one was
  already answered somewhere the analyst actually looks: the outcome and
  residual in the run strip, the envelopes in the plots themselves, and
  conservation by the mass-imbalance finding, which says so only when it is
  wrong instead of printing "0% of peak flow" on every healthy run.
- **Row status is an icon, and only for trouble** — an amber warning triangle
  or a red error circle, with healthy rows left unmarked. The green dot it
  replaces was wrong twice over: it read as one more entity glyph beside the
  outline's green boundary-node squares, and a column of "everything is fine"
  markers is noise you have to read past to find the one row that matters.
  Interior marks sit on top of the filled shapes rather than being knocked out
  of them, so the icons hold up on every row background. The variant picker's
  outcome marker shares the same component.
- **A pinned comparison baseline stays gold.** The star only turned gold on
  hover, so which run was pinned was invisible once the pointer moved away; it
  now stays lit and carries `aria-pressed`. Restoring a session also selects
  the newest run again, which fixes a pin that silently did nothing after a
  reload: pinning a baseline needs a displayed run to compare against, and
  nothing was selected.
- **Global Settings is now the Setup workspace tab**, alongside Model, Sweep,
  and Results. It had already stopped being a dialog; making it a tab makes
  the tab strip the one place that answers "which view am I in", and it now
  carries the same name as the outline section that links into it. The
  toolbar's Settings button is gone (the tab and the outline rows reach it),
  Escape no longer exits the view because a tab is not a dismissable overlay,
  and the store models it as `activeTab === 'config'` rather than a separate
  `showSettings` flag. Its six sections are unchanged, and it still opens on
  Solver and returns there when you leave.
- **The analysis workspace is the Results tab**, matching the outline's Results
  section and the run records it lists.
- **User-manual screenshots recaptured** from the 0.2.1 studio shell (docked
  outline, Setup / Results tabs, and composed plots). Regenerate with
  `npm run build && npx tsx scripts/capture-manual-figures.ts`.
- **The provenance hash now ignores entity array order.** Two configs that
  differ only in the order elements are listed describe the same network — the
  solver publishes the same id-keyed results — so `configHash` canonicalizes
  the order away, exactly as it already strips `notes`. This is what lets the
  new drag-reorder be a real, saved, undoable edit without invalidating a
  pinned run baseline. (Reordering does permute the solver's DOF layout, so a
  re-solve is physically identical but not bit-identical.)
- **The Sweep workspace's Promote now creates a saved variant** instead of
  appending a bare record to run history: the swept value becomes the variant's
  name, the swept field becomes its patch, and the promoted run is filed under
  it. Sweeps remain the session-only batch explorer; Promote is how an
  interesting point graduates into something that survives the session.
- **The run-and-readiness drawer is gone.** Run outcome already lives in the
  toolbar status pill and per-element readiness in the outline's status icons, so
  a third copy of both only cost the canvas height. `assessModelReadiness()`
  stays as the source of the outline's amber dots. The command-palette button
  moved to the toolbar.
- **Run orchestration extracted from the toolbar** — the worker/diary/trust
  lifecycle of a manual run now lives in `src/ui/runController.ts`, so any
  surface (toolbar, command palette, outline) starts and cancels runs through
  one shared, behavior-identical path.
- **Shell chrome decomposed for reuse** — the canvas tool rail is its own
  `CanvasRail` component, the Global Settings tab strip + bodies are mountable
  anywhere via `SettingsSections` (whole or one section at a time), and the
  workspace tabs / center view moved to shared shell building blocks. All
  legacy test ids are unchanged.
- **`customResistance` K(Re) tables are editable in the property panel**, as a
  Reynolds/K point grid beside the existing readout of the curve and the K last
  interpolated. A constant K can be promoted to a table (seeded flat, so K does
  not jump) and a table collapsed back. The panel no longer sends users to the
  model text view, and the optional `diameter` a table needs can be added from
  the panel rather than only edited when already present.
- **Entity and settings patches drop cleared keys** — `updateSettings`,
  `updateNode`, `updateBranch`, `updateSolidNode`, and `updateConductor` now
  remove `undefined`-valued keys at any depth instead of leaving them for the
  next `cloneConfig` JSON round-trip to strip. The in-memory config equals what
  a reload would produce, so text projection and provenance hashing see the same
  model.

## [0.2.0] - 2026-08-22

### Added

- **CEA-coupled reacting junctions** (`config.junctions`) — steady
  `kineticEnergy` solves can now join unlike oxidizer and fuel streams at a
  chamber node and close chamber pressure, O/F, temperature, and product-gas
  properties inside the monolithic Newton system. Offline NASA CEA tables
  cover LOX/RP-1 and LOX/CH₄ over 0.2–30 MPa and O/F 1–5. The shipped
  LOX/RP-1 thruster combines this closure with a choked nozzle and a
  42-station three-layer regenerative jacket; the combustion validation
  report checks CEA identities, chamber/injector balances, nozzle profiles,
  and the wall resistance network.
- **Limited-upwind momentum faces** (`settings.momentumFluxScheme`, default
  `"upwind"`) — GFSSP-style donor-cell momentum advection with MUSCL/van
  Albada limited face densities on compressible branches. Removes the
  central form's discrete expansion-shock roots by construction, making
  transonic solves seed-robust (choked flow lands 2–6 % high, first-order
  at the sonic cell). The legacy exact-integral `"central"` scheme remains
  available and is certified post-hoc by a second-law admissibility audit
  (`settings.transonicAdmissibility`) with re-seeding and
  `SteadyResult.warnings`.
- **Real-fluid transonic flow** — real-fluid (CoolProp) branches are
  upwind-eligible whenever `kineticEnergy` is on, so real fluids choke
  emergently through the same coupled `[P, ṁ, h]` Mach coupling as ideal
  gases. Validated with a nitrogen choked CD nozzle against an analytic
  ideal-gas twin (0.17 % mass-flow agreement, flat-cold-start robustness).
- **Bounded fused real-fluid value caches** — one 8192-entry exact-key
  `(fluid, P, h)` cache now serves `statePH`, `internalEnergyPH`, and
  `derivativesPH` together, while bounded generation caches cover supporting
  property lookups. This removes repeated flashes without the unbounded heap
  growth previously seen in long transients.

### Fixed

- **The toolbar no longer clips Cancel while a run is in flight** — the status
  cluster refused to shrink, so a narrow window cut into the button that stops
  a long transient. Run and Cancel are now unclippable and the in-flight
  progress readout is the one thing that yields: a number you cannot finish
  reading is cheaper to lose than the only way to stop the run.
- **Reported branch ΔP under `momentumFlux`** — the reported pressure drop
  now mirrors the converged momentum row exactly (`P_from − P_to` less the
  fluid-inertia term) instead of re-deriving a legacy constant-area central
  acceleration term that disagreed with the default upwind scheme, tapered
  branches, and junction-inlet exclusions.
- **Critical-point lookup fails loudly** — a failed CoolProp `PCRIT`/`TCRIT`
  read now throws instead of silently caching a fabricated critical point
  (`Pc = 1e7 Pa, Tc = 300 K`) that misrouted every downstream phase-region
  decision for the process lifetime.
- **Near-critical two-phase states** — the `h_g − h_f` gap is clamped in
  `statePH`'s dome branch and `twoPhaseDerivs`, so pressures approaching
  `Pc⁻` yield huge-but-finite qualities/derivatives instead of NaN/∞ in the
  Newton Jacobian. PT- and PH-path property reads gained output finiteness
  guards.
- **Zero-flow NaNs** — `darcyFrictionFactor` guards a non-finite Reynolds
  number (mdot = 0 with a zero-viscosity fluid) like its dual twin, fixing
  `Pipe`/`Bend.pressureDrop`; `HeatedPipe.getBranchHeat` returns 0 at zero
  flow instead of NaN when `ua = 0`.
- **`solveDense` regularization keeps the pivot sign** — a near-singular
  negative pivot no longer flips the Newton step direction.
- **Convection dispatcher fails loudly on an unknown correlation model**
  instead of silently evaluating it as Darr–Hartwig.
- **Pump curve validation** now requires strictly increasing flow points
  (the interpolator's assumption).
- **Canvas subnetwork creation** — a selected solid node's position is
  looked up by id (a truthiness bug could place the group container far
  from its members).
- **Formula previews** — committed formulas remain visible in the property
  panel when parameter resolution succeeds without returning that field in
  the resolved-binding map.
- **Schedule editor** — pasted multi-row blocks keep both columns; pending
  cell edits are committed and cleared before row remove/sort (a stale
  index could corrupt a reindexed row in Safari/Firefox); numeric cells
  reject trailing garbage ("10 ft") instead of silently truncating.
- **UI robustness** — `KTableField` no longer crashes on an empty K-table;
  solid-node temperature CSV export emits an empty cell instead of "NaN";
  store removal actions no longer materialize absent optional arrays;
  large-array `Math.min/max` spreads replaced with loop helpers; chart PNG
  export reports image-load failures; conditional React hooks in
  `CustomNode`/`CustomSolidNode` hoisted above the ghost early-return;
  connect-tool canvas rebuilds reuse one topology model (was O(N²)); stale
  React Flow callbacks no longer turn single selections into bulk selections;
  newly authored local components connect and embed immediately; and formula
  options open reliably from literal visual fields.
- **Solver worker hardening** — exfiltration-capable globals (`fetch`,
  `XMLHttpRequest`, `WebSocket`, `indexedDB`, `caches`, …) are stripped
  from the worker scope before any solve, as defense in depth around
  user-authored component code; the dead in-band cancel protocol was
  removed (cancel is terminate+respawn).
- **CI/config** — the scheduled/main job now runs the slow scientific
  suite (`RUN_SLOW=1`) and the full Playwright e2e suite (previously never
  run anywhere); `react-hooks/rules-of-hooks` is a lint error;
  `scripts/**` is typechecked; deploy credentials are scoped to the deploy
  job; stale example counts corrected; and the repository lint baseline is
  clean with zero warnings. Full scientific and four-way-sharded e2e jobs now
  gate pull requests, with Playwright diagnostics retained as artifacts.

### Changed

- **Solver hot paths** — nodal incidence and convection tables replace
  repeated whole-network scans; static predicates, residual seeds, and dual
  workspaces are reused; and accepted-step state restoration refills existing
  containers. These changes preserve accumulation order while reducing
  residual and Jacobian overhead on large networks.
- **Named-fluid settings** — every named continuum now has the same model,
  preset, CoolProp picker, and editable numeric-parameter controls as the
  default fluid, with unique accessible labels for repeated fields.
- **LOX/RP-1 thruster example** — the nozzle and regenerative jacket use a
  42-station table-driven grid, and the supersonic exhaust boundary is set to
  the matched-expansion pressure. Validation figures and the central-scheme
  admissibility findings were regenerated for the refined grid.
- **Example library** — dropped the standalone regenerative-cooling-channel
  and choked-CD-nozzle examples. Regenerative cooling and the choked nozzle
  now live only in the LOX/RP-1 thruster (combustor), which already couples
  both to a CEA reacting junction. Twelve shipped examples remain.
  Benchmark names no longer lead with GFSSP or SINDA/FLUINT; the citation
  is on the canvas note (e.g. "Reference: GFSSP Figure 10").
- **Real-fluid performance report** — re-measured on the current solver
  (limited-upwind faces, real-fluid transonic `[P, ṁ, h]`). Analytic Jacobian
  still dominates CoolProp cost; the report now measures and documents the
  implemented bounded fused value caches. Regenerable via
  `npx tsx scripts/real-fluid-performance.ts`.

## [0.1.0] - 2026-08-20

Initial public release of OpenFLUME (Open FLUid Model Environment).

### Added

- **Browser-first simulation** — a local-first finite-volume thermo-fluid
  network application and TypeScript solver library. Models solve in a web
  worker; no cloud service is required. An optional local companion server can
  serve the built app and discover local component files.
- **Steady and transient solvers** — coupled Newton–Raphson steady analysis and
  backward-Euler transient analysis with fixed or adaptive stepping, hybrid
  automatic/finite-difference Jacobians, scaling, line search and trust-region
  globalization, real-fluid PTC regularization, fluid inertia, trapped-gas
  cushions, schedules, event alignment, cancellation, and residual-based
  convergence reporting.
- **Fluid and energy models** — incompressible and thermally expandable
  liquids, ideal gases, and 124 CoolProp HEOS real fluids with two-phase
  properties. The enthalpy-primary `[P, ṁ, h]` system supports kinetic energy
  with every EOS; named fluid continua with different EOS classes can coexist
  and exchange heat through solids.
- **Compressible duct flow** — optional quasi-1-D momentum-flux and
  stagnation-enthalpy transport for Fanno friction, Rayleigh heating,
  converging-diverging nozzles, choking, and seeded supersonic expansion.
- **Flow components** — pipe, incompressible and compressible orifices,
  resistance, scheduled valve, static and dynamic check valves, relief valve,
  pump, bend, area change, cavitating venturi, flow source, pressure regulator,
  heated pipe, pressure-drop table, Reynolds-dependent resistance, and trusted
  user components. The dynamic check valve includes accepted-step
  spring-mass-damper poppet dynamics in transient runs; steady runs hold its
  configured initial position.
- **Conjugate heat transfer** — solid and ambient nodes coupled by conduction,
  convection, and radiation. Convection supports specified/custom
  coefficients, Dittus–Boelter, Miropolskii, Darr–Hartwig, and TT-WF models.
  Solid specific heat and conductivity support constants, sourced materials,
  temperature tables, temperature equations, and transient time tables.
  Opt-in fluid-front transport can gate TT-WF dry-side heat release.
- **Material catalog** — sourced, range-aware properties for OFHC copper,
  GRCop-84, Aluminum 6061-T6, stainless steels 304 and 316, Inconel 718, PTFE,
  and anisotropic G-10 CR, with documented interpolation, clamping, provenance,
  and regression coverage.
- **Species and controls** — optional transient ideal-gas species advection and
  node-local stiff Arrhenius chemistry, plus safe expressions, lifecycle
  registers, stop/logic rules, and transient PID controllers.
- **Visual model editor** — drag-and-drop P&ID canvas, click or drag
  connections, component-specific property panels, undo/redo, multi-selection,
  model tables, physical-coordinate and 3-D views, free-form notes, automatic
  orientation, and subnetwork groups with tabs and ghost ports.
- **Formula-bound parameters** — selected geometry, component, and conductor
  fields can reference other model geometry through a safe static expression
  language, with dependency validation, unit-aware previews, and lossless text
  round trips.
- **Units and visualization** — SI, metric-engineering, and US-customary
  display presets (including Rankine), engineering formatting, time scrubbing,
  and shared canvas/channel coloring for all reported node, branch, and
  conductor quantities, including vapor quality.
- **Analysis workspace** — channel presets and custom plots, transient charts,
  result tables, run details and history, run comparison, solver convergence
  diaries, partial canceled trajectories, and provenance-bearing CSV, JSON,
  and text exports.
- **Derived results** — enthalpy, internal energy, entropy, viscosity, specific
  heat, thermal conductivity, speed of sound, velocity, pressure drop,
  Reynolds and Mach numbers, volumetric flow, mass flux, dynamic pressure, heat
  flux, and heat-transfer coefficient where supported by the model.
- **Parameter exploration** — session-only linear sweeps of supported scalar
  fields, sequential worker execution, cancellation/rerun, variant comparison,
  provenance CSV export, stale-model detection, and promotion into Analysis
  history without mutating the source model.
- **Persistence and source editing** — lossless `.fn` text projection, Model
  Text editor, save/load, browser autosave, model provenance hashes, and canvas
  notes that do not invalidate numerical results.
- **Examples** — 13 shipped networks covering inspection, applications,
  published benchmarks, and extensibility, including tank blowdown, a
  single-phase cryogenic line-cooldown surrogate, conjugate heat transfer,
  mixed-fluid regenerative cooling, and a choked rocket chamber/nozzle.
- **Documentation and verification** — a complete user manual, architecture
  and extensibility references, worked examples, material/property references,
  and reproducible validation reports for incompressible hydraulics,
  compressible flow, thermal networks, tank transients, and rigid-column fluid
  transients. Automated coverage includes fast/full/slow Vitest tiers and
  Playwright end-to-end tests.
- **Validation and diagnostics** — pre-solve structural, physical, expression,
  and property validation with field-specific errors, plus issues and
  convergence evidence surfaced in the interface.

### Known limitations

- Compressible duct flow does not capture shocks, acoustic waves, or
  Rankine–Hugoniot jumps. Supersonic nozzle solutions require appropriate
  initialization, and thrust is not calculated.
- Fully coupled near-sonic kinetic-energy analysis is steady-oriented;
  transients use a segregated stagnation-enthalpy update and are not intended
  to track moving choking fronts.
- Real-fluid two-phase flow uses a homogeneous-equilibrium model; separated
  flow effects and general cavitation inception are not modeled, and difficult
  saturation-dome states can exhibit documented convergence limits.
- Fluid inertia is a lumped rigid-column model, not distributed water-hammer
  or method-of-characteristics wave propagation.
- Unlike fluid continua cannot mix at a junction and may couple only through
  solid walls.
- Reacting species transport is transient-only, and PID controllers do not
  provide anti-windup.
- User components execute trusted JavaScript and are not a security sandbox.
- The shipped cryogenic cooldown example is a qualitative single-phase
  surrogate, not a prediction of absolute two-phase chilldown time.
- The text projection (`.fn`) stores raw SI numbers only (property panels and
  results honor the display-unit preferences).
- Parameter sweeps and convergence diaries are session-only (not persisted).

[Unreleased]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.5.3...HEAD
[0.5.3]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.5.2...v0.5.3
[0.5.2]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.2...v0.3.0
[0.2.2]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/OpenFLUME/OpenFLUME/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/OpenFLUME/OpenFLUME/releases/tag/v0.1.0
