---
title: "Tutorial: build a propellant feed line"
description: Build a pressurized LOX feed line from scratch (tank, line, valve, injector, chamber) with CoolProp oxygen, run it steady, and interpret the results.
---

# Tutorial: build a propellant feed line

You build a pressure-fed liquid-oxygen line on an empty canvas: tank, feed
line, main valve, and an injector orifice discharging against chamber
pressure. Then you run it steady with CoolProp oxygen, check it by hand and
see where the pressure goes. Run the two cases in
[Getting started](getting-started.md) first. The reference material is in
manual §1.2 (network definitions), §3 (data structure) and §6 (the editor).

## Concepts you need

OpenFLUME represents a system as a directed graph (manual §1.2):

- Nodes are control volumes holding pressure, temperature and density. Mass
  and energy are conserved there. An internal node has unknown P and T that
  the solver finds. A boundary node has P and T imposed and acts as an
  infinite reservoir. Every network needs at least one boundary node, because
  it fixes the pressure level of the whole system.
- Branches connect two nodes and carry one unknown, the mass flow. The
  component sets the momentum relation ΔP(ṁ): pipe friction, valve, orifice,
  pump curve and so on.
- Each branch is drawn `from` → `to`. Positive ṁ flows in that direction;
  negative ṁ runs backward. ΔP ≡ P_from − P_to (manual §1.4).

Spatial resolution is up to you. One pipe branch has one flow rate and no
interior profile. To resolve a gradient along a line, split it into segments
(manual §3.13, **Split…**). A single-phase liquid feed line does not need that.

In steady mode an internal node's volume is ignored, and its P and T are only
the starting guess. A transient run needs a positive volume on every internal
node (manual §3.2).

## The system

```
LOX tank ──pipe──▶ valve inlet ──valve──▶ injector manifold ──orifice──▶ chamber
(boundary)        (internal)              (internal)                    (boundary)
 2.0 MPa, 90 K                                                           1.0 MPa
```

| Element                  | Kind          | Parameters (SI)                                   |
| ------------------------ | ------------- | ------------------------------------------------- |
| `tank`: LOX tank         | boundary node | P = 2 000 000 Pa, T = 90 K                        |
| `n1`: Valve inlet        | internal node | initial guess P = 1 900 000 Pa, T = 90 K          |
| `n2`: Injector manifold  | internal node | initial guess P = 1 800 000 Pa, T = 90 K          |
| `chamber`                | boundary node | P = 1 000 000 Pa, T = 90 K                        |
| `line`: Feed line        | `pipe`        | length 3 m, diameter 0.02 m, roughness 1.5×10⁻⁶ m |
| `valve`: Main valve      | `valve`       | area 3×10⁻⁴ m², Cd = 0.9, position 1              |
| `inj`: Injector          | `orifice`     | area 3×10⁻⁵ m², Cd = 0.7                          |

The numbers are illustrative and describe no particular engine.

The chamber is a boundary node because it is a fixed back-pressure. Its 90 K
temperature is used only if flow reverses into the line. Liquid oxygen cannot
mix into a hot-gas node: unlike fluids mix only in a CEA reacting junction.
For combustion, see the **LOX/RP-1 thruster** examples and
[Combustion](../combustion.md).

## Step 1: start a new model and choose the fluid

1. Click **New** and type a name into the network-name field, such as
   `LOX feed line`.
2. Click **Units: …** in the status bar and pick **SI**, so the values you
   type match the table above. Any preset works; the stored model is always SI
   (manual §1.3).
3. Open the **Setup** tab.
   - **Solver**: leave **Mode** at **Steady** with the defaults (tolerance
     1×10⁻⁶, 200 iterations, relaxation 0.9).
   - **Fluids**: in the default fluid's card, set the model to **Real fluid
     (CoolProp)**, then search the catalog for **Oxygen**, one of the
     favorites at the top of the list.

