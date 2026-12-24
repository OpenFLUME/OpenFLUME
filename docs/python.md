# Python package

`openflume` is the Python API for the OpenFLUME solver. Use it to drive the
solver from sweeps, optimizers, notebooks, numpy and pandas post-processing,
or CI checks on models.

```bash
pip install openflume                 # add [numpy,pandas] for array/DataFrame output
```

```python
import openflume as of

net = of.load("feed_system.fn")       # a model saved from the editor
assert net.validate() == []
result = net.solve()
print(result.converged, result.node("tank")["pressure"])   # Pa
```

## How it works

The Rust core (`openflume-core`) that runs the editor and the
[command line](cli.md) is compiled into a native extension module,
`openflume._openflume`, built with [PyO3](https://pyo3.rs) and
[maturin](https://www.maturin.rs). No other runtime is needed. Results match
the editor and the command line bit for bit, so every verification and
validation result in the user manual applies.

```
Python (openflume)  ── direct calls ──▶  openflume._openflume (native, abi3)
  Network / results / Fluid / sweep          openflume-core: solvers, .fn parser,
                                             real-fluid EOS, examples, Rhai sandbox
```

- **Wheel.** One `abi3` wheel per platform covers CPython 3.10 and newer. It
  is about 5 MB, most of it fluid data, and has no dependencies; numpy and
  pandas are optional extras. Wheels exist for Linux x86_64 and aarch64
  (manylinux and musllinux, so Alpine too), macOS arm64 and x86_64, and
  Windows x86_64.
- **Other platforms.** There is no source distribution. On a platform without
  a wheel, such as Windows ARM64, ppc64le, s390x, 32-bit systems or Pyodide,
  pip reports that no matching distribution exists. Build from a checkout
  instead (see [Development](#development)).
- **Version.** The wheel version is the Cargo workspace version (`openflume.__version__`
  equals `openflume._openflume.version()`), so the CLI, the extension and the
  wheel always agree.
- **Models cross as dicts.** Python dicts become the core's typed config
  through its structural decoder, which rejects unknown fields and wrong types
  with a path (`ConfigDecodeError`). Results come back as dicts built directly
  from the solver's typed result, so NaN and ±inf arrive as ordinary Python
  floats. A non-finite number _in a model_ is an error that names its path
  (`branches[0].component.area: expected a finite number, got NaN`).
- **Threads and the GIL.** Solves, sweeps and property evaluations release the
  GIL, so other Python threads keep running and several threads can solve at
  once. Each solve runs on its own worker thread while the calling thread waits
  and delivers progress callbacks, so your callback always runs on the thread
  that called `solve`.
- **Interrupts.** Ctrl-C cancels a running solve through the core's cooperative
  cancel token within about 50 ms and raises `KeyboardInterrupt`; nothing is
  left in a bad state, and the next call works normally. An exception raised
  by a `progress` callback also cancels the solve and propagates.
- **Parallel sweeps** run on native threads inside one process (see below),
  without `multiprocessing`.

## API

Everything is SI: Pa, K, kg/s, m, m², J/kg, s.

### Models: `Network`

| Call                                                             | Purpose                                                                                                           |
| ---------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `of.load(path)`                                                  | Load `.fn` text (what the editor saves) or `.json`                                                                |
| `of.example(name)`, `of.examples()`                              | The built-in examples (15), by display name or slug                                                               |
| `Network.from_dict(d)`, `.from_json(s)`, `.from_text(s)`         | Construct from a `NetworkConfig` dict, JSON, or `.fn` text                                                        |
| `net.config`                                                     | The live `NetworkConfig` dict (schema v2, `docs/user-manual.md` §3). Edit it freely; it is decoded on every call. |
| `net.node(id)`, `net.branch(id)`, `net.settings`                 | Live sub-dicts of `config`                                                                                        |
| `net.validate()`                                                 | List of semantic errors (`[]` means runnable). Raises `ConfigDecodeError` for structural problems.                |
| `net.readiness()`                                                | Model-advisor pre-run checks                                                                                      |
| `net.solve(mode=None, progress=None, backend=None)`              | Validate then solve; `mode` defaults to `settings.mode`; `backend="heos"`/`"tabular"` overrides every real fluid's property backend for this solve |
| `net.solve_steady()`, `net.solve_transient()`                    | Typed shortcuts                                                                                                   |
| `net.to_text()`, `net.to_json()`, `net.save(path)`, `net.copy()` | Serialize; `.fn` round-trips losslessly with the editor                                                           |
| `net.assign({path: value})`                                      | A copy with paths applied (`"branches[o].component.cd"`), like the CLI's `--set`; typos raise with their path     |
| `net.sweep(...)`, `of.sweep(model, ...)`                         | [Parallel parameter sweep](#parallel-sweeps)                                                                      |
| `of.solve(model)`, `of.validate(model)`                          | Accept a `Network`, a dict, or a path                                                                             |

A `mode` other than the model's `settings.mode` (also `solve_steady()`,
`solve_transient()` and `sweep(mode=…)`) raises a `UserWarning` that names what
the override leaves out of this model, with the same text as the CLI's
[`--mode` warning](cli.md#solve). The warning does not change the result.

`progress` is called at most about 10 times a second, on the calling thread, with
`{"kind": "steady", "iteration", "residual"}` or
`{"kind": "transient", "step", "time", "endTime", "dt", "totalSteps"}`.

### Results

`SteadyResult` and `TransientResult` are read-only mappings over the core's
raw result object (`result.raw`, field names exactly as in the
schema, `crates/core/src/schema/results.rs`), with accessors on top:

| Result | Accessors |
| --- | --- |
| Both | `converged`, `aborted`, `warnings`; `nodes`, `branches`, `solid_nodes`, `conductors`, `junctions`, `interfaces`, `shafts`, `final_registers`; `node(id)`, `branch(id)`; `assess()`, the post-solve findings (dominant losses, choking, imbalances) |
| Steady | `iterations`, `newton_iterations` (every Newton iteration of the solve, the shaft speed search included), `residual`; `nodes_frame()` and `branches_frame()` return pandas DataFrames |
| Transient | `times` and `series(id, quantity)` return numpy arrays if numpy is installed; `stats` holds step statistics; `frame(kind="nodes")` returns a pandas DataFrame indexed by `time`, with `(id, quantity)` columns |

Always check `converged`. The solver returns its best state either way.

### Fluids

```python
lox = of.Fluid.real("Oxygen")         # CoolProp HEOS fluids; of.fluids() lists all 124
of.Fluid.real("Oxygen", backend="heos")   # the EOS directly instead of the default tables
lox.density(2e6, 95.0)
lox.saturation_temperature(np.linspace(1e5, 4e6, 50))   # broadcasts like numpy
lox.state_ph(2e6, h)                  # dict: T, rho, quality, phase, ...
of.Fluid.air(); of.Fluid.water(); of.Fluid.ideal_gas(R=..., gamma=..., mu=...)
of.Fluid.incompressible(rho=..., mu=..., cp=...)
of.Fluid.coolant("MPG", 0.4)          # CoolProp INCOMP coolant; of.fluids(incomp=True) lists 120
of.Fluid.thermally_perfect(0.03)      # Jet-A products at FAR 0.03, cp(T) from the NASA polynomials
net.config["fluid"] = of.Fluid.coolant("MEG", 0.3).spec   # use it as a network's fluid
net.config["fluids"]["ullage"] = of.Fluid.mixture("he", "n2o").spec   # realMixture of named fluids
of.combustion_gas("lox-rp1", pc=7e6, of=2.6)   # CEA equilibrium tables
```

The methods are `density`, `viscosity`, `cp`, `cv`, `enthalpy`, `internal_energy`,
`entropy`, `speed_of_sound`, `thermal_conductivity`,
`temperature_from_enthalpy`, `state_ph`, `enthalpy_pq`,
`saturation_temperature`, `h_sat_liquid`, `h_sat_vapor`, `rho_sat_liquid`,
`rho_sat_vapor`, `critical_pressure` and `critical_temperature`. A property
the selected model does not define, such as the entropy of an incompressible
liquid, raises `UnsupportedPropertyError`.

### Errors

All errors derive from `OpenFLUMEError`:

| Exception                  | Raised when                                                                           | Also a              |
| -------------------------- | ------------------------------------------------------------------------------------- | ------------------- |
| `ConfigDecodeError`        | The model is malformed; carries `.code` and `.path`                                   | ValueError          |
| `ValidationError`          | The model fails semantic validation during `solve()`; carries `.errors`               | ValueError          |
| `ParseError`               | `.fn` text has syntax errors; `.errors` lists them with line numbers                  | ValueError          |
| `CoreError`                | A failure inside the core (a rejected fluid state, a solver failure); carries `.kind` | —                   |
| `UnknownExampleError`      | Unknown example name or slug; carries `.available`                                    | KeyError            |
| `InvalidRequestError`      | A bad argument, such as an unknown solve mode                                         | ValueError          |
| `UnsupportedPropertyError` | The fluid model lacks the requested property                                          | NotImplementedError |

### Command line

```bash
openflume info                         # package and core versions
openflume validate model.fn            # exit 2 if invalid
openflume solve model.fn -o out.json   # raw JSON result; exit 1 if not converged
```

`python -m openflume ...` does the same. This is the small command line the
package installs. The full `openflume` binary (`convert`, `sweep`, `fluids`,
`examples`, `serve`, `--set`) is a separate build of the same core; see
[Command line](cli.md). The two use the same exit codes: 0 success, 1 not
converged, 2 invalid input.

Both install a command called `openflume`, and whichever comes first on
`PATH` wins. The shared subcommands accept the same spellings, so a script
written against that subset works with either: `MODEL` may be a file, `-`
(stdin) or `example:SLUG`; `solve` takes `-o/--out`, `--json`, `--compact`,
`--mode` and `-q`; `validate` takes `--json`. The one difference is `solve`
without `--json`: the Python command prints the JSON result, the binary a
summary, so pass `--json` in scripts. `python -m openflume` always runs the
Python command, and `openflume --version` tells them apart (the binary's
`--help` lists `convert`, `sweep` and `serve`).

### Deprecated names

These names work with a `DeprecationWarning` and are removed in 0.6:

- the `session=` keyword is accepted and ignored by every function and
  constructor that took it;
- `Session`, `default_session()` and `shutdown()` are no-ops;
- `BridgeError` exists but is never raised;
- `CoreError.js_type` returns `CoreError.kind`.

`find_node()` does not exist.

## Parallel sweeps

`of.sweep` (also `net.sweep`) solves a model over parameter values on native
threads in one process, with the GIL released. A parameter is a path into the
config (the same addressing as `net.assign` and the CLI's `--set`) and the
values it takes:

```python
import openflume as of

net = of.example("Sanity: orifice hand-calc")
sweep = of.sweep(
    net,
    {
        "branches[o].component.cd": [0.55, 0.60, 0.65, 0.70],
        "nodes[in].pressure": {"start": 1.5e5, "stop": 4e5, "num": 6},   # or a list / numpy array
    },
    outputs=["branches.o.mdot"],      # default: every node pressure and branch mdot
)
sweep.all_converged                   # True
sweep.column("branches.o.mdot")       # list of floats in case order (nan where missing)
sweep.to_frame()                      # pandas: parameters, status, iterations, residual, seconds, outputs
sweep[0]["params"], sweep[0]["status"], sweep[0]["outputs"]
```

- `combine="product"` (default) runs every combination, the first parameter
  varying slowest; `combine="zip"` pairs the i-th values (equal lengths).
  A range is `{"start", "stop", "num", "scale": "linear" | "log"}`.
- `outputs` are `"table.id.quantity[:reduce]"` selectors such as
  `"nodes.tank.pressure:min"`; a transient history reduces with `final`
  (default), `first`, `min`, `max` or `mean`.
- `threads` defaults to the number of cores; the numbers do not depend on it.
- A case that fails validation or does not converge is reported in its row
  (`status` is `invalid`, `failed`, `not-converged` or `aborted`, with a
  `message` where there is one); only a malformed sweep raises.
- `keep_results=True` keeps each case's full `SteadyResult`/`TransientResult`
  in `sweep.results`.
- `progress(done, total)` is called on the calling thread about 10 times a
  second; Ctrl-C cancels the whole sweep.

The mechanism is the same as the CLI's [`openflume sweep`](cli.md#sweep).
For anything the sweep spec cannot express, loop over `net.copy()` or run
solves from a `ThreadPoolExecutor`; they run in parallel because the GIL is
released.

## Trust model

Models can embed user components (`componentLibrary`; see
[usercode.md](usercode.md)). They are [Rhai](https://rhai.rs) scripts that run
in the core's sandbox: no file-system, network or module access, no clock, and
bounded operations, recursion and sizes. A component can only return a number,
but it can still change your physics, so review a model you did not write.
Expressions (`{...}` formula bindings, logic rules, controllers) use the
core's own parser and never evaluate code.

## Development

From a clone (a stable Rust toolchain, and Python ≥ 3.10):

```bash
python -m venv .venv && . .venv/bin/activate
pip install maturin pytest numpy pandas ruff
cd python
maturin develop --release             # builds the extension into src/openflume/
pytest
ruff check . && ruff format --check .
```

Re-run `maturin develop --release` after any change under `crates/`; editing
the Python files needs no rebuild. A debug build (`maturin develop`) works,
but the solver is much slower. `pip install ./python` builds and installs a
wheel the same way, and `maturin build --release -o dist` (in `python/`)
produces the wheel. There is no sdist: the extension embeds `examples/` from the
repository root, which maturin cannot carry in a source distribution, so source
builds need a checkout.

The Rust side is `crates/python` (the thin PyO3 layer) over `crates/cli`
(model loading, `--set` assignments, solve, sweep, property evaluation: the
code the command-line binary uses too) over `crates/core`.

CI (`.github/workflows/python-package.yml`, called from `ci.yml`) builds the
wheel on Linux, macOS and Windows, then installs the built wheel (never the
source tree) and runs `python/tests` on each OS with Python 3.10 and 3.13. One
extra job runs without numpy or pandas.

### Releasing

The wheel version is the Cargo workspace version (`version` under
`[workspace.package]` in the root `Cargo.toml`); there is nothing else to bump
for Python. The `python-publish.yml` workflow checks that the tag equals it.

Pushing the tag `vX.Y.Z` runs `.github/workflows/python-publish.yml`. It checks
the version, runs the full build and test matrix (adding the release-only Linux aarch64, musllinux and
macOS x86_64 wheels), and then publishes the wheels to PyPI with trusted
publishing (OIDC, no stored token). Running the workflow manually is a dry
run: it runs the checks and the build and test matrix but uploads nothing.
The upload runs in the GitHub environment `pypi`; required reviewers on that
environment gate every upload on a manual approval.
