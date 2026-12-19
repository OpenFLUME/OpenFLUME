---
title: Getting started
description: Run your first OpenFLUME model in five minutes in the browser. An orifice hand calculation, a tank blowdown transient, saving, and the desktop app, command line and Python.
---

# Getting started

In about five minutes you run a steady case you can check by hand and a
transient, then save your work. Local and Python installs are optional. The
[user manual](../user-manual.md) covers each step in depth; its §2.3 is this
walkthrough in reference form.

OpenFLUME 0.5.0 is alpha software. Check it before you trust it. The first two
steps show you how.

## 1. Open the app

Open **[openflume.github.io/OpenFLUME](https://openflume.github.io/OpenFLUME/)**.
No install or account is needed. The solver runs in your browser as
WebAssembly, real-fluid properties included, and your model never leaves your
machine. The same editor is also a desktop app (step 5).

The editor opens with an empty canvas, or with the last model you had open; it
autosaves to browser storage. An empty canvas shows a start card with **Open an
example**, **Start from a template** and the three steps of drawing a network
yourself. The status bar at the bottom shows the next step (**Add a part to
start**, then **Ready — Run** once the model is complete), the issue count, the
fluid and the mode.

## 2. Run a case you can check by hand

Open the orifice sanity check directly:

**[Open "Sanity: orifice hand-calc" →](https://openflume.github.io/OpenFLUME/#example=sanity-orifice-hand-calc)**

Or use the toolbar: **Examples** → _Verify-by-inspection_ →
**Sanity: orifice hand-calc**. If the open model has unsaved changes, the editor
asks before the example replaces it.

The model is two boundary nodes joined by one orifice branch:

| Item                | Value                                                               |
| ------------------- | ------------------------------------------------------------------- |
| Fluid               | Incompressible, ρ = 1000 kg/m³, μ = 1×10⁻³ Pa·s, cp = 4182 J/(kg·K) |
| Upstream boundary   | 200 kPa, 300 K                                                      |
| Downstream boundary | 100 kPa, 300 K                                                      |
| Orifice             | area A = 1×10⁻⁴ m², discharge coefficient Cd = 0.6                  |

The values come from
[`examples/sanity-orifice-hand-calc.fn`](../../examples/sanity-orifice-hand-calc.fn);
a canvas note states the expected answer.

1. Click **Run**. The run state at the left of the status bar should read
   **Converged**.
2. Click the orifice branch. Its solved mass flow appears in the **Results**
   section at the top of the inspector.

By hand, for an incompressible orifice:

```
ṁ = Cd · A · √(2 ρ ΔP)
  = 0.6 × 1e-4 × √(2 × 1000 × 100 000)
  = 0.6 × 1e-4 × 14 142
  ≈ 0.8485 kg/s
```

The manual (§7.1) requires the solver to match this within 0.5 %. Depending
on the unit preset, the inspector may show g/s, kg/h or lbm/s. Click
**Units: …** in the status bar and pick **SI** to see kg/s.

![The orifice sanity check after a converged run, with the orifice branch selected and the inspector showing the solved results](../figures/user-manual/first-run-orifice.png)

This is the smallest case that exercises the whole chain: decode, validate,
assemble, Newton solve, report. If it does not match the hand value, something
is wrong with the installation or the code. Please
[report it](https://github.com/OpenFLUME/OpenFLUME/issues).

## 3. Run a transient: tank blowdown

**[Open "Tank blowdown" →](https://openflume.github.io/OpenFLUME/#example=tank-blowdown)**

Or use **Examples** → _Fluid systems_ → **Tank blowdown**. A 0.1 m³ tank of air
at 500 kPa and 300 K vents through an orifice to 101 325 Pa for 5 s, with a
fixed 0.01 s time step.

1. Click **Run**. The toolbar shows live `t = … s / … s` progress. At the end
   the status bar reads **Converged**.
2. The canvas is colored by pressure, and the results dock under the canvas
   plots the tank pressure, with its value at the time cursor in the legend.
   The constant 101 kPa ambient is a boundary reference, drawn only when it
   falls inside the plotted range, so the axis stays on the tank's
   226–500 kPa. Tank pressure falls smoothly from 500 kPa.
3. Click **Temperature** in the dock. Tank temperature drops well below
   300 K: adiabatic expansion cools the gas.
4. Press play (▶) in the dock header, or drag its time slider, to replay the
   blowdown on the diagram and the plot together.

![The Model tab after the tank blowdown transient: the canvas colored by pressure and the results dock plotting tank pressure versus time](../figures/user-manual/tank-blowdown-results.png)

The [tank blowdown tutorial](tank-blowdown.md) checks this run against the
closed-form choked-blowdown solution, then changes the orifice and runs a
parameter sweep.

## 4. Save and load `.fn` files

- **Save** downloads the model as a `.fn` file: line-oriented text in SI units
  that you can diff and review (manual Appendix C). It holds the model and
  every variant but no results. If you have recorded runs, **Save** also writes
  a `<model>.runs.json` sidecar next to it.
- **Load** opens a `.fn` file or reattaches a `.runs.json` sidecar to the open
  model. A file that fails to parse never replaces the open model.
- If a file contains embedded user components (Rhai scripts), the editor asks
  whether you trust that code before it runs. Components run in a sandbox
  with no file or network access and bounded run time, but they decide the
  physics they return, so accept them only from sources you trust.
- The browser autosaves the current model and run history, so a reload loses
  nothing. Autosave is not a backup; save a file for anything you want to keep.

## 5. Desktop app, command line and Python (optional)

The web app, the desktop app, the command line and the Python package run the
same solver. Install locally to work offline, keep user components on disk or
script runs. The [release page](https://github.com/OpenFLUME/OpenFLUME/releases/latest)
has the desktop app for macOS (.dmg), Windows (.msi) and Linux (.deb and
AppImage), with the `openflume` command line inside. On macOS, choose **Install
command-line tool** in the command palette to put `openflume` on your PATH; the
Windows and Linux installers do it themselves. Manual §2.2 has the full
installation notes.

To build from source with Rust 1.95 or newer ([rustup](https://rustup.rs)):

```bash
git clone https://github.com/OpenFLUME/OpenFLUME.git
cd OpenFLUME
cargo run -p openflume-app --release     # the desktop editor
cargo install --path crates/cli          # the `openflume` command line
openflume solve example:sanity-orifice-hand-calc
```

To serve the editor in a browser from your own machine, run
`cargo install trunk --locked` and `rustup target add wasm32-unknown-unknown`,
then `cd crates/app && trunk serve` (http://127.0.0.1:8080). The command line
is described in [Command line](../cli.md). To call the solver from your own
Rust program, depend on the `openflume-core` crate (manual §5.5).

### Use it from Python

```bash
pip install openflume
```

The package is a native extension built from the same Rust crates, with no
other runtime. Wheels cover Linux, macOS and Windows x86_64; see
[Python package](../python.md) for the full list.

```python
import openflume as of

net = of.example("Sanity: orifice hand-calc")
result = net.solve()
print(result.converged, result.branch("o")["mdot"])   # ≈ 0.8485 kg/s

net = of.load("my_model.fn")      # any model saved from the editor
```

See [Python package](../python.md) for the full API, transient results as
numpy/pandas, and parallel sweeps.

## Where next

- [Tank blowdown tutorial](tank-blowdown.md): verify a transient against a
  closed-form solution, then modify and sweep it.
- [Build a propellant feed line](feed-system.md): a LOX feed system from
  scratch with real-fluid properties.
- [Cryogenic line chilldown](cryogenic-chilldown.md): two-phase flow, film
  boiling and conjugate heat transfer.
- [Examples gallery](../examples.md): all 15 built-in models, each with a
  one-click link.
- [Coming from GFSSP or SINDA/FLUINT](from-gfssp.md): how the concepts map
  across.
- Before you rely on a result, read manual §1.7 (scope boundaries) and §8
  (verification and validation). Known limits: no shock capture, no acoustic
  or water-hammer waves, two-phase flow by the homogeneous equilibrium model
  (HEM) only, and pump curves as the only turbomachinery model.
