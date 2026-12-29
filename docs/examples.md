---
title: Examples gallery
description: The 31 models that ship with OpenFLUME, grouped as in the Examples menu, each with what it shows and a link that opens it running in the browser.
---

# Examples gallery

OpenFLUME ships with thirty-one example models, in the toolbar's **Examples**
menu under the six groups used below. Each is one `.fn` file in
[`examples/`](https://github.com/OpenFLUME/OpenFLUME/tree/main/examples),
indexed by `examples/index.json`. User manual §7 describes each in more
detail.

Each **Open in browser** link loads a fresh copy of the example into the app at
`https://openflume.github.io/OpenFLUME/`. Loading an example closes the model
you have open, so **Save** your work first. Nothing is uploaded; the
model runs in your browser when you click **Run**. The same models open in the
desktop editor (`cargo run -p openflume-app --release -- --example SLUG`), solve
from a shell (`openflume solve example:SLUG`) and load in Python
(`openflume.example("SLUG")`).

Every example is an ordinary model. To start your own, open the nearest
example and edit it.

## Verify-by-inspection

### Sanity: orifice hand-calc

_Steady · incompressible water_

Water flows from a 200 kPa boundary to a 100 kPa boundary through a single
orifice (area 1×10⁻⁴ m², Cd = 0.6). The canvas note gives the hand answer,
`Cd A sqrt(2 ρ ΔP) ≈ 0.849 kg/s`, and the solved flow should match it within
0.5 %. It is the smallest model that exercises the whole chain: loading,
validation, Newton solve, and reported result.

Shows: a first run after installing or updating, and checking a
solver result against a closed form.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=sanity-orifice-hand-calc)

## Propulsion

### CubeSat cold-gas thruster

_Transient · ideal-gas nitrogen · nozzle_

A 0.5 L nitrogen tank at 20 bar feeds a 0.3 mm-throat nozzle through a 5 bar
regulator and a valve. The thrust holds at 61 mN while the regulator controls,
then decays with the tank pressure after about 80 s. Plot **Nozzle thrust**
and **Specific impulse** on the nozzle branch.

Shows: the `nozzle` component, thrust and specific impulse, and a
regulated blowdown.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=cubesat-cold-gas-thruster)

### N2O self-pressurizing feed

_Transient · real-fluid N₂O · two-phase injector_

A 5 L run tank of saturated nitrous oxide drains through a feed line and a
Dyer two-phase injector into a chamber at 20 bar. The feed line draws
saturated liquid from the bottom of the tank. The injector flow falls from
0.35 kg/s to 0.32 kg/s as the run-tank pressure drops from 47 bar to 41 bar.

Shows: the `injector` component, a lumped two-phase run tank with a liquid
`draw`, and mass flow against tank pressure.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=n2o-self-pressurizing-feed)

### N2O self-pressurizing feed (two-zone tank)

_Transient · real-fluid N₂O · two-zone tank · gas ingestion_

The same feed with the run tank as a two-zone tank: a liquid zone and an
ullage zone at one pressure. Both zones stay saturated, so no heat crosses the
liquid surface at any coefficient. The
feed line leaves the tank bottom and sees the liquid head. At 10.4 s the
liquid reaches the 2 % fill limit, the feed line ingests ullage gas, and the
tank blows down to the chamber pressure by 14 s.

Shows: the `tanks` record, fill fraction and gas ingestion against the
injector flow, and the tank row of the command-line summary.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=n2o-self-pressurizing-feed-two-zone-tank)

### N2O helium-pressurized feed (two-zone tank)

_Transient · real-fluid N₂O, helium · two-zone tank · non-condensable gas_

The same feed from a run tank topped up with helium to 60 bar. The ullage is
a `realMixture` of helium and N₂O vapor, and the vapor diffuses through the
helium to the liquid surface. The liquid starts subcooled under the helium.
The expanding ullage rains out N₂O, and from 0.9 s the liquid flashes. At
8 s the ullage is at 32.1 bar and the injector flow 0.27 kg/s. Natural
convection sets both surface coefficients. ρD₁₂ is a Chapman–Enskog estimate
and the film thickness follows from the vapor-side coefficient at the start
(user manual §7.31).

