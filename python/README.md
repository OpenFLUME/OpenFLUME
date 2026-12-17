# openflume (Python)

Python API for [OpenFLUME](https://github.com/OpenFLUME/OpenFLUME), an open-source
thermo-fluid network solver for steady and transient analysis of propulsion feed
systems, cryogenic lines and tank pressurization. Real-fluid properties come from a
Rust implementation of CoolProp's Helmholtz-energy equations of state.

```bash
pip install openflume            # add [numpy,pandas] for array/DataFrame output
```

The wheel contains the solver as a native extension, built from the same Rust code as
the editor and the command line, with no runtime dependencies. Wheels exist for
CPython 3.10 and newer on Linux x86_64 and aarch64 (glibc and musl), macOS arm64 and
x86_64, and Windows x86_64.

There is no source distribution. On any other platform, such as Windows ARM64, ppc64le
or Pyodide, pip reports that no matching distribution exists. Build from a checkout
instead (see the notes below).

## Quick start

```python
import openflume as of

net = of.load("feed_system.fn")  # .fn saved from the editor, or .json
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
print(sweep.column("branches.o.mdot"))  # sweep.to_frame() gives a pandas DataFrame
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
openflume solve model.fn --json -o result.json
openflume info
```

The wheel installs an `openflume` command, and the standalone binary installs one too.
Their shared subcommands accept the same options (`MODEL` may be `example:SLUG` or `-`;
`solve -o/--out --json --compact --mode -q`, `validate --json`), so scripts work with
either. Pass `--json` to `solve`, because the binary prints a summary without it.
`python -m openflume` always runs the Python one.

Deprecated: the `session=` keyword, `Session`, `default_session()`, `shutdown()`,
`BridgeError` and `CoreError.js_type` work with a `DeprecationWarning` and are removed
in 0.6.

## Notes

- Units are SI throughout: Pa, K, kg/s, m, m², J/kg.
- Always check `result.converged`. The solver returns its best state either way.
- `Network.config` is the `NetworkConfig` dict (schema v2) documented in user manual §3.
  `.fn` files round-trip losslessly with the editor. Unknown fields and wrongly typed
  values are rejected with their path, and a NaN or infinity anywhere in a model is an
  error.
- Models can embed user components (`componentLibrary`). They are Rhai scripts that run
  in the core's sandbox, with no file or network access and bounded work.
- Solves and sweeps release the GIL, so threads run in parallel. Ctrl-C cancels a
  running solve within about 50 ms and raises `KeyboardInterrupt`.
- Building from source needs a Rust toolchain and a repository checkout:
  `pip install ./python`, or `maturin develop --release` from `python/`.

Full documentation: [docs/python.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/python.md).
License: MIT.
