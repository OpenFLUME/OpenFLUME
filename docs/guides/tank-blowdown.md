---
title: "Tutorial: tank blowdown"
description: Run the Tank blowdown example, read its time histories, check it against the closed-form choked-blowdown solution, then modify and sweep it.
---

# Tutorial: tank blowdown

Using **Tank blowdown**, the smallest shipped transient, you:

1. run it and read the time-history plots;
2. check it against the closed-form solution for adiabatic choked blowdown;
3. change it and find where that closed form stops applying;
4. sweep the orifice size.

**[Open "Tank blowdown" in the app →](https://openflume.github.io/OpenFLUME/#example=tank-blowdown)**

## What it models

A rigid 0.1 m³ tank of air vents to atmosphere through a sharp-edged orifice.
The tank exchanges no heat with its surroundings, so the gas cools as it
expands; that cooling is the main physics in this case.

The network has three elements:

- **Tank**: an _internal_ fluid node whose `volume` turns on the mass and
  internal-energy storage terms, so P and T are integrated in time.
- **Ambient**: a _boundary_ node, an infinite reservoir at fixed P and T.
- **Orifice**: the branch between them. For a gas it applies an expansibility
  factor and chokes when the pressure ratio drops below the critical value
  (manual §4.3.2).

## Parameters

From [`examples/tank-blowdown.fn`](../../examples/tank-blowdown.fn):

| Item    | Field                                | Value                                               |
| ------- | ------------------------------------ | --------------------------------------------------- |
| Solver  | mode                                 | transient, fixed step                               |
|         | dt / endTime                         | 0.01 s / 5.0 s                                      |
|         | tolerance, maxIterations, relaxation | 1×10⁻⁶, 200, 0.9                                    |
| Fluid   | model                                | ideal gas, `air` preset (R = 287 J/(kg·K), γ = 1.4) |
| Tank    | internal node                        | 500 000 Pa, 300 K, volume 0.1 m³                    |
| Ambient | boundary node                        | 101 325 Pa, 300 K                                   |
| Orifice | `orifice`                            | area 1×10⁻⁴ m², Cd = 0.6                            |

The air preset constants come from `IdealGas::air()` in `crates/core/src/fluids/analytic.rs`.
**Text view** (manual §6.10) shows all of these values in one place as `.fn`
text.

## Run it

Click **Run**. The toolbar shows `t = … s / 5 s · dt = 0.01 s` during the run;
at the end the status pill reads **Converged** with the accepted step count
(the manual's screenshot shows 501).

## Read the time histories

The run ends on the **Model** tab with the results dock open under the canvas
(manual §6.8).

1. The **Pressure** view is already plotted: tank pressure falls from 500 kPa
   towards the 101 325 Pa ambient (a boundary reference, labelled on the
   plot when it lies inside the plotted range; here the axis stays on the
   tank's range).
2. Click **Temperature**: tank temperature falls well below 300 K.
3. Click **Mass flow** to see the vent flow decay.

![The Model tab after the tank blowdown transient: the canvas coloured by pressure and the results dock plotting tank pressure versus time](../figures/user-manual/tank-blowdown-results.png)

When reading these plots:

- **The temperature drop is expected.** The node stores internal energy
  (m·cv·T), while the outgoing flow carries enthalpy (cp·T). For an ideal gas
  in adiabatic blowdown this gives T/T₀ = (m/m₀)^(γ−1). A model that held the
  tank at 300 K throughout would have lost the flow-work term (manual §7.3).
- **Ignore the branch flow at t = 0.** That sample is the Newton warm start:
  the **Initial flow guess**, _Auto (0.1 kg/s)_ unless you set one (manual
  §6.5). Read flows from the first step onward.
- Use the arrow keys with the pointer on the chart to step the cursor between
  samples, or drag the cursor line.
- **⋯ → Channels CSV (this view)** writes the view's channels with time in the
  first column, plus provenance (model name, settings summary, config hash).
- Press play (▶) in the dock header, or drag its time slider, to replay the
  run: the diagram's colours and labels and the plot cursor move together.

![The Results tab after the transient run, the maximised dock with the time control, views and plot](../figures/user-manual/tank-blowdown-scrubber.png)

## Check it against the analytic solution

The [transient tank validation report](../validation/tank-transient-report.md)
gives the closed form for adiabatic blowdown through a choked orifice. While
the orifice stays choked:

```
m/m₀ = [1 + ((γ−1)/2) · t/τ]^(−2/(γ−1))
P/P₀ = (m/m₀)^γ
T/T₀ = (m/m₀)^(γ−1)

τ = V / ( Cd·A · √(γ R T₀) · (2/(γ+1))^((γ+1)/(2(γ−1))) )
```

The time constant τ depends on V, Cd·A, T₀ and the gas, but **not** on P₀.
Case 1 of the report uses this example's V = 0.1 m³, Cd = 0.6, A = 10⁻⁴ m², and
T₀ = 300 K and reports **τ = 8.295 s**; it starts from 10 bar instead of 5 bar,
which leaves τ unchanged.

**Choking.** For γ = 1.4 the orifice chokes while P_ambient / P_tank ≤ 0.5283,
that is, while the tank is above 101 325 / 0.5283 ≈ 191.8 kPa. The closed form
reaches that pressure at t ≈ 6.1 s, so it applies to the whole 5 s run.

The closed form with the example's numbers (γ = 1.4, P₀ = 500 kPa,
T₀ = 300 K, τ = 8.295 s) gives these reference values:

| t [s] | P_tank, closed form [kPa] | T_tank, closed form [K] |
| ----- | ------------------------- | ----------------------- |
| 1     | 423.2                     | 286.0                   |
| 2     | 359.6                     | 273.0                   |
| 3     | 306.7                     | 260.9                   |
| 4     | 262.5                     | 249.5                   |
| 5     | 225.4                     | 238.9                   |

Compare these with tank pressure and temperature read from your plots. Expect
the solver to sit slightly **above** the closed-form pressure: backward Euler
evaluates the vent flow at the lower-pressure end-of-step state, so each step
discharges slightly too little mass. The lag is one-sided and shrinks linearly
with dt. In the report's time-step study the maximum pressure-trace deviation
is 1.16 % of P₀ at dt = 0.4 s and 0.15 % at dt = 0.05 s, with an observed convergence order of 0.99–1.00. The
example's dt = 0.01 s is five times finer than the finest step in that study.

For a scripted check, run the same model from Python
([Python package](../python.md)):

```python
import numpy as np
import openflume as of

res = of.example("Tank blowdown").solve()
t = np.asarray(res.times)
P = np.asarray(res.series("tank", "pressure"))

g, R, T0, V, CdA, P0 = 1.4, 287.0, 300.0, 0.1, 0.6e-4, 5e5
tau = V / (CdA * np.sqrt(g * R * T0) * (2 / (g + 1)) ** ((g + 1) / (2 * (g - 1))))
P_exact = P0 * (1 + (g - 1) / 2 * t / tau) ** (-2 * g / (g - 1))

print(f"tau = {tau:.3f} s")
print(f"max |P - P_exact| / P0 = {np.max(np.abs(P - P_exact)) / P0:.2e}")
```

The report also covers two-tank equalization, adiabatic fill heating, and
blowdown through a scheduled valve. Its figures compare the solver with an RK4
reference and the closed form:

![Tank pressure during adiabatic choked blowdown: RK4 reference, choked closed form, and solver](../validation/figures/tank/fig03-blowdown-pressure.svg)

![Tank temperature during adiabatic choked blowdown](../validation/figures/tank/fig04-blowdown-temperature.svg)

## Modify it

Each change below is a single edit. After an edit, the existing result is
marked **stale** until you run again (manual §8.7).

**Run longer.** In **Setup → Solver**, set **End time** to 15 s and rerun. At
about 6.1 s the orifice unchokes; the decay slows and the closed form no
longer applies. Tank pressure approaches 101 325 Pa without overshooting.

**Double the orifice area.** Select the orifice branch and set its area to
2×10⁻⁴ m². τ halves to about 4.15 s. The tank now reaches the unchanged
unchoking pressure (≈ 191.8 kPa) after roughly 3 s instead of 6 s, so the
choked closed form no longer agrees over the subsonic remainder of the run.

**Change the time step.** Set **Time step** to 0.1 s, then 0.2 s, and compare
runs on one plot (see below). The deviation from the closed form should grow
in proportion to dt, the first-order behavior the report measures. You can
also try **Adaptive** stepping (manual §4.6.3).

**Make the tank isothermal.** Add an **Ambient node** at 300 K, drag from the
tank to it, and choose a convection tie with h·A far above 10⁴ W/K; manual
§3.6 says this holds the tank within about 1 K of the set point. Pressure then
decays more slowly because the gas no longer cools as it expands, a useful
control case against the adiabatic default.

**Compare runs.** Every run is kept in the run history. On any plot,
**⋯ → Compare runs** (on the plot) overlays up to four recorded runs, dashed and interpolated
onto the plot's axis, so runs with different time steps line up (manual §6.8).

## Sweep the orifice size

Parameter sweeps run from the command line or Python (the editor's **Sweep**
tab, manual §6.9, is not yet part of the 0.5.0 editor). A parameter is a path
into the persisted model, and every value is SI whatever your display preset.
From a clone of the repository (see [getting started](getting-started.md)):

```bash
openflume sweep example:tank-blowdown \
  --param 'branches[orifice].component.area=lin:0.5e-4:2e-4:4' \
  --output nodes.tank.pressure:final
```

```
branches[orifice].component.area,status,iterations,residual,seconds,nodes.tank.pressure:final
0.00005,converged,500,,0.0099,332003.18708675046
0.0001,converged,500,,0.0103,225561.76722966632
0.00015000000000000001,converged,500,,0.0108,156732.93049057308
0.0002,converged,500,,0.0105,116261.06077339334
4/4 cases converged
```

Each case solves the base model with that area applied, in parallel on all
cores; the table has one row per case in order, with each case's status and the
requested output (`:final` is the last time step of the transient; `:min`,
`:max`, `:first` and `:mean` also exist). The 1×10⁻⁴ m² row is the example
itself: 225.6 kPa left in the tank after 5 s. A larger orifice empties the tank
faster, and the 2×10⁻⁴ m² case is within 15 kPa of ambient. `-o sweep.csv`
writes the table to a file, and `--json` prints it as JSON
([Command line](../cli.md#sweep)).

The same sweep from Python:

```python
import openflume as of

sweep = of.sweep(
    of.example("Tank blowdown"),
    {"branches[orifice].component.area": {"start": 0.5e-4, "stop": 2e-4, "num": 4}},
    outputs=["nodes.tank.pressure:final"],
)
print(sweep.column("nodes.tank.pressure:final"))
```

To keep one of the cases as a named model, set the value in the model (or use
`openflume solve --set 'branches[orifice].component.area=0.00015'`) and create a
simulation variant from the editor (manual §6.12).

## Scope

This example is an ideal-gas, adiabatic, lumped tank with no wall heat
capacity, real-gas effects, or stratification; the validation report lists
wall heat transfer and real-fluid tank thermodynamics as out of scope. For a
real-fluid tank with wall heat transfer, see the **LH2 tank no-vent fill**
and **Extension: Cryo tank vent control** examples in the
[examples gallery](../examples.md).