Shows: a gas in the ullage, the `naturalConvection` surface law,
`interface.massTransfer`, and the surface vapor pressure against the ullage
pressure.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=n2o-helium-pressurized-feed-two-zone-tank)

### Electric pump feed (speed ramp)

_Transient · incompressible water · pump speed_

A logic rule ramps an electric feed pump from 3000 rpm to 30 000 rpm over one
second, and a register controller writes the speed to the pump. The affinity
laws scale the curve, and the injector flow rises from 0.19 kg/s to 0.82 kg/s.

Shows: pump `ratedSpeed` and `speed`, and the `pumpSpeed` controller
output.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=electric-pump-feed-speed-ramp)

### Piston tank blowdown

_Transient · ideal-gas pressurant · incompressible water · piston interface_

Nitrogen at 30 bar fills a 1 L ullage behind a free piston (80 mm bore,
0.3 kg, 20 N seal friction). The piston pushes 2 L of water through a run
valve, a feed line and an injector, with no regulator. The run valve opens at
0.2 s. The ullage expands adiabatically, so the delivered pressure falls from
30 bar to 6.6 bar and the gas cools to 190 K. At 16.6 s the piston bottoms out
on its stop with 50 mL of propellant left, and the flow stops.

Shows: piston position and velocity as result channels, blowdown pressure
against the swept volume, and a piston reaching its hard stop.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=piston-tank-blowdown)

### Cold-gas turbopump startup

_Transient · ideal-gas nitrogen · incompressible water · shaft · turbine · pump_

Regulated nitrogen at 20 bar drives an impulse turbine on one shaft with a
water pump that feeds a 2 m line and an injector, as on a cold-flow test
stand. The start valve opens over 0.1 s, the turbine nozzle chokes at
82 g/s, and its stall torque spins the rotor up from rest against the pump
load and bearing friction. The turbine torque falls with the blade-to-spouting
velocity ratio while the pump torque grows with speed squared, so the shaft
settles at 34 250 rpm with 7.3 kW on the shaft, 41.7 bar at the pump
discharge and 0.93 kg/s through the injector. The steady solve of the same
model finds that speed directly. The turbine and pump figures are
parametric, not a particular machine.

Shows: a `shafts` entry linking a `turbine` and a `pump`, shaft speed as a
result channel, and the startup transient against the steady power balance.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=cold-gas-turbopump-startup)

### Single-spool gas turbine (NASA T-MATS maps)

_Steady · thermally perfect air and Jet-A products · fuel–air burner · compressor and turbine maps · shaft · nozzle_

A single-spool turbojet at sea-level static conditions with the inputs of the
NASA T-MATS `GasTurbine_SS` example: its compressor and turbine maps and
scalers, 3.0 lbm/s of fuel at 18 400 BTU/lbm, 5 % burner and 1 % duct losses
and a 110.87 in² nozzle throat. The gas is thermally perfect, air before the
burner and Jet-A products after it, and the burner junction adds the fuel's
mass and heating value. The steady solve balances the spool at 10 033 rpm,
45.6 kg/s of air, compressor pressure ratio 20.1, turbine inlet 1716 K and
47.6 kN of thrust. Every station agrees with the NPSS turbojet of
NASA/TM-2014-218410, Table 4, within 0.9 % (user manual §7.27).

Shows: the `thermallyPerfectGas` fluid, a `fuelAir` burner junction, β-line
compressor and turbine maps with their published scalers, surge margin, and a
steady shaft power balance.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=single-spool-gas-turbine-nasa-t-mats-maps)

### LOX/RP-1 thruster (combustor)

_Steady · reacting junction · compressible nozzle · conjugate heat transfer_

LOX and RP-1 injectors discharge into a reacting junction whose hot-gas state
comes from a NASA CEA chemical-equilibrium lookup with an enthalpy efficiency
of 0.9409. The gas then expands through a choked converging–diverging nozzle
with **Momentum flux** and **Kinetic energy** on. The RP-1 cools the nozzle
through a regenerative jacket with a three-layer copper wall at every station.
The exhaust boundary is set to the matched-expansion pressure: a boundary node
imposes a static pressure, and any other value would back-propagate into the
last station.