The [fluid catalog](../fluid-catalogue.md) lists 124 CoolProp HEOS fluids.
`Oxygen`, `Nitrogen`, `Hydrogen`, `ParaHydrogen`, `Methane` and `Helium` are
among the nine favorites. CoolProp has no RP-1 equation of state, so RP-1 is
not in the catalog. For a hydrocarbon fuel line, use an incompressible fluid
with your own ρ, μ and cp, or a catalog hydrocarbon as a surrogate if you can
justify it. For a first water model, use **Incompressible** with the
**Water** preset.

## Step 2: place the nodes

From the **Parts** panel on the left, under **Nodes**:

1. Drag **Boundary** onto the canvas, or click it and then click the canvas.
   The new node is selected. In the inspector set **Label** `LOX tank`,
   **Pressure** `2000000` and **Temperature** `90`.
2. Add two **Volume node**s, `Valve inlet` and `Injector manifold`, with
   pressure guesses `1900000` and `1800000` and temperature `90`. These only
   seed the Newton iteration, but a sensible guess is the best help for a hard
   real-fluid case (manual §3.2).
3. Add a second **Boundary** node labeled `Chamber`, at `1000000` Pa and
   `90` K.

Drag the nodes into a left-to-right row. Canvas positions do not affect the
solution.

A real-fluid node's **State variable** can be switched from **Temperature** to
**Vapor quality**. You do not need that here: at 2 MPa and 90 K, oxygen is a
subcooled liquid.

## Step 3: connect the branches

Drag from one of the tank's ports, the small circles that appear around a
node as the pointer nears it, to `Valve inlet`. On release a **Pipe** is
created. The first port drag always makes a pipe; later ones repeat the last
type used. The new branch is selected, with default parameters and a type
chip (**Pipe**) over it. Set **Length** `3`, **Diameter** `0.02` and
**Roughness** `1.5e-6`, and leave **Friction** on
**Correlation (Swamee–Jain)**.

Repeat for the other two branches:

- `Valve inlet` → `Injector manifold`: drag between the ports, click the new
  branch's type chip and pick **Valve**. Set area `3e-4`, Cd `0.9` and
  position `1`; position runs from 0 (closed) to 1 (fully open).
- `Injector manifold` → `Chamber`: the next drag makes a **Valve**, the last
  type used. Change it to **Orifice** with its chip, then set area `3e-5` and
  Cd `0.7`.

Dragging from a port into empty canvas adds a new node and the branch in one
move and the quickest way to draw a line. To make several connections of one
type, click the component in **Parts** (or press **P**, **V** or **O**), then
click a source node and a target node. The tool stays armed for the next
connection (manual §6.4).

The status bar should now read **Ready — Run**. If it names an issue, click
it; the editor selects the element concerned.

### Or load it as text

The same model as a `.fn` file follows. Save it as `lox-feed.fn` and open it
with **Load**, or open **Text view**, replace the contents and click
**Apply**.

```
// Fluid Network config v2
network "LOX feed line" {
settings: {"mode":"steady","tolerance":0.000001,"maxIterations":200,"relaxation":0.9}
fluid: {"model":"realFluid","params":{"fluidName":"Oxygen"}}
node "tank" boundary @ (0, 0) data: {"pressure":2000000,"temperature":90,"label":"LOX tank"}
node "n1" internal @ (200, 0) data: {"pressure":1900000,"temperature":90,"label":"Valve inlet"}
node "n2" internal @ (400, 0) data: {"pressure":1800000,"temperature":90,"label":"Injector manifold"}
node "chamber" boundary @ (600, 0) data: {"pressure":1000000,"temperature":90,"label":"Chamber"}
branch "line": "tank" -> "n1" pipe data: {"label":"Feed line","length":3,"diameter":0.02,"roughness":0.0000015}
branch "valve": "n1" -> "n2" valve data: {"label":"Main valve","area":0.0003,"cd":0.9,"position":1}
branch "inj": "n2" -> "chamber" orifice data: {"label":"Injector","area":0.00003,"cd":0.7}
}
```

The format has one record per line, in SI. Each record's `data` object holds
every field that is not already on the record line (manual Appendix C).

## Step 4: run and check

Click **Run**. A single-phase liquid line converges quickly.

