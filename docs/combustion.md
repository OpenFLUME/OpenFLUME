# Combustion: reacting junctions

A reacting junction (`junctions` in the network config) is a combustion
chamber solved inside the core Newton system. A `ceaTable` junction takes its
chamber properties from NASA CEA tables. A `fuelAir` junction is a gas-turbine
burner on the thermally perfect gas; see
[Fuel–air burners](#fuelair-burners).

Two shipped examples use it. **LOX/RP-1 thruster (combustor)**
(`examples/lox-rp-1-thruster-combustor.fn`) is the steady case.
**LOX/RP-1 thruster (transient startup)**
(`examples/lox-rp-1-thruster-transient-startup.fn`) has the same geometry and
thermal model, and ramps the propellant feed pressures from 100 psi to
1000 psi over 1 s, then holds for another second (see
[Transient reacting junctions](#transient-reacting-junctions)). The tests are
in `crates/core/tests/combustion.rs` (model, tables, dual derivatives,
junction validation, the steady thruster and the transient ramp) and
`crates/core/tests/examples_golden.rs` (both examples against their golden
results; the transient startup is a slow, `--include-ignored` case).

## The model

A reacting junction is an internal node where N reactant streams of unlike
fluids meet, react and leave as a single product-gas stream:

```
junctions: [{
  id: "mainCombustor",
  node: "chamber",                      // internal node on the product fluid
  inlets: [
    { branch: "loxInjector",  role: "oxidizer" },
    { branch: "fuelInjector", role: "fuel" },   // multiple branches per role sum
  ],
  model: { type: "ceaTable", propellants: "lox-rp1", efficiency: 0.9409 },
  productFluid: "gas",                  // named idealGas entry in fluids
}]
```

The junction node has three balances.

Mass is the ordinary nodal balance, `Σṁ = 0` (steady) or `Σṁ = d(ρV)/dt`
(transient, as on every internal node). Combustion conserves mass, so the
junction does not modify this row.

Momentum: each inlet branch evaluates its ΔP with the upstream (reactant)
density, and the junction back-pressures it through the shared nodal pressure
unknown. On inlet branches the harmonic-mean friction density and the
momentum-flux acceleration term are skipped, because the up- and downstream
densities belong to different substances.

Energy is the thermochemical closure

```
R = ( h_node − η · h(T0(Pc, O/F)) ) / h_ref
```

where `Pc` is the junction's pressure unknown, `O/F = ṁ_ox / ṁ_fuel` comes
from the inlet branch mass-flow unknowns, `T0` is the CEA adiabatic chamber
temperature, and `h(T) = cp·T` for the ideal-gas product.
`η = model.efficiency` applies to the enthalpy rise; in the rocket convention
`η = η_c*²`, and the shipped example uses `0.9409 = 0.97²`. `h_ref` is a
normalization frozen at the current outer state. It must not depend on the
unknowns, or the true derivative of the residual picks up a term that the
dual-number Jacobian does not carry.

The closure row and its exact derivatives (dual-number bilinear table
interpolation for `∂T0/∂Pc` and `∂T0/∂ṁ`) sit inside the monolithic Newton
system (`crates/core/src/solver/kernel.rs`). The strong feedback loop

```
Pc → injector ΔP → ṁ → O/F, gas flow → Pc
```

is therefore solved simultaneously. An outer fixed-point loop around it would
have a gain of about Pc/2ΔP_inj, above 1 for realistic injector stiffness, and
would diverge unless started at its own solution.

The Jacobian entries of the junction row are finite-difference patched
(`mark_fd`). The CEA table is only C0 across grid lines and clamped at its
edges, so a two-sided dual derivative disagrees with the one-sided behavior
of the scalar function at those kinks, for example when equal default
warm-start flows pin O/F at the table edge. The patch reproduces the pure
finite-difference Jacobian bit for bit for that row.

### Weak coupling: the property lag

The product gas parameters R, γ, μ and cp are weak functions of Pc and O/F.
They are Picard-lagged in the outer loop
(`crates/core/src/solver/step/outer_coupling.rs`). After each inner Newton
solve, the model is re-evaluated at the solved state and the named product
fluid's `IdealGas` instance is swapped through the fluid-assignment map. Two
rules keep the swap consistent:

- Temperature continuity. Swapping cp re-interprets every stored enthalpy
  (`h = cp·T`). The state maps and the inner Newton unknown vector are
  re-seeded so that temperature, and not enthalpy, is continuous across the
  swap.
- Settle criterion. An outer iterate may certify only when the largest
  relative parameter change in that iteration is below `1e-6`. A converged
  result is never reported against properties that moved after its residual
  was measured.

The `junctions` entry in the steady result carries a per-junction summary:
Pc, O/F, per-role and total mass flows, the full CEA gas state (including
CEA's own c* as a reference), and clamp flags.

## The CEA tables

`crates/core/src/combustion/cea_tables.rs` is generated offline by
`tools/build-cea-tables.py` (`python3 tools/build-cea-tables.py`; `--check`
byte-compares the committed file). The generator needs `pip install cea numpy`
once. CEA is never a runtime dependency. For each propellant pair the tables
hold chamber-equilibrium `T0`, `mw`, `γ_s`, `μ` and `c*` over a log-spaced Pc
grid and a linear O/F grid, assuming standard-state propellant injection (the
rocket convention).

Runtime lookups (`crates/core/src/combustion/combustion_gas.rs`) interpolate
bilinearly in `(ln Pc, O/F)`:

- `gamma` is CEA's isentropic exponent γ_s, which reproduces the equilibrium
  sound speed and nozzle expansion. It is not `cp_eq/cv_eq`.
- `R` and `cp` are derived from the interpolated `mw` and `γ`
  (`R = R_u/mw`, `cp = γ/(γ−1)·R`), so the returned state satisfies the
  ideal-gas relation exactly and is usable as an `IdealGas`.
- Out-of-range requests are clamped to the nearest edge, never extrapolated,
  and flagged. Mid-iteration values such as zero or negative flows or tiny
  pressures are floored, so the residual is always defined.

`crates/core/src/combustion/model.rs` wraps the lookup behind the
stream-generic `CombustionModel` interface. Roles are strings and mass flows
arrive as a per-role map, so other burner types (jet burners, afterburners,
ramjets) can be added as model types without changes to the solver.

## Validation snapshot

The converged junction solution of the shipped thruster is compared with a
formula-coupled twin. The twin has the same feed, nozzle and jacket plumbing,
but its chamber is an ordinary node fed by an imposed total mass flow, and
each propellant discharges through its orifice formula into a boundary
manifold node. The coupling closes through an outer iteration around repeated
solves. The twin gets the same CEA-matched gas properties (γ, R, cp) and
target chamber temperature (η·T0) as the converged junction, so the
comparison isolates the coupling method and the nozzle discretization.

Pc and the feed flows agree within about 1–2 %. The emergent c\* is below the
ideal 1-D CEA value in both formulations, because the discretized nozzle with
friction passes slightly more flow than the ideal choking relation (see
[Transonic discretization](#transonic-discretization)). The numbers and the
method are in the
[combustion report](validation/combustion-report.md#2-thruster-integral-quantities).

## Transient reacting junctions

The closure takes the place of a coupled-enthalpy energy row. That row exists
in the steady and the transient coupled-h system (`use_coupled_h_mode` in
`crates/core/src/solver/kernel.rs`). Steady solves always use it. Transient
solves use it for every analytic, non-real-fluid `kineticEnergy` network,
with or without junctions. A junction node in a transient network is
therefore solved as in steady, with one difference: its mass row carries a
`d(ρV)/dt` storage term like any other internal node, which needs
`node.volume` set. Validation enforces this.

The energy row stays algebraic, with no storage term. Chamber residence time
is of order milliseconds, far below any ramp rate a boundary schedule would
describe. The chamber still fills and drains through Pc, but it reaches its
instantaneous CEA equilibrium enthalpy without integrating a stored energy.
The transient startup example shows both: chamber pressure lags the feed
ramp (the mass row), while temperature against Pc stays on the steady CEA
curve at every instant (the energy closure).

Two settings matter when you run the closure in a transient:

- Exhaust boundary. A downstream boundary held at a fixed pressure is the
  usual steady treatment. At the low end of a wide feed-pressure ramp, 100 psi
  in the shipped example, sea-level ambient (101.3 kPa) is above the natural
  nozzle exit pressure and pushes a non-physical recompression into the last
  interior station. The example fixes the exhaust at 30 kPa, a high-altitude
  ambient. A sweep of the exhaust pressure showed that 30 kPa keeps the
  profile monotone at both ends of the ramp.
- Newton tolerance. The mass-storage row raises the noise floor of the raw,
  unscaled residual at some points along the ramp. With the steady example's
  `1e-8`, Newton grinds at that floor: one step took over 8 minutes in place
  of about 15 s, for no gain in accuracy. Outer-loop (Picard) convergence is
  certified separately through `maxDeltaT < fluidTol`, so a tighter Newton
  bar does not change it. The transient example uses `1e-7`.

## Fuel–air burners

A `fuelAir` junction burns a fuel flow `fuelFlow` (kg/s, formula-bindable)
of lower heating value `lowerHeatingValue` (J/kg) at efficiency `efficiency`
in the air reaching its node. Inlets have the role `air` and carry a
`thermallyPerfectGas` fluid, dry air or lean products; the node and
`productFluid` are a named `thermallyPerfectGas` entry. The single shipped
fuel is Jet-A (C₁₂H₂₃). The example is **Single-spool gas turbine (NASA
T-MATS maps)**; the tests are in `crates/core/tests/thermally_perfect_gas.rs`.

The fuel is a source at the node; nothing replaces the node's equations:

- mass: $\sum \dot m_\text{in} - \sum \dot m_\text{out} + \dot m_f = 0$;
- energy: $\sum \dot m_\text{in} h_\text{in} - \sum \dot m_\text{out} h + \dot m_f(\eta\,\text{LHV} + h_f) + Q = 0$.

Every $h$ is the sensible enthalpy of the thermally perfect gas, zero at
298.15 K for any composition, so the fuel's chemical energy enters as its
heating value and the products' enthalpy needs no formation term. The two
rows are the ordinary ones with one added constant each, so mass and energy
close to rounding, the Jacobian stays analytic, and the burner adds no
equation and no unknown. The product composition is the property lag: between
outer iterations the product fluid's `fuelAirRatio` is set from the solved
flows,

$$f = \frac{\sum_i \dot m_i f_i/(1 + f_i) + \dot m_f}{\sum_i \dot m_i/(1 + f_i)},$$

where $f_i$ is the ratio of each inlet's own fluid (0 for air), and a solve
certifies only once $f$ moves by less than $10^{-6}$ relative. Because the
energy unknown is $h$, a change of composition at fixed $h$ moves $T$ and
nothing else. A rich request is held at stoichiometric (0.068169 for Jet-A)
and reported as `clampedOf`.

Why not the `ceaTable` closure: that closure sets the chamber to an
adiabatic flame temperature from a table indexed by O/F and pressure, which
assumes standard-state reactants. A burner's product state depends mostly on
the compressor delivery enthalpy, which the energy row already carries; a
source term uses it directly and keeps the energy balance exact.

The junction summary reports the `air` and `fuel` flows, `mdotTotal`
(products), `fuelAirRatio`, and in `gas` the products' properties at the
solved temperature (`T0` is that temperature, `cstar` the constant-γ value).
A burner needs neither `kineticEnergy` nor a `volume` in steady mode. The
products are complete combustion: no dissociation, no CO, no unburnt fuel
below `efficiency` 1 (the unreleased heat is simply not added).

## Limitations

- A `ceaTable` junction needs `kineticEnergy`, steady or transient, because
  the closure lives in the coupled-enthalpy system. Validation rejects species transport,
  which that system does not support.
- Frozen composition downstream. The product is one constant-parameter ideal
  gas evaluated at chamber conditions, with no shifting equilibrium through
  the nozzle.
- Reactant inlet enthalpy is not a model input. The tables assume
  standard-state propellant injection, which is right for rockets and wrong
  for air-breathing burners, whose product state depends strongly on the air
  inlet enthalpy. The `CombustionModel` interface has the slot; the tables
  would need one more dimension.
- The product fluid of a `ceaTable` junction must be a named `idealGas`
  entry, because the property lag swaps its parameters.

## Transonic discretization

With throat-clustered stations, the exact-integral (central) quasi-1-D
compressible discretization has several exact roots near the sonic point.
Mass, momentum and energy conservation alone admit entropy-violating
combinations: discrete expansion shocks, where a subsonic donor jumps to a
supersonic downwind state away from the area minimum. On this example's grid
the central system converges readily, and onto such a root. From the authored
warm start, from a converged upwind solution and from an exact isentropic
seed, Newton lands on a state with a discrete expansion shock in the
convergent section, which the second-law audit flags as entropy-violating.
The basin of attraction belongs to the nonphysical root, so a converged,
residual-clean answer is wrong unless the audit is on.

The default momentum faces are limited upwind
(`settings.momentumFluxScheme: "upwind"`). Each compressible branch (ideal
gas, or real fluid with `kineticEnergy` on) carries one exit-face velocity,
built from the density of its upstream node plus a MUSCL/van Albada
slope-limited correction, and its momentum row advects the face velocities of
the feeding branches. This is GFSSP-style donor-cell advection with a
second-order limited reconstruction. The sensitivity of a momentum row to its
downwind density is bounded by grid-smooth increments, so the expansion-shock
roots do not exist and the transonic solve does not depend on the seed. This
example reaches the same physical root from the authored warm start, from an
exact isentropic profile and from the expansion-shock state. Liquids, real
fluids without `kineticEnergy`, species mixtures, junction-inlet branches and
chain entrances keep the exact central form bit for bit. The `"central"`
scheme is still selectable and is checked after the solve by a second-law
audit (`settings.transonicAdmissibility`; see
`crates/core/src/solver/admissibility.rs`).

The sonic cell remains first order. The crossing is smeared across the
segment bounding the throat, and the discretized nozzle passes a few percent
more flow than the ideal choking relation; the GFSSP verification cases
measure 2–6 %.

That choking bias is the largest error in the gas path. It is set at the
sonic cell and nowhere else, but it offsets the entire Mach profile, including
deep-subsonic barrel stations at M ≈ 0.16, which sit high by almost exactly
the mass-flow error. A large Mach deviation at the nozzle exit is mostly this
throat bias, and little of it accumulates cell by cell down the divergent
section. Two consequences:

- Grid resolution at the sonic cell is the lever. On a frictionless replica
  of the thruster contour, splitting only the two segments on either side of
  the throat four ways cuts the bias from 5.8 % to 1.4 %. Refining only there
  is no shortcut, though: the downstream Mach profile follows the truncation
  error of the divergent section and gets worse if that section stays coarse.
  Refine both.
- Switching the scheme by Mach number does not help. A blend toward `central`
  away from M ≈ 1 must keep upwind at the sonic cell, where the twin roots
  live, so it cannot touch the dominant term. The same holds for the choked
  duct cases in the compressible-flow report, which are subsonic throughout
  and choke at the exit cell.

Integral quantities are insensitive to the formulation: chamber pressure
varies by about 1 % and O/F by less than 0.1 %. The profile is monotone and
physical through the throat, and cold starts and heavily perturbed states
converge.