Shows: CEA-coupled combustion, quasi-1-D choked nozzle flow, mixed
equations of state in one model, and regenerative cooling. Details are in
[Combustion](./combustion.md) and the
[combustion validation report](./validation/combustion-report.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-combustor)

### LOX/RP-1 thruster (transient startup)

_Transient · reacting junction · compressible nozzle_

The same thruster, run as a startup. Both propellant tanks ramp from 100 psi
to 1000 psi over the first second and then hold for a second. The chamber's
energy closure is quasi-steady, but its mass balance has a real storage term,
so chamber pressure follows the feed ramp with a lag of about 0.3 ms. The
exhaust boundary is fixed at 30 kPa, below the natural exit pressure, which
keeps the nozzle profile monotone across the whole ramp.

Shows: a transient reacting junction, pressure schedules on
boundary nodes, and node volumes on a discretized nozzle.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=lox-rp-1-thruster-transient-startup)

### MESSENGER dual-mode propulsion (Mercury orbit insertion)

_Transient · real-fluid helium · hydrazine and N₂O₄ · regulators · diaphragm interfaces_

A model based on the MESSENGER spacecraft's propulsion system (Wiley, Dommer
and Mosher, AIAA 2003-5078; schematic in Sutton and Biblarz, _Rocket
Propulsion Elements_, 9th ed., Fig. 6-7). A 67 L helium tank feeds a fuel and
an oxidizer regulator. Two hydrazine tanks and one N₂O₄ tank feed the 680 N
LVA bipropellant engine, and the fuel manifold also feeds the sixteen
monopropellant thrusters. The run is the Mercury orbit insertion burn from
ignition to the end of the trim, starting from the published pre-burn
pressures with both regulators locked up. FT1 and FT2 swap every 20 s, and
after 220 s their pressures swing between 273.6 and 278.4 psi, against 274 to
278 psi in flight. The helium tank wall, built from the published masses of its
titanium liner and carbon fiber, is tied to the gas at the isothermal-wall
limit. Each regulator's capacity is the vendor's generic 1.36 g/s rating for
its 300 psi-class helium regulators at the 400 psig minimum inlet; the
capacity of the flight part is not published. Both regulators hold their set
points to cutoff, as in flight, and they still hold without the wall, where
the adiabatic bottle ends the burn at 702 psia. Unpublished flow areas are
sized to reproduce published operating points (user manual §7.28 lists each
one). It is not a flight reproduction.

Shows: `regulator` lockup and regulation on a real-fluid pressurant,
`checkValve` branches, `diaphragm`
interfaces between helium and two liquids, scheduled latch valves, a wall
heat capacity bound on a pressurant tank, and pressurant budgeting.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=messenger-dual-mode-propulsion-mercury-orbit-insertion)

## Thermal control

### Spacecraft radiator panel (ammonia loop heat pipe)

_Steady · real-fluid ammonia · two-phase · conjugate heat transfer_

A wicked evaporator boils ammonia with 350 W of avionics heat. The vapor
travels 1.5 m to a flat radiator panel and condenses, and the liquid returns to
the compensation chamber. There is no mechanical pump: the wick is modeled as a
flow source that passes the liquid the heat can boil (0.32 g/s), and the loop
needs only about 68 Pa. The canvas note gives the expected results: vapor
quality 0.98 in the vapor line, a condenser that stays at about 306 K, and
about 6 K of subcooling in the last strip. The temperature drops occur in the
hardware, not the fluid.

Shows: real-fluid two-phase flow, radiation to space, a
two-dimensional conduction network in a face sheet, and the 3-D view (the panel
lies in the x–y plane).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=spacecraft-radiator-panel-ammonia-loop-heat-pipe)

### Heated pipe with radiating wall (conjugate HT)

_Steady · incompressible water · conjugate heat transfer_

Water flows through two pipe sections and an outlet orifice. Each section is
wrapped by a wall node heated at 5000 W. Heat moves into the water by
convection, along the wall by conduction, and out to 300 K surroundings by
radiation. The convection areas are formulas tied to the pipes' surface area.