Check it by hand. The injector is far smaller than the line or the valve, so it
should take almost all of the 1 MPa available. The liquid orifice law is
ṁ = Cd·A·√(2ρΔP) (manual §4.3.2; the expansibility factor is ≈ 1
for a liquid). CoolProp gives ρ ≈ 1146 kg/m³ for oxygen at 2 MPa and 90 K. If
the injector took the full 1 MPa:

```
ṁ ≤ 0.7 × 3e-5 × √(2 × 1146 × 1.0e6) ≈ 1.005 kg/s
```

The solved flow comes out slightly below this, because the line and the valve
take a small share of the drop: ṁ ≈ 0.996 kg/s, with an injector ΔP of about
0.98 MPa.

Verify each component the same way:

- Valve: ΔP = ṁ² / (2ρ(Cd·A·p)²) (manual §4.3.6). With Cd·A·p =
  2.7×10⁻⁴ m², that comes to a few kPa.
- Pipe: Darcy–Weisbach with a Swamee–Jain friction factor (manual §4.3.1). At
  about 2.8 m/s in a 20 mm line, the drop is on the order of 10 kPa.
- Mass balance: all three branches carry the same ṁ.

## Step 5: interpret the results

- Click any branch or node. The **Results** section of the inspector lists
  every solved quantity: ṁ, ΔP, velocity, Reynolds and Mach numbers for
  branches; P, T, density, enthalpy and phase for real-fluid nodes.
- To see where the pressure goes, click **Profile** in the results dock under
  the canvas. It plots the node pressures along the main flow path, with each
  station named along the top. This is the hydraulic grade line (manual §6.8).
  Its **Temperature** and **Mass flow** chips plot those along the same path.
- The dock header shows "⚠ N findings" when OpenFLUME has deterministic
  readings to report, such as the component dominating the pressure drop,
  branches running backward or near-sonic flow. Here it points at the
  injector.
- After a run the canvas is colored by pressure. Click **Color by ΔP** in the
  canvas header to color the branches by pressure drop.

## Step 6: change something

- Throttle the valve. Set the valve position to `0.3` and rerun. Flow barely
  changes: the valve's ΔP rises to tens of kPa, still small next to the
  injector's, as expected in an injector-dominated feed system. Sweep the
  position from 0.05 to 1 in the **Sweep** tab (manual §6.9) to see where the
  valve takes control.
- Raise the tank pressure to 3 MPa. Flow rises roughly as √(ΔP_injector).
- On any plot, the **⋯** menu overlays earlier runs under **Compare runs**.
  Simulation variants keep several designs in one file (manual §6.12).
- Make it transient. Set **Mode** to **Transient** in **Setup** → **Solver**,
  give both internal nodes a positive **Volume**, and drive the tank
  **Pressure schedule** or the valve `positionSchedule`. For a fast valve
  closure, lumped fluid inertia on pipes captures bulk surge, but OpenFLUME has
  no acoustic wave propagation, so it cannot predict water-hammer wave timing
  or peak pressure (manual §1.7).

## Same model from Python

The `.fn` file you saved runs unchanged from the
[Python package](../python.md):

```python
import openflume as of

net = of.load("lox-feed.fn")
assert net.validate() == []
res = net.solve()
print(res.converged, res.branch("inj")["mdot"])        # kg/s
print(res.nodes_frame())                              # pandas, if installed

net.branch("valve")["component"]["position"] = 0.3     # edit and re-solve
print(net.solve().branch("inj")["mdot"])
```

## Scope notes for feed systems

- Cavitation is checked only at a `cavitatingVenturi` closure. Valves,
  orifices, pumps and low-pressure liquid nodes are not checked. If you throttle a liquid line
  close to saturation, check local pressure against vapor pressure yourself.
- A pump is a pressure-rise-versus-volumetric-flow curve with one
  efficiency. Its shaft power heats the propellant (user manual §4.3.10),
  with no NPSH or cavitation check.
- Two-phase flow uses the homogeneous equilibrium model (HEM), which matters if
  your line flashes or is still chilling down; see the
  [chilldown tutorial](cryogenic-chilldown.md).
