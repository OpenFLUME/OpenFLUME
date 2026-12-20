# Parameter bindings, convection models and solid property models

Three inspector features go beyond plain numeric fields:

1. Formula bindings: geometry-like fields may hold `{ "expr": "…" }` in place of a literal SI number.
2. Convection heat-transfer models: constant h, named correlations, or a custom h equation on convection conductors.
3. Solid property models: cp and conduction k as constants, built-in materials, temperature tables, temperature equations or time tables.

All three are plain data in the network config. They round-trip through `.fn` and JSON unchanged, and every edit in the inspector is one undoable change.

## 1. Formula bindings (`{ "expr": "…" }`)

Selected geometry-like fields accept a formula object in place of a literal
number:

```json
{
  "id": "c1",
  "from": "w1",
  "to": "f1",
  "type": {
    "kind": "convection",
    "h": 1000,
    "area": { "expr": "pipe('b_in').surfaceArea" }
  }
}
```

In the inspector, type a formula into any formula-capable field, with or without a leading `=`, for example `=pipe('seg1').surfaceArea`. A plain number stays a literal in the display unit. Click **f(x)** beside the field to browse the model values and functions you can use; the one you pick is inserted at the caret with the formula syntax added. A bound field shows its resolved value in the current display unit (`→ 0.152 m²`). Errors such as a parse error, an unknown id, a dependency cycle or non-positive geometry show inline, and the formula is kept. **Use resolved value** replaces the formula with its current number.

### Editing a formula

- Autocomplete opens as you type a formula, or with `Ctrl+Space`. It offers accessors, helpers and builtins at the top level, ids inside `pipe('…')`-style calls, and properties after a dot. `↑` and `↓` move, `Enter` or `Tab` accepts.
- Below the field, each model reference in the formula shows as a chip (`b_in · surfaceArea`). A reference that does not match the model, such as a renamed id, shows as a red chip. The source and the inline error are kept, and the field still edits normally.
- `Backspace` or `Delete` next to a model reference removes the whole reference.

### Semantics