Shows: solid and ambient nodes with all three conductor kinds in
the smallest model that uses them together, and closing a solid–fluid energy
balance. Used in [Lab 3](./teach/lab-3-conduction.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=heated-pipe-with-radiating-wall-conjugate-ht)

### Heat-pipe cold plate

_Steady · conjugate heat transfer · `heatPipe` conductor_

A 60 W processor on a copper cold plate. Two horizontal 6 mm water heat pipes
with sintered copper wicks carry the heat to a fan-cooled fin stack. The pipes
move the full 60 W across 0.49 K. The capillary limit governs at 67.2 W, a
margin of 0.108, and the die runs at 36.5 °C. Tilt the pipes 20° with the
evaporator up, or raise the die to 80 W, and the capillary limit caps the heat
rate.

Shows: a heat pipe's five transport limits, which one governs, and the margin
left.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=heat-pipe-cold-plate)

### Thermoelectric detector cooler

_Transient · conjugate heat transfer · `thermoelectric` conductor_

A detector stage with a 2 W load sits on a Peltier module rated like the
TEC1-12706, which rejects heat into a water-cooled base. The drive current
ramps from 0 to the rated 6.1 A over 20 minutes. The stage is coldest,
−34.3 °C, near 5.6 A. Above that current Joule heat wins and the stage warms.
The COP falls from 4.2 at low current to 0.06 at the coldest point.

Shows: a current sweep through a Peltier module, with heat pumped, heat
rejected, electrical power and COP as result channels.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=thermoelectric-detector-cooler)

### Phase-change battery buffer

_Transient · conjugate heat transfer · phase-change solid · logic and controllers_

Two identical battery packs carry the same pulsed load: 300 W for 2 minutes
in every 10, 40 W between. A logic rule writes the load and two controllers
apply it. One pack carries 0.3 kg of n-eicosane wax. The wax melts in each
pulse and refreezes between pulses, its melt fraction cycling from 0.61 to
0.87. That pack peaks at 37.3 °C, against 39.8 °C for the pack without wax.

Shows: a phase-change node buffering a duty cycle, and its melt fraction.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=phase-change-battery-buffer)

## Cryogenics

### LN2-cooled gas precooler

_Steady · real-fluid nitrogen · boiling stream_

Warm nitrogen gas at 1 MPa is cooled to about 107 K by liquid nitrogen boiling
at 250 kPa in a counterflow precooler. The boiling stream has no finite
specific heat, so the exchanger runs in segmented mode: 40 equal-duty zones,
each with its own real-fluid temperatures. The duty is about 10.8 kW and the
boil-off leaves superheated at about 224 K. One zone under-predicts the duty by
9 %.

Shows: the segmented heat-exchanger mode for a phase-changing cryogen and the
temperature-cross warning.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=ln2-cooled-gas-precooler)

### LH2 tank no-vent fill

_Transient · real-fluid parahydrogen · conjugate heat transfer · logic and controllers_

Reproduces SINDA/FLUINT Sample Problem F (TVS): a no-vent fill of a half-full,
saturated liquid-hydrogen tank from a 60 psia source. Registers, logic rules
and controllers stand in for FLUINT's twinned tanks and moveable ties, with
real-fluid properties read back from the solver. At 15
minutes the note reports fill 73.3 % (deck 73.9 %) and pressure 59.52 psia
(59.72). The vapor-cooled shield and internal heat exchanger are thermal mass
only, without flow paths. Read the note on the example's canvas before you use
it as a template.

Shows: how far registers, logic, and controllers can stretch to
stand in for features the schema lacks, and how to document which parts are
emulated.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=lh2-tank-no-vent-fill)

### LH2 tank no-vent fill (two-zone tank)

_Transient · real-fluid parahydrogen · two-zone tank · wall bands · conjugate heat transfer_

Sample Problem F with a native two-zone tank in place of the logic
emulation, at the emulation's coefficients. Nine wall bands follow the
level, and each dry band below saturation carries a condensing film. At 15
minutes: fill 72.6 % (deck 73.9 %), pressure 59.40 psia (59.72), vapor
48.4 R (47.4), liquid 38.8 R (38.1). The vapor temperature is 2.1 % above
the deck.

