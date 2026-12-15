# Extensibility and User Code

The extension surface has three levels: declarative branch models, sandboxed Rhai branch models, and declarative solve logic/controllers. Prefer a declarative model when it can represent the hardware.

## Local Workflow

**Desktop app.** `cargo run -p openflume-app --release` reads a directory of
component files: `$LIBRARY_DIR` if set, else the folder you choose in the
library window, else `library/components/` under the working directory. It
scans recursively for `*.component.rhai`; other files are ignored. Scans are
bounded (256 KiB per file, 256 files, 4 MiB aggregate, applied in path order so
the same library always yields the same listing), refuse symlink escapes and
directory cycles, and report skipped or malformed files as warnings in the
library window without hiding the rest. Each file is a self-contained
[Rhai](https://rhai.rs) script with no imports or exports that declares a
`metadata` map and a `pressure_drop(args)` function. Subdirectories are allowed.
`metadata.name`, not the path, is the key used by network branches. Discovery
runs only the script's top level (the `metadata` declaration), never
`pressure_drop` or `heat`.

**Web build.** There is no file system, so the library is the four bundled
components below plus the `.component.rhai` files you import in the library
window (stored in the browser's local storage, with the same bounds and checks).

The left sidebar has a dedicated **Custom components** section. Use **New
component** to open the structured authoring form: enter metadata, parameter
definitions, and the bodies of `pressure_drop(args)` and optional `heat(args)`.
The app checks the generated source (it compiles it without evaluating it) and
previews it, then creates `<slug>.component.rhai` (lower-case letters and digits
joined by single hyphens, at most 64 characters) exclusively: an existing file or
an existing key is refused, never overwritten. Newly created components appear as
named palette tools and are activated immediately. Connect two nodes to place an
instance with the declared parameter defaults.

**Command line.** `openflume serve` serves the web build and the same library
directory over `GET /api/library` and `POST /api/library/components` with the
same bounds, for scripts and other clients (see [cli.md](cli.md#serve)).

## Declarative Components

Use these before executable code:

```json
{
  "type": "dpTable",
  "points": [
    [-1, -10000],
    [0, 0],
    [1, 10000]
  ],
  "extrapolate": "linear"
}
```

`dpTable` linearly interpolates pressure drop against mass flow. It requires at least two finite `[mdot, dP]` points with strictly increasing `mdot`. `extrapolate` is `"clamp"` by default or `"linear"`.

```json
{ "type": "customResistance", "k": 2.5, "area": 0.0001 }
```

```json
{
  "type": "customResistance",
  "k": {
    "kTable": [
      [0, 8],
      [10000, 3],
      [100000, 2]
    ]
  },
  "area": 0.0001,
  "diameter": 0.01128
}
```

`customResistance` uses `dP = K mdot |mdot| / (2 rho A^2)`. `K` may be a finite non-negative constant or a piecewise-linear `[Re, K]` table. A table requires strictly increasing non-negative Reynolds numbers, non-negative K values, and a positive `diameter` for the Reynolds-number length scale.

## User Components

A network embeds source under `componentLibrary`; a branch references its key:

```json
{
  "componentLibrary": {
    "my-k": {
      "format": "defineComponent",
      "code": "const metadata = #{ name: \"my-k\", params: [#{ name: \"K\", \"default\": 2.0 }] };\nfn pressure_drop(args) { let a = if args.area == () { 1.0e-4 } else { args.area }; args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * a * a) }"
    }
  },
  "branches": [
    {
      "id": "loss",
      "from": "in",
      "to": "out",
      "component": {
        "type": "userComponent",
        "component": "my-k",
        "area": 0.0001,
        "params": { "K": 3 }
      }
    }
  ]
}
```

(`"defineComponent"` is the persisted name of the full-script format; the script language is Rhai.)

The current contract is a Rhai script with a `metadata` map and one or two functions:

```rhai
const metadata = #{
    name: "my-k",
    label: "My resistance",
    description: "K-factor resistance",
    version: "1.0.0",
    params: [
        // `default` is a reserved word in Rhai, so the key must be quoted.
        #{ name: "K", label: "Loss coefficient", unit: "1", "default": 2.0, min: 0.0 },
    ],
};

fn pressure_drop(args) {
    0.0
}

fn heat(args) {   // optional
    0.0
}
```

`metadata.name` (non-empty string) and `pressure_drop(args)` are required; every
`params` entry needs a `name` and a finite numeric `"default"`. Rhai integers
and floats are both accepted for numbers, but write floats (`2.0`, not `2`)
inside arithmetic: Rhai does not mix `int / int` and `float` silently.

`pressure_drop` must return a finite number in Pa. Its `args` object map contains:

| Name           | Meaning                                              |
| -------------- | ---------------------------------------------------- |
| `mdot`         | Signed mass flow, kg/s                               |
| `rho`          | Density, kg/m3                                       |
| `mu`           | Dynamic viscosity, Pa s                              |
| `t`            | Solver time, s                                       |
| `T`            | Optional upstream temperature, K                     |
| `pFrom`, `pTo` | Optional endpoint pressures, Pa                      |
| `area`         | Optional branch area from the instance               |
| `params`       | Numeric defaults merged with branch overrides        |
| `fluid`        | Read-only accessor for this branch's working fluid   |

Optional entries are **absent**, so reading them yields the unit value `()`:
test with `if args.pTo == () { … }`.

The class-agnostic `fluid` accessor provides `fluid.density(P, T)`, `viscosity`,
`cp`, `cv`, `enthalpy`, `internalEnergy`, `temperatureFromEnthalpy(P, h)`,
`saturationTemperature(P)`, `hSatLiquid(P)`, `hSatVapor(P)`,
`criticalPressure()` and `criticalTemperature()`. A failed property evaluation
(for example a saturation property of an incompressible liquid) raises a script
error that is reported as an `evaluate` (or `heat`) `UserCodeError`. It
intentionally does not expose solver fluid classes or a global registry. There
is no register accessor, network accessor, async API, or persistent component
state: Rhai functions cannot see global variables, so a component cannot keep
state between calls (the purity contract is enforced by the language). User
components are scalar-only and do not provide dual derivatives, so affected
Jacobian columns use finite differences. Optional `heat(args)` receives
`mdot`, `Tup`, `cp`, `params`, optional `P`, `h`, `area` and the same `fluid`
accessor, and returns a finite heat rate in W.

Math functions (`exp`, `ln`, `log`, `sin`, `cos`, `tan`, `tanh`, `atan`,
`hypot`, …) are the solver's deterministic implementations, so a component
evaluates to the same bits on every operating system. **Known limitation:** the
`**` operator is evaluated inline by Rhai with the platform `pow`, whose last
bit can differ between macOS, Linux, Windows and the browser. Overriding it
would mean disabling Rhai's fast operators for every script, which made
arithmetic-heavy component code about 60 % slower in a benchmark. Where
cross-platform bit-identity matters, write `exp(y * ln(x))` (deterministic, though a few ulp less accurate than `**`), or use
repeated multiplication for small integer powers.

For a short one-off law, `format: "inline"` makes `code` a Rhai script body
evaluated with `args` in scope that yields the pressure drop, for example
`return args.mdot * 1000.0;`. Inline entries have no declared metadata defaults or heat function. Numeric `params` and `area` can still be supplied by the referencing branch.

## Library Examples

Four user components ship under `library/components/` (discovered by the
desktop app, and bundled into the web build) and are also embedded in the built-in _Extension_ examples
so they run self-contained from the Examples dropdown. Ordered from simplest
to most advanced:

- `example-resistance` (`example-resistance.component.rhai`): basic K-factor resistance. The minimal pattern uses one declared parameter (`K`), a few lines of `pressure_drop(args)`, and the `if args.area == () { default } else { args.area }` idiom for the optional branch area. Study this first. It is the template on which every other local component is built.
- `dome-regulator` (`dome-regulator.component.rhai`): dome-loaded pressure regulator. It demonstrates reading `args.pTo` (downstream pressure) to modulate valve opening proportionally against a dome-pressure setpoint. The `tanh` smoothing replaces a hard clamp so the finite-difference Jacobian stays well-behaved, a CdA floor avoids a singular closed valve, and a linear `eps` term keeps dP finite at zero flow. It shows how far a pure `pressure_drop` law can go toward control-like behaviour _without_ solver residuals. Contrast this with the built-in `regulator`, which holds its setpoint exactly through a residual constraint. A researcher studying regulator response curves can sweep `P_dome` per instance.
- `re-k-factor` (`re-k-factor.component.rhai`): Reynolds-dependent K-factor resistance. It demonstrates computing the Reynolds number from `mdot`, `rho`, `mu`, and the declared `diameter`/`area`, then looking K up in an inline `[Re, K]` table with clamped piecewise-linear interpolation written in plain Rhai. This is the user-code equivalent of the declarative `customResistance` `kTable`. Study it when a K(Re) correlation or other lookup is not expressible declaratively.
- `heated-resistance` (`heated-resistance.component.rhai`): K-factor resistance with a `heat(args)` function. It demonstrates the thermal API (`Tup`, `cp`) with an ε-NTU (effectiveness-NTU) model of convection from a constant-temperature wall, `Q = ε · mdot · cp · (T_wall − T_up)`, guarded so Q → 0 as mdot → 0. It mirrors the built-in `heatedPipe` thermal model and is the reference for adding heat coupling to any custom branch.

Each file is fully commented (parameters, units, and smoothing choices are
stated in the header), and each is a pure function with no state. The shipped _Extension_ example **Cryo tank vent control (transient)**
models an LN₂ ullage with parasitic `heatInput`, logic rules that open/close a vent valve at `P_high` / `P_low` (5 psi hysteresis), and a register-following
controller that drives `valvePosition` from the `ventOpen` register (see
[Controllers](#controllers) and [Lifecycle Rules](#lifecycle-rules-and-stopping)).

## Embedding, Provenance, and Consent

On Save and Run, the UI clones the config and embeds each referenced local
component that is not already present in `componentLibrary`. Existing embedded
source is retained rather than silently replaced. This makes saved networks
self-contained. Synchronous FNV-1a hashes are used only for non-security drift
labels. Executable-code consent and remembered trust use SHA-256 over the exact
source bytes. Hashes identify content; they are not signatures or proof of
authorship. General result exports separately include a hash of the whole
config, including every embedded component source.

Validation syntax-checks embedded code without executing it. A full-script
source's top level (the `metadata` declaration) runs when the solver builds a
context for a referenced component; `pressure_drop`/`heat` run during the solve. Loading JSON alone does not execute its embedded
component, but running it does. The UI prompts before accepting embedded code
that does not match a local-library source or a source hash the user previously
trusted; changing the source changes its hash and prompts again.

Newly authored/selected components also store their validated metadata beside
the source. Property editors read that descriptor and never execute embedded
source during render. Embedded entries without stored metadata (e.g. from a
hand-authored `.fn` file) remain runnable, but parameter editing is disabled
until the user explicitly updates them from the local library.

## Registers and Expressions

`registers` initializes named finite numbers. Logic assignments can update or
create registers, and final values are returned as `finalRegisters`.

> The same safe expression language also backs **static parameter bindings**
> (`{ "expr": … }` on geometry fields), **custom convection h equations**, and
> **temperature-equation solid properties**; see
> [`docs/parameter-bindings.md`](parameter-bindings.md) for those scopes. The
> scope below is the solve-lifecycle scope (with `t`, node state, etc.), which
> parameter bindings deliberately do NOT get.

Expressions support numeric and quoted string literals; `+ - * / % ^`;
comparisons `< <= > >= == !=`; `&& || !`; ternary `?:`; calls; and safe own
property access. `^` is exponentiation. Built-ins are `min`, `max`, `abs`,
`sqrt`, `exp`, `log`, `sin`, `cos`, `tanh`, `clamp`, `smoothstep`, and `pi`.
There are no assignments, arrays, arbitrary code, or dynamic property
indexing.

The event scope can include `t`, `dt`, `iter`, and `residual`, plus:

- `node('id').P`, `.T`, `.rho`; real-fluid nodes may also expose `.h` and `.quality`
- `branch('id').mdot`
- `solid('id').T`
- `reg('name')` or a register as a bare identifier

Fixed scope names win over colliding bare register names; use `reg('t')` to
read a register named `t`. Unknown identifiers, ids, registers, or properties
are errors.

## Lifecycle Rules and Stopping

```json
{
  "registers": { "accepted": 0 },
  "logic": [
    {
      "id": "stop-after-five",
      "on": "stepAccepted",
      "when": "accepted >= 4",
      "set": { "accepted": "accepted + 1" },
      "stop": true,
      "reason": "accepted-step budget reached"
    }
  ]
}
```

Rule events are `init`, `stepStart`, `stepAccepted` (the default),
`stepRejected`, `converged`, and `solveEnd`. Rules run in declaration order.
All right-hand sides in one rule see that rule's pre-assignment state and are committed together. Later rules at the same event see earlier rules' writes.

For fixed stepping, every candidate is marched and `stepAccepted` fires after the state is recorded. For adaptive stepping, `stepStart` fires for every trial. Its writes are speculative. Rejection restores the pre-trial registers, and then `stepRejected` fires against the last accepted physical state. Only `stepAccepted` observes and updates persistent accepted state. A forced accept at `dtMin` is accepted, not rejected.

When a fired rule has `stop: true`, the solver exits at the next safe point.
Results set `userTerminated`, include `terminationReason`, and contain only the accepted trajectory. A `stepAccepted` stop includes that step, while a `stepRejected` stop ends at the previous accepted state. `solveEnd` still fires. Steady solves use `stepAccepted` for iteration progress, while transient events carry the timing semantics above.

## Controllers

Controllers are transient-only. Two types are supported:

### PID (`type: "pid"`)

Runs on `stepAccepted` (default):

```json
{
  "controllers": [
    {
      "id": "flow-control",
      "type": "pid",
      "sense": { "kind": "branch", "id": "outlet", "quantity": "massFlow" },
      "setpoint": 0.1,
      "gains": { "kp": 0.5, "ki": 0.2, "kd": 0 },
      "output": { "kind": "flowRate", "id": "source" },
      "limits": { "min": 0, "max": 0.2 },
      "initialOutput": 0.05
    }
  ]
}
```

Node senses are `pressure`, `temperature`, or `density`, and branch sense is `massFlow`. Targets are `valvePosition` on a valve, `flowRate` on a flowSource, `boundaryPressure` or `boundaryTemperature` on a boundary node, and `heatInput` on a fluid or solid node. The law is `u = kp e + ki integral(e dt) + kd de/dt`, with backward-Euler integration, zero derivative on first execution, and optional output clamping. There is no anti-windup. `initialOutput` is clamped and applied at t=0, so it affects the first step. Later outputs are computed from an accepted state and affect the next step. Once written, an override wins over a configured schedule.

### Register follower (`type: "register"`)

Runs on `stepStart` (default), after logic `stepStart` rules and before the
candidate solve. Copies a named register value directly to an actuation target
(bang-bang or scheduled actuation from logic):

```json
{
  "controllers": [
    {
      "id": "ventActuator",
      "type": "register",
      "register": "ventOpen",
      "output": { "kind": "valvePosition", "id": "vent" },
      "limits": { "min": 0, "max": 1 }
    }
  ]
}
```

Pair with logic rules on `stepStart` that set the register from hysteresis
conditions (e.g. open when `node('tank').P > P_high`, close when below
`P_low`).

Final outputs are returned as `finalControllerOutputs`.

## Fluid Scope and Forward Compatibility

User component args expose evaluated scalar state plus a branch-scoped, class-agnostic fluid accessor for that branch's continuum. In a multi-fluid network the accessor is the named fluid assigned to the branch endpoints. Do not assume an implicit global fluid or encode access to internal fluid classes. Saved component source does not change when a branch is retargeted onto another same-class continuum.

## Security Model

The expression language is parsed and evaluated without `eval` and only sees
the supplied scope. User components run in a locked-down Rhai engine: no
file-system, network or module access (`import` and `eval` are disabled), no
clock or random source (evaluation is deterministic), `print`/`debug` output is
discarded, and every call is bounded (1,000,000 operations, call depth 32,
expression depth 64, strings up to 4 KiB, arrays up to 4,096 elements, maps up
to 256 entries, source up to 256 KiB). A runaway loop therefore fails with an
`evaluate` `UserCodeError` instead of hanging the solve. Because the sandbox
has no ambient capabilities, the only effect a component can have is the
number it returns; it is still code that decides your physics, so review and
version it like any other model input. The local server binds loopback by
default. It blocks path traversal and symlink escapes for both library
discovery and static files. It restricts writes to exclusive creation of
slug-named component files with a size-capped, time-limited request body. If
the server is bound to a non-loopback interface, the creation endpoint is
disabled unless `ALLOW_REMOTE_WRITES=1` is set.