- Formulas use the [expression language](usercode.md#registers-and-expressions) of logic rules, which has its own parser and no `eval`. Values are in SI units.
- They are resolved once against the static model when validation or a solve starts, never inside a Newton iteration or transient step, so a binding cannot feed solver state back into the Jacobian. There is no `t`, no P, T or ṁ state, and no schedule access in scope.
- The solver receives an immutable resolved clone. Your model keeps the formula objects.

### Static scope

| Accessor           | Properties (all SI)                                                                                     |
| ------------------ | ------------------------------------------------------------------------------------------------------- |
| `pipe('id')`       | `length`, `diameter`, `roughness`, `elevationChange?`, `area`, `volume`, `surfaceArea`                  |
| `heatedPipe('id')` | pipe set plus `ua`, `wallTemperature`                                                                   |
| `bend('id')`       | `diameter`, `angle`, `rOverD`, `roughness?`, `area`                                                     |
| `branch('id')`     | the component's stored numeric properties (any branch type; no derived values)                          |
| `node('id')`       | `volume?`, `pressure?`, `temperature?`, `heatInput?`, `position.{x,y,z}?`, `z?` (alias of `position.z`) |
| `conductor('id')`  | stored numeric fields (`area`, `length`, `h?`, `correlation.diameter`, …)                               |
| `solid('id')`      | `mass?`, `temperature`, `heatInput?`, `position.{x,y,z}?`                                               |
| `reg('name')`      | initial register values (logic-rule writes during a solve are not visible)                              |

Helpers: `circleArea(d)`, `circleDiameter(a)`, `cylinderVolume(L, d)`,
`cylinderArea(L, d)`, plus the expression builtins (`min`, `max`, `sqrt`,
`exp`, `log`, …, `pi`). Ids must be string literals: `pipe('seg1')`, never
`pipe(name)`.

### Bindable fields

Fluid-node `pressure`/`temperature`/`volume`/`heatInput`; solid-node
`temperature`/`mass`/`heatInput`; every fluid/solid physical-coordinate axis
`position.{x,y,z}`; `pipe`/`heatedPipe` `length`/`diameter`/`roughness`/
`elevationChange` (+ `ua`/`wallTemperature` on heated pipes); `bend`
`diameter`/`rOverD`/`roughness`; `orifice` `area`/`cd`;
`valve` `area`/`cd`/`position`/`leakage`; `checkValve` `area`/`cd`;
`dynamicCheckValve` `area`/`cd`/`discArea`/`mass`/`springRate`/`preload`/
`damping`/`stroke`/`initialPosition`/`leakage`; `reliefValve` `crackPressure`/
`fullOpenPressure`/`area`/`cd`; `cavitatingVenturi` `throatArea`/`cd`/
`recoveryFactor`; `areaChange` `areaIn`/`areaOut`; `flowSource` `massFlow`;
`regulator` `setPressure`/`maxCdA`; `customResistance` `area`/`diameter`;
`userComponent` `area`; `resistance` `k`/`area`; `rectChannel` `width`/
`height`/`length`/`roughness`/`elevationChange`; `capillaryChannel` `width`/
`height`/`length`/`elevationChange`/`contactAngle` (+ `Top`/`Bottom`/`Sides`)/
`surfaceTension`/`capillaryPressure`/`gasViscosity`/`initialFill`; `heatExchanger`
`ua`/`k`/`area`; `pump` `ratedSpeed`/`speed`/`efficiency`/`lockedRotorK`/`lockedRotorArea`; `injector` `area`/`cd`; `nozzle`
`throatArea`/`areaRatio`/`dischargeCoefficient`/`thrustEfficiency`; `turbine`
`speed`/`designMassFlow`/`designInletPressure`/`designInletTemperature`/
`designPressureRatio`/`nozzleArea`/`dischargeCoefficient`/`efficiency`/
`meanDiameter`/`designVelocityRatio`; `compressor` `speed`; shaft
`speed`/`inertia`/`frictionTorque`/`damping`/`motorTorque`; `fuelAir` junction
`model.fuelFlow`; conductor `area` (all kinds),
conduction `length`, convection `h`, radiation `emissivity`/`viewFactor`,
every numeric `heatPipe` field (lengths, diameters, wall and wick properties,
`tiltAngle`, `nucleationRadius`, `count`), every numeric `thermoelectric`
field (`seebeck`, `resistance`, `conductance`, the four ratings, `current`,
`count`), solid-node `phaseChange.meltingTemperature`/`latentHeat`/
`meltingRange`, and
numeric convection-correlation fields (`diameter`, `flowArea`, `axialPosition`,
`inletLiquidReynolds`, `segmentLength`, `frontEnergyFactor`,
`rewetHysteresisOffsetK`). Geometry derivation runs after coordinate
formulas resolve. Schedules, controller values, material properties, enum
keys, turbomachine maps and runtime expressions cannot be bound. Interface fields and node
`compliance` are plain numbers and cannot be bound either. A bound `volume`
resolves once, before the solve, so it cannot follow `t`; a node volume that
varies in time comes from `compliance` and interfaces.

Formulas may reference other bound fields; a dependency cycle is an error. Formula-bound fields cannot be sweep targets directly;
sweep the referenced literal field instead.

## 2. Convection heat-transfer models

A convection conductor is `Q = h·A·(T_solid − T_fluid)`. The **Heat-transfer model** selector in the inspector chooses how `h` is obtained:

| Model                              | `correlation.model`                       | What it is                                                                                                                                              |
| ---------------------------------- | ----------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Specified h (constant or equation) | _(no `correlation` block, or `"custom"`)_ | You supply h (the default).                                                                                                                             |
| Dittus–Boelter                     | `"dittusBoelter"`                         | Single-phase turbulent forced convection, Nu = 0.023·Re^0.8·Pr^0.4.                                                                                     |
| Miropolskii film boiling           | `"miropolskii"`                           | Film boiling with quality/density-ratio correction; DB fallback when single-phase.                                                                      |
| Darr–Hartwig chilldown             | `"darrHartwig"`                           | LH₂ chilldown regime map (NB/TB/FB); needs `axialPosition`.                                                                                             |
| TT-WF chilldown                    | `"ttWf"`                                  | Proposed two-temperature/wetted-fraction closure; needs `axialPosition` + `segmentLength`, transient mode, and a solid wall endpoint with thermal mass. |

The block lives inside the conductor's `type` object, beside `area`:

```json
{
  "kind": "convection",
  "area": 0.01,
  "correlation": {
    "model": "dittusBoelter",
    "diameter": 0.03,
    "flowArea": 7.07e-4
  }
}
```

Without a `correlation` block the conductor uses its constant `h`. With one, `h` is optional.

When a named correlation is active, `h` is the fallback floor, used when the correlation cannot evaluate. With no `h`, the floor is 5 W/(m²·K). The inspector shows the geometry inputs the model needs: `diameter` (required for the named models), optional `flowArea` (defaults to π·D²/4; `G = ½·Σ|ṁ|/flowArea` at the fluid node), and `axialPosition` (distance from the pipe inlet; required to run Darr–Hartwig or TT-WF, including when those models are selected later in a sweep). The inspector shows this field for every correlation so `z` can be set before a sweep. If it is unset and the connected pipes form a unique simple path with physical `position` coordinates, validation fills it from that path: solid `position.x − origin.x` when both exist, otherwise the fluid-node station. A tee or other non-unique graph is not guessed. Diameter and flow area are formula-bindable.

The inspector shows whether a model suits the conductor. The named models require the `realFluid` fluid model. Darr–Hartwig's fit envelope is LH₂ vertical upflow. TT-WF is research-status and transient-only. Validation reports any invalid combination.

### Specified h: constant or equation

**Specified h (constant or equation)** has one input box that accepts all three forms below. What the equation reads decides which form you get:

| Typed                                                                         | Stored as                                      | Evaluated                    |
| ----------------------------------------------------------------------------- | ---------------------------------------------- | ---------------------------- |
| `100`                                                                         | `h: 100`                                       | never (it is the value)      |
| an equation over the model, e.g. `reg('hScale') * 50`                         | `h: { expr }`                                  | once before each solve (§1)  |
| an equation over the local flow state, e.g. `0.023 * Re^0.8 * Pr^0.4 * k / D` | `correlation: { model: "custom", expression }` | by the solver, per h refresh |

An equation is treated as the runtime kind when it reads at least one identifier of the scope below and nothing from the model scope. Anything else is a static binding, including a mixed or misspelled equation. So an unresolvable name is reported as a binding error and never falls back to the h floor in silence. Writing an equation clears the stored `h`, so the box is the only place h comes from; use `max(…)` for a floor of your own.

### Runtime h equation scope

`model: "custom"` compiles `correlation.expression` once per solve and refreshes h at the start of each attempt and at each outer iteration, under-relaxed by 0.5 and frozen inside the inner Newton loop, like the named models:

```json
"correlation": {
  "model": "custom",
  "expression": "0.023 * (G * D / mu)^0.8 * (cp * mu / k)^0.4 * k / D",
  "diameter": 0.03,
  "params": { "scale": 1.0 }
}
```

Scope (all SI): `t`, `Tf`, `Tw`, `P`, `G`, `D`, `area`, `flowArea`, `rho`,
`mu`, `k`, `cp`, `Pr`, `Re`, `quality`, `param('name')` / `params.name`, plus
the builtins. Fluid-dependent identifiers exist only when the fluid model
carries them. Fluid models without `k` have no `Pr`, and an expression that
needs a missing quantity falls back to the floor. `custom` does not require
`realFluid` when it uses only generic quantities.
`params` is a JSON object of finite numbers, validated as you type.

## 3. Solid property models (cp and conduction k)

Solid-node `cp` and conduction-conductor `k` have five modes in the inspector:

| Mode                 | Schema shape                                    | Notes                                                                                                                                                                              |
| -------------------- | ----------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Constant             | `500`                                           | A fixed value.                                                                                                                                                                     |
| Material             | `{ "material": "ofhc-copper" }`                 | Named preset (OFHC copper, GRCop-84, Al 6061-T6, stainless 304/316, Inconel 718, PTFE, G-10 CR); the inspector shows its source, validity range and caveats.      |
| Temperature table    | `{ "table": [[T, v], …] }`                      | Piecewise-linear in T (K), clamped outside the knot range; ≥ 2 points, strictly increasing positive T, positive values.                                                            |
| Temperature equation | `{ "expression": "…", "tRange": [Tmin, Tmax] }` | Safe expression with `T` [K] in scope; sampled once over `tRange` into the canonical piecewise-linear curve (exact solver integration thereafter).                                 |
| Time table           | `{ "timeTable": [[t, v], …] }`                  | Piecewise-linear in time [s]; **transient only**, as the value is frozen at each accepted step's endpoint time (backward Euler); steady solves reject time tables.                 |

Switching mode seeds the new mode from the current value and is one undo step. Validation errors show inline.

## Saving

All of the above is ordinary config JSON. The `.fn` format carries `{ "expr": … }`, `correlation` blocks and the solid property objects verbatim, and JSON save and load is lossless.