Shows: wall bands with wetted fractions, wall condensation, and a tank
model with no registers or logic.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=lh2-tank-no-vent-fill-two-zone-tank)

### Extension: Cryo tank vent control (transient)

_Transient · real-fluid nitrogen · logic and controllers_

A cold nitrogen tank receives 400 W of heat. The vent opens when tank pressure
gets too high and closes once it has dropped far enough; the band is 5 psi
wide around about 3.2 bar. Logic rules set a `ventOpen` register, a controller
drives the valve fully open or closed, and other registers count vent events
and track the peak pressure.

Shows: registers, declarative logic rules, hysteresis, and a
register-following controller, with no component code. The contract is in
[User code](./usercode.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=extension-cryo-tank-vent-control-transient)

## Fluid systems

### Three-pipe junction

_Steady · incompressible water_

Water enters at 300 kPa through one pipe and splits into two pipes that
discharge to outlets at 200 kPa and 150 kPa, so the split is uneven. The
canvas note asks you to check that the two outlet flows sum to the inlet flow.
The two downstream pipes take their roughness from the first pipe through a
formula binding.

Shows: Darcy–Weisbach pipes with the Swamee–Jain friction factor,
junction continuity, and how a diameter change moves the split. Used in
[Lab 1](./teach/lab-1-pipe-networks.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=three-pipe-junction)

### Tank blowdown

_Transient · ideal-gas air_

A 0.1 m³ tank of air starts at 500 kPa and 300 K and vents through an orifice
to 101 kPa outside air. Over the 5 s run (fixed 0.01 s step), tank pressure
falls and the gas cools well below 300 K, because the tank stores internal
energy while the outflow carries enthalpy.

Shows: transient storage in a tank node, a choked gas orifice, and
adiabatic expansion cooling. See the
[tank blowdown tutorial](./guides/tank-blowdown.md) and
[Lab 2](./teach/lab-2-tank-blowdown.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=tank-blowdown)

### Water distribution network

_Steady · incompressible water_

A pump pushes water through a main header into three parallel legs, each with
a valve that can be part open (positions 0.5, 0.8, and 1.0). One leg rises 3 m
and one falls 3 m, and the two return lines discharge at different elevations
and pressures. Change the valve settings to move flow between paths. Several
pipes and valves are formula-bound to Leg 1, so editing it updates the others.

Shows: a pump operating point on a piecewise-linear curve,
elevation sign conventions, valve throttling, and pressure along a flow path.
Used in [Lab 1](./teach/lab-1-pipe-networks.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=water-distribution-network)

### Glycol coolant loop

_Steady · 40 % propylene glycol–water (`incompCoolant`, CoolProp INCOMP::MPG)_

A pump circulates a glycol–water coolant through a cold plate carrying a 5 kW
electronics load and a radiator rejecting it to a 290 K sink, with an
expansion tank 0.5 m above the pump suction setting the loop pressure. The
coolant's density, specific heat and viscosity come from the CoolProp
incompressible-liquid fits, so they vary with temperature. The loop settles
at about 0.54 kg/s and the coolant warms about 2.5 K across the cold plate.

Shows: a pumped single-phase coolant loop on a library coolant, and
checking it by hand: Q = ṁ·cp·ΔT, the radiator's ε-NTU duty, and
Darcy–Weisbach ΔP with the fitted viscosity.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=glycol-coolant-loop)

### Coolant distribution unit (plate heat exchanger)

_Steady · 30 % propylene glycol–water and facility water_

A coolant distribution unit for a lab rack or a data-center row. A pump
circulates glycol–water through rack cold plates carrying 20 kW and back
through a brazed-plate heat exchanger, where facility water at 18 °C takes the
heat away. The exchanger is one `heatExchanger` element: the glycol branch
holds UA and the arrangement, and names the water-side branch as its other
stream. The glycol leaves the rack at 26.5 °C and returns at 22.9 °C; the
exchanger runs at ε = 0.43 with a 4.9 K approach.

