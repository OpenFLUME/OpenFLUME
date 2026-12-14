# openflume (Python)

Python API for [OpenFLUME](https://github.com/OpenFLUME/OpenFLUME), an open-source
thermal-fluid network solver for steady and transient analysis of propulsion feed
systems, cryogenic lines, and tank pressurization, with real-fluid properties from
CoolProp.

```bash
pip install openflume            # add [numpy,pandas] for array/DataFrame output
```

No other installation is needed: the wheel contains the solver core (Rust, the same
code as the app and the command-line tool) as a native extension, with no runtime
dependencies. Wheels are published for Linux, macOS and Windows and work with every
CPython from 3.10.

## Quick start

```python
import openflume as of

net = of.load("feed_system.fn")  # .fn from the web app, or .json
print(net.validate())  # [] means runnable

result = net.solve()  # steady or transient per settings.mode
print(result.converged, result.node("tank")["pressure"])  # SI units: Pa
```

Start from a bundled example and edit the model as a plain dict:

```python
net = of.example("Tank blowdown")
net.settings["endTime"] = 2.0
net.branch("orifice")["component"]["cd"] = 0.65

tr = net.solve(progress=lambda p: print(f"t = {p['time']:.3f} s", end="\r"))
t, p = tr.times, tr.series("tank", "pressure")  # numpy arrays if numpy is installed
df = tr.frame()  # pandas: index time, columns (id, quantity)
```

Parameter sweeps run in parallel on native threads (the GIL is released):

```python
base = of.example("Sanity: orifice hand-calc")
sweep = of.sweep(base, {"branches[o].component.cd": [0.55, 0.60, 0.65]}, outputs=["branches.o.mdot"])
print(sweep.column("branches.o.mdot"))      # sweep.to_frame() gives a pandas DataFrame
```

Fluid properties use the same EOS models as the solver:

```python
lox = of.Fluid.real("Oxygen")
lox.density(2e6, 95.0)  # kg/m³
lox.saturation_temperature([1e5, 5e5, 1e6])
of.fluids(curated=True)  # CoolProp HEOS catalogue
of.combustion_gas("lox-rp1", pc=7e6, of=2.6)  # NASA CEA equilibrium tables
```

Command line (the full `openflume` binary, with `convert`, `sweep`, `fluids` and `serve`,
is documented in [docs/cli.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/cli.md)):

```bash
openflume validate model.fn
openflume solve model.fn -o result.json
openflume info
```

## Notes

- **Units** are SI throughout: Pa, K, kg/s, m, m², J/kg.
- **Always check `result.converged`.** The solver returns its best state either way.
- **Model format.** `Network.config` is the `NetworkConfig` dict (schema v2) documented in
  the user manual (§3). `.fn` files round-trip losslessly with the app. Unknown fields and
  wrongly typed values are rejected with their path, and a NaN or infinity anywhere in a
  model is an error rather than a silent `null`.
- **User code.** Models can embed user components (`componentLibrary`). They are Rhai
  scripts that run in the core's sandbox: no file or network access, bounded work.
- **Threads and interrupts.** Solves and sweeps release the GIL, so threads run in
  parallel. Ctrl-C cancels a running solve within about 50 ms and raises
  `KeyboardInterrupt`.
- **Building from source** needs a Rust toolchain and a repository checkout:
  `pip install ./python` or `maturin develop --release` from `python/`.

Full documentation: [docs/python.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/python.md).
License: MIT.
