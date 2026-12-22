# Command line

`openflume` is a single native binary that runs OpenFLUME models without the
editor. It solves and validates models, converts between the `.fn` text format
and JSON, runs parameter sweeps on all cores, evaluates fluid properties and
serves the web build with the component library.

The desktop app installs it: on macOS choose **Install command-line tool** in
the command palette, and the Windows .msi and the Linux .deb put it on your PATH
([manual §2.2](user-manual.md#22-installation)). On its own, download it for
Linux x86_64, macOS (Apple silicon and Intel) or Windows x86_64 from the
[latest release](https://github.com/OpenFLUME/OpenFLUME/releases/latest), or
build it from a checkout:

```bash
cargo build --release -p openflume-cli      # target/release/openflume
cargo install --path crates/cli             # or install it
```

Everything is SI: Pa, K, kg/s, m, m², J/kg, s. The solver is the same code as
the editor and the Python package, so results are identical.

A **MODEL** argument is a `.fn` or `.json` file, `-` for standard input (the
format is detected from the content), or `example:SLUG` for a built-in example
(`example:tank-blowdown`).

| Command                                                 | What it does                                         |
| ------------------------------------------------------- | ---------------------------------------------------- |
| [`solve MODEL`](#solve)                                 | Validate and solve; print a summary, JSON or CSV     |
| [`validate MODEL`](#validate)                           | List every validation problem                        |
| [`convert INPUT`](#convert)                             | `.fn` ⇄ JSON                                         |
| [`examples list \| show SLUG \| write SLUG`](#examples) | The 15 built-in examples                             |
| [`fluids list`, `fluids props`](#fluids)                | The fluid catalog and property evaluation            |
| [`sweep MODEL`](#sweep)                                 | Solve over parameter values, in parallel             |
| [`serve`](#serve)                                       | Serve `dist/` and the component library on localhost |

## Exit codes

| Code  | Meaning                                                                                                          |
| ----- | ---------------------------------------------------------------------------------------------------------------- |
| `0`   | Success; for `solve` and `sweep`, every solve converged                                                          |
| `1`   | A solve did not converge, or the solver failed (the best state is still printed where there is one)              |
| `2`   | Invalid input: unreadable or unparsable model, failed validation, a bad `--set`/`--param`, or a bad command line |
| `130` | Interrupted with Ctrl-C (the solve is canceled cooperatively and the partial result is written)                  |

Errors go to standard error as `error: …`; results go to standard output (or
`--out`). Progress is shown on standard error only when it is a terminal, and
`-q` silences it.

## solve

```bash
openflume solve model.fn                       # summary of the final state
openflume solve model.fn --json -o result.json # the core's full result object
openflume solve model.fn --csv > result.csv
openflume solve model.fn --mode steady         # override settings.mode
openflume solve model.fn --set settings.endTime=2 --set 'branches[orifice].component.cd=0.65'
openflume solve model.fn --variant "Big orifice"
```

- The default output is a summary: converged or not, iterations and residual
  (steady) or step count (transient), then node pressure, temperature and
  density and branch mass flow. For a transient it shows the final state.
- `--json` writes the result object exactly as the schema defines it (field
  names, SI units). JSON has no NaN or infinity, so non-finite numbers are
  written as `null`. `--compact` writes one line.
- `--csv` writes a steady result is long form, `kind,id,quantity,value` (`kind`
  is `node`, `branch`, `solid`, `conductor` or `junction`); a transient result
  is one row per accepted step with a `time` column and one column
  `kind.id.quantity` per history. Nested values (mass fractions, capillary
  state) are not flattened; use `--json` for those. A non-finite number is
  written as `nan`.
- `--mode steady|transient` picks the solver. The model is validated as
  written, in its own `settings.mode`, so `--mode steady` runs a transient
  model that has controllers. Unless `-q`, stderr then has one `warning:`
  line naming what the override leaves out of this model. A steady solve of
  a transient model ignores its controllers, gas cushions, thermoelectric
  current schedules, TT-WF wetted-fraction evolution and interface dynamics.
  A transient solve of a steady model skips the transient-only checks of
  internal node volumes and initial states, solid node mass and cp, and
  shaft inertia. The line lists only what the model has. It does not change
  the result or the exit code. `sweep --mode` warns
  the same way, once, for the base model.
- `--set PATH=VALUE` edits the model before it runs; see
  [Addressing values](#addressing-values). `--set` is applied after `--variant`.
- `--variant NAME` runs a named [variant](user-manual.md) of the model,
  matched by id or name, in place of the base network.
- `--backend tabular|heos` evaluates every real fluid of the run with that
  property backend, whatever `fluid.params.backend` says in the file
  (user manual §4.2; the default is `tabular`). Unless `-q`, stderr names each
  real fluid's backend before the solve and, after a solve that used the
  tables, how many property updates HEOS answered and why (`tabular backend:
  N property updates, M (x %) answered by HEOS (criticalBand …)`).
- `--diagnostics` reports the solver diagnostics: clamp and fallback
  counters, and for tabular fluids `tabular.tableHits` and the HEOS fallbacks
  by reason (`outOfRange`, `criticalBand`, `invalidCell`, `phaseBoundary`,
  `unsupportedInput`). With `--json` they are a `diagnostics` key of the
  printed object; otherwise a block on stderr.

Always check the exit code (or `converged` in the JSON): the solver returns its
best state whether or not it converged.

### Addressing values

`--set` and the sweep parameters address a value of the persisted JSON model
(`docs/user-manual.md` §3) with a dotted path:

| Path                             | Addresses                                           |
| -------------------------------- | --------------------------------------------------- |
| `settings.endTime`               | a key                                               |
| `branches[orifice].component.cd` | the element of `branches` whose `id` is `orifice`   |
| `branches.orifice.component.cd`  | the same (a non-numeric segment on a list is an id) |
| `nodes[0].pressure`              | the element at index 0                              |
| `fluid.params.fluidName`         | a key inside a map                                  |

Brackets keep an id that contains dots (`nodes[tank.1].pressure`); escape `]`
and `\` inside them with a backslash. Intermediate segments must exist; the
last segment is created if it is missing, so optional fields can be set.

`VALUE` is read as JSON when it parses (`0.65`, `1e5`, `true`, `"text"`,
`{"expr": "2*Pc"}` for a formula binding) and as a plain string otherwise
(`Nitrogen`). The edited model goes through the structural decoder, so a typo
(`settings.bogus`) or a value of the wrong type is rejected with its path. Then
the model is validated.

## validate

```bash
openflume validate model.fn
openflume validate model.fn --json     # {"valid": false, "errors": ["…"]}
```

Prints `ok: "name" (N nodes, M branches, mode …)` and exits 0, or every
problem (with a line number for `.fn` input, when the parser located one) and
exits 2. `--variant` and `--set` apply, so you can check an edit before
running it.

## convert

```bash
openflume convert model.fn -o model.json   # the target follows the output's extension
openflume convert model.json               # no --out: the opposite format, on stdout
openflume convert model.fn --to json
```

The conversion is lossless in both directions. The `.fn` writer orders each
record's fields canonically, so converting a hand-edited `.fn` may reorder
fields within a line, but a second round trip is byte-stable. A model with
validation errors still converts, with a warning, so work in progress can
always be saved.

## examples

```bash
openflume examples list                    # slug, mode, name
openflume examples list --json
openflume examples show tank-blowdown      # the .fn text on stdout (a slug or the display name)
openflume examples show tank-blowdown --format json
openflume examples write tank-blowdown --dir ~/models   # writes ~/models/tank-blowdown.fn
```

`write` never overwrites an existing file unless you pass `--force`; `-o FILE`
chooses the exact path.

## fluids

```bash
openflume fluids list                      # the 124 CoolProp HEOS fluids (name, CAS, aliases)
openflume fluids list --curated --json     # the 9 solver-tested favorites
openflume fluids list --incomp             # the 120 INCOMP coolants: basis, T and x ranges

openflume fluids props Nitrogen -P 101325 -T 300     # ρ, μ, cp, cv, h, u, s, a, k
openflume fluids props Oxygen -P 101325              # T_sat, saturated h and ρ
openflume fluids props Oxygen                        # critical point
openflume fluids props Water -P 101325 -Q 0.5        # two-phase state at quality 0.5
openflume fluids props Hydrogen -P 2e6 -H 3.5e5      # state at (P, h)
openflume fluids props --model idealGas --param R=287 --param gamma=1.4 -P 1e5 -T 300
openflume fluids props --model incompressible --preset water -P 1e5 -T 300 --prop density,cp --json
openflume fluids props INCOMP::MPG-40% -P 2e5 -T 300  # 40 % propylene glycol (model incompCoolant)

openflume fluids props --mixture Helium:0.125,Nitrogen:0.875 -P 5e6 -T 300   # mass fractions
openflume fluids props --mixture Helium:0.5,Nitrogen:0.5 --mole-fractions -P 5e6 -H 4.6e5
openflume fluids props --mixture Helium:1e6,NitrousOxide:4e6 --partial-pressures -T 293
```

An `INCOMP::` name selects the CoolProp incompressible library (the
`incompCoolant` model, user manual §4.2); give a solution's concentration in
the name, `INCOMP::MEG-30%` or `INCOMP::MEG[0.3]`, as a fraction in the
fluid's basis (`fluids list --incomp`).

Inputs are `-P` (Pa) plus at most one of `-T` (K), `-H` (J/kg) or `-Q`
(quality). `--prop a,b` selects methods (`density`, `viscosity`, `cp`, `cv`,
`enthalpy`, `internalEnergy`, `entropy`, `speedOfSound`, `thermalConductivity`,
`temperatureFromEnthalpy`, `statePH`, `enthalpyPQ`, `saturationTemperature`,
`hSatLiquid`, `hSatVapor`, `rhoSatLiquid`, `rhoSatVapor`, `criticalPressure`,
`criticalTemperature`, …); without it a default set for the inputs is shown.
For a real fluid the listing starts with the `backend` that evaluated it;
`--backend heos` selects HEOS over the default tables.
A property the model does not define, such as the entropy of an
incompressible liquid, is `n/a` in the listing, `null` in JSON, and an error (exit 2) if you asked for it
by name.

`--mixture NAME:VALUE,...` evaluates a Dalton mixture of real fluids, the
`realMixture` model of user manual §3.9.3, in the order given. The values
are mass fractions, or mole fractions with `--mole-fractions`; either must
sum to 1 within 1e-6. Give `-P` with `-T` or `-H`. With
`--partial-pressures` the values are partial pressures in Pa, the pressure
is their sum, and the state takes `-T` alone. A mixture is always evaluated
on HEOS: `--backend tabular` is an error, and `--prop`, `-Q`, `--model` and a
fluid NAME do not apply. The listing gives `pressure`, `temperature`,
`density`, `viscosity`, `cp`, `cv`, `enthalpy`, `internalEnergy`, `entropy`,
`speedOfSound` at frozen composition, `thermalConductivity` and `phase`, then
`NAME.massFraction`, `NAME.moleFraction`, `NAME.partialPressure` and
`NAME.condensateFraction` for each component. The condensate fraction is the
liquid share of a component inside its dome and `—` (`null`) outside it. A
component with no viscosity model, such as nitrous oxide, makes the mixture
viscosity and conductivity `n/a`.

## sweep

```bash
openflume sweep model.fn \
  --param 'branches[o].component.cd=0.55,0.60,0.65' \
  --param 'nodes[in].pressure=lin:1.5e5:4e5:6' \
  --output branches.o.mdot --threads 8 -o sweep.csv
```

Each case is the base model with that case's values applied, validated and
solved independently, on a pool of worker threads (default: every core; `-j N`
sets it). A case that is invalid or does not converge is reported in its row
and does not stop the others. Rows are always in case order, and results are
independent of the thread count.

Parameters: `--param PATH=VALUES` (repeatable), where `VALUES` is

- a comma list: `0.55,0.60,0.65` (each item read like a `--set` value);
- `lin:START:STOP:N`: `N` evenly spaced points, both ends included;
- `log:START:STOP:N`: `N` geometrically spaced points (both ends positive).

Parameters combine as a full product, the first varying slowest. `--zip`
pairs the i-th value of each, which needs equal counts.

Outputs: `--output TABLE.ID.QUANTITY[:REDUCE]` (repeatable) names the
columns. `TABLE` is `nodes`, `branches`, `solidNodes`, `conductors` or
`junctions`; the id may contain dots. For a transient, a history is reduced
with `final` (default), `first`, `min`, `max` or `mean`: for example
`nodes.tank.pressure:min`. Without `--output`, every node `pressure` and branch
`mdot` is reported.

Result: CSV by default: the parameter columns, then `status`
(`converged`, `not-converged`, `aborted`, `invalid`, `failed`), `iterations`
(steady: iterations; transient: accepted steps), `residual` (steady),
`seconds`, and the outputs; a missing or non-finite output is `nan`. `--json`
gives `{parameters, outputs, cases, converged, rows}` with a `message` on
`invalid`/`failed` rows; `--json --keep-results` adds each case's full result.
The exit code is 0 only if every case converged, 2 if any case's input was
invalid, else 1.

Spec file: `--spec FILE` takes the same thing as JSON; `--param`, `--zip`,
`--mode` and `--output` extend or override it:

```json
{
  "parameters": [
    { "path": "branches[o].component.cd", "values": [0.55, 0.6, 0.65] },
    {
      "path": "nodes[in].pressure",
      "range": { "start": 1.5e5, "stop": 4e5, "num": 6, "scale": "linear" }
    }
  ],
  "combine": "product",
  "mode": "steady",
  "outputs": ["branches.o.mdot", "nodes.in.pressure"]
}
```

A sweep is limited to 1,000,000 cases. The Python package offers the same
operation as [`openflume.sweep`](python.md#parallel-sweeps).

## serve

```bash
openflume serve                              # crates/app/dist and library/components on http://127.0.0.1:4174
openflume serve --dir dist --library ~/my-components --port 8080
```

`serve` is a small local server for the web build (the WebAssembly app that
`cd crates/app && trunk build --release` writes to `crates/app/dist/`). It also
exposes a component-library directory over a JSON API. The editor does not
need it. The desktop app reads the library directory itself, and the web build
uses its four bundled components plus the files you import in its library
window, kept in the browser's local storage. The API is for other clients and
scripts.

| Option                  | Env                   | Default              |                                                 |
| ----------------------- | --------------------- | -------------------- | ----------------------------------------------- |
| `--dir DIR`             | `DIST_DIR`            | see below            | Static directory (the web build)                |
| `--library DIR`         | `LIBRARY_DIR`         | see below            | Component library root (`*.component.rhai`)     |
| `--host ADDR`           | `OPENFLUME_HOST`      | `127.0.0.1`          | Bind address                                    |
| `--port N`              | `PORT`                | `4174`               | 0–65535; 0 binds a free port                    |
| `--allow-remote-writes` | `ALLOW_REMOTE_WRITES` | off                  | Allow component creation on a non-loopback bind |

Without `--dir`, the static root is `./dist` if it contains an `index.html`,
else `crates/app/dist` of the OpenFLUME checkout that contains the current
directory, else `./dist`. Without `--library`, the library is
`library/components` of that checkout, else of the current directory. So
`openflume serve` works from anywhere inside a checkout once the web build
exists. The bind address is not read from the generic `HOST` variable, which
shells and containers often set to the machine name.

The first line on stdout names the bound address,
`[serve] OpenFLUME app:  http://127.0.0.1:4174/`, and is printed after the
listener is bound. With `--port 0` the system picks a free port and that line
is the way to learn it, so a script or test can start the server without
racing another process for a port.

Static files: GET and HEAD. Extension-less paths fall back to `index.html` (the
single-page app shell). The real path of every served file, after resolving
symlinks, must stay inside the real static root; a symlink in `dist/` cannot
leak anything outside it. Dot segments, percent-encoded or not, are normalized
away. Malformed escapes and NUL bytes are refused.

**`GET /api/library`** returns `{ "components": [{ "path", "source",
"modifiedAt" }], "warnings"? }` for the `*.component.rhai` files under the
library root, sorted by path, read through their verified real paths (symlinks
leading outside the root are never followed). A scan is bounded: a file over
256 KiB is skipped, at most 256 files are listed, at most 4 MiB of source is
returned; every skip is a message in `warnings`, which is absent when nothing
was skipped.

**`POST /api/library/components`** creates `<fileName>.component.rhai`
directly under the library root. Body `{"fileName": "my-pump", "source":
"…"}` with `Content-Type: application/json`:

| Status | Cause                                                                                                       |
| ------ | ----------------------------------------------------------------------------------------------------------- |
| `201`  | Created; the body is the component record (`path`, `source`, `modifiedAt`)                                  |
| `400`  | Malformed JSON, not an object, or a `fileName`/`source` that is missing, empty or the wrong type            |
| `403`  | Non-loopback bind without `--allow-remote-writes`                                                           |
| `405`  | Not POST (the `Allow` header says which methods are accepted)                                               |
| `408`  | The body did not arrive within 15 s                                                                         |
| `409`  | The file exists. Creation is exclusive (`O_CREAT\|O_EXCL`): nothing is ever overwritten, not even a symlink |
| `411`  | A chunked body (a `Content-Length` is required)                                                             |
| `413`  | Body over 256 KiB                                                                                           |
| `415`  | `Content-Type` is not `application/json` (parameters like `; charset=utf-8` are fine)                       |

`fileName` is a slug: 1–64 lowercase letters or digits, single hyphens between
segments, no slashes or dots, so the write can never leave the library root.
The library directory is created if it is missing.

### Trust model

The server binds to loopback by default. It is a local companion for one
machine. Any other bind address (`0.0.0.0`, a LAN
address, a hostname) disables creation with 403 unless
`--allow-remote-writes`/`ALLOW_REMOTE_WRITES=1` is given, because a component
is code (sandboxed Rhai; see [usercode.md](usercode.md)) and anyone who can
reach the port could add one. Discovery and static serving stay read-only
either way. Unrecognized host spellings fail closed. On a loopback bind, a
request whose `Host` header does not name a loopback host (`localhost`,
127.0.0.0/8, `[::1]`), or has no `Host`, is refused with 403 on every route;
this stops a web page from reaching the server through DNS rebinding. Server errors are logged
to the terminal and answered with a generic message; paths and OS error
details never reach the client.

The server is written on `std::net` with `httparse`, so it can bound slow
clients: headers must arrive within 15 s,
a whole request within 60 s, and a POST body within 15 s. One thread handles
each connection (at most 64 at a time; more get 503) and every response closes
the connection.