Shows: a two-loop thermal system with two fluids coupled through a heat
exchanger, a pump curve and a balancing valve.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=coolant-distribution-unit-plate-heat-exchanger)

### Water hammer accumulator

_Transient · incompressible water · wall compliance · diaphragm interface · variants_

A 50 m steel line (DN25) carries water at 1.0 m/s from a 20 bar supply to a
valve that closes in 20 ms at t = 0.1 s. Each of the ten line nodes has a wall
compliance from the bulk modulus of water and the elastic pipe wall, which
sets the wave speed to 1430 m/s. A nitrogen-charged diaphragm accumulator
sits at the valve inlet. The valve inlet peaks at 23.2 bar and the gas volume
falls from 0.70 L to 0.62 L. The **No accumulator** variant removes the
accumulator: the Joukowsky surge ρ·a·Δv = 14.3 bar lifts the valve inlet to
34.2 bar.

Shows: a surge transient with and without a gas-charged accumulator, and a
diaphragm that trades volume between a liquid node and a gas node.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=water-hammer-accumulator)

### Capillary circuit (stop + trigger valve)

_Transient · incompressible water · capillary channels_

A water sample wicks from the inlet into two microchannels with no pump. Short
path A ends in a stop valve at the junction and waits there. When the longer
delay path B arrives, its liquid meets A's meniscus and releases the valve (a
trigger valve). The stream then wicks into a capillary pump while air leaves
through the vent. To see the sequence, click **Add** in the results dock and add the
**Liquid fill** of each channel.

Shows: capillary-driven filling, stop and trigger valves, and event
timing in microfluidic circuits. See the
[microfluidics validation report](./validation/microfluidics-report.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=capillary-circuit-stop-plus-trigger-valve)

## Benchmarks

### Water-water counterflow heat exchanger

_Steady · incompressible water · conjugate heat transfer_

Reproduces Example 5 of NASA's GFSSP manual. Hot water flows left to right and
cold water right to left, exchanging heat through a wall split into 12
segments. After **Run**, the outlet temperatures should be within 0.44 K (hot)
and 0.19 K (cold) of the published values.

Shows: a code-to-code conjugate heat-transfer benchmark and the
effect of segment count on heat-exchanger accuracy. Case 5 of the
[thermal network validation report](./validation/thermal-network-report.md)
studies the segmentation error.

[Open in browser](https://openflume.github.io/OpenFLUME/#example=water-water-counterflow-heat-exchanger)

### Entrapped-air line

_Transient · incompressible water with a trapped-gas cushion_

Reproduces GFSSP Figure 10 (Lee and Martin). Water fills a long pipe with
trapped air at the far end. Each pipe segment has fluid inertia, so the flow
cannot change instantly. The valve opens at about 0.15 s, and the pressure at
node 12 then rises and falls as the air cushion compresses and rebounds.

Shows: lumped fluid inertia and the polytropic gas cushion working
together. This is bulk surge; OpenFLUME does not model acoustic wave
propagation. See the
[fluid transient validation report](./validation/fluid-transient-report.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=entrapped-air-line)

### Cryogenic line cooldown

_Transient · real-fluid hydrogen · two-phase · conjugate heat transfer_

The SINDA/FLUINT validation case from NBS Report 9264, Figure 2. Saturated
liquid hydrogen enters a warm copper transfer line and chills the wall station
by station. Run it and watch the quench front move down the line.

Shows: real-fluid two-phase (HEM) flow, film-boiling heat transfer,
temperature-dependent copper properties, and why axial discretization matters
for a moving front. See the [cryogenic chilldown guide](./guides/cryogenic-chilldown.md).

[Open in browser](https://openflume.github.io/OpenFLUME/#example=cryogenic-line-cooldown)

## Limits

The examples stay inside what OpenFLUME models. It has no shock capture and
no acoustic or water-hammer wave propagation; fluid inertia is lumped per
branch. Cavitation is modeled only at the venturi closure, turbomachinery only
as lumped maps on a shaft, and two-phase flow only as homogeneous equilibrium (HEM).
Unlike fluids mix only in reacting junctions. A steady closed ideal-gas
loop needs a pressure anchor. The full list
is in user manual §1.7.
