# CoolProp HEOS fluid catalogue

Real fluids are served by `openflume-heos`, a pure-Rust implementation of
CoolProp's Helmholtz-energy (HEOS) backend for pure and pseudo-pure fluids
(see [Architecture](architecture.md#provenance-of-the-rust-port) for how it is
verified against CoolProp). The real-fluid picker and config validation are
driven by a **static catalogue** of every fluid in that backend: 124 fluids at
CoolProp 7.2.1dev. The catalogue lives in
`crates/core/src/fluids/catalogue_data.rs` (a committed, generated file) and is
queried through `openflume_core::fluids` (`canonicalize_fluid_name`,
`get_fluid_catalogue_entry`, `is_catalogue_fluid`, `fluid_has_viscosity_model`,
`fluid_has_conductivity_model`). `openflume fluids list` prints it, and
`openflume-heos` exposes the same list as `openflume_heos::catalogue()` (the
two have the same 124 canonical names).

## Why a static catalogue instead of probing at runtime

Whether a fluid is supported, and whether it has transport models, must be
answerable without constructing an equation of state: parsing or validating a
config is synchronous, side-effect free and independent of the EOS backend.
The catalogue is therefore data, not a runtime probe:

- The catalogue was generated **offline** from CoolProp's `fluids_list` plus
  per-fluid `CAS`, `aliases` and `pure` strings, with transport-model
  availability probed once per fluid by flashing a state and asking for the
  viscosity and conductivity (`yes`, `no`, or `unknown` when no probe state
  flashed). The probe ran in an isolated process per fluid because the
  WebAssembly build the catalogue was first generated from could abort its heap
  on some fluids; that is no longer a concern for the Rust backend, which
  returns typed errors (`HeosError::NoModel` for a transport model that does not
  exist).
- Runtime code (validation, the Setup fluid picker, the solver) reads only the
  generated table. `validate_network` never needs a real-fluid model to be
  built (pinned by `crates/core/tests/fluid_catalogue.rs`, which also pins the
  count of 124, the sort order, the landmark fluids, the alias rules and the
  curated favourites).
- The generated file is committed; the generator
  (`tools/typescript-reference/overlay/scripts/rust-port/gen-fluid-catalogue.ts`) read the catalogue of the
  TypeScript implementation. It is a one-way provenance record, not a build
  step. If the fluid set ever changes (a CoolProp update of
  `crates/heos/data/fluids.bin`), regenerate the data from
  `openflume_heos::catalogue()` and review the diff.

## Catalogue entry

| field                                            | meaning                                                                                                 |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------- |
| `name`                                           | canonical HEOS name (exactly as in `fluids_list`)                                                       |
| `cas`                                            | CAS registry number, or `*.PPF` pseudo-pure identifier                                                  |
| `pure`                                           | `true` pure fluid; `false` pseudo-pure mixture (Air, R404A, R407C, R410A, R507A, SES36)                 |
| `aliases`                                        | CoolProp-registered aliases (e.g. Water → `water, WATER, H2O, h2o, R718`)                               |
| `transport.viscosity` / `transport.conductivity` | `'yes'` model confirmed at generation time, `'no'` confirmed absent, `'unknown'` no probe state flashed |

Scope is deliberately HEOS-only: no INCOMP fluids, no REFPROP-only names, and
no arbitrary mixture strings (`"Water[0.5]&Ammonia[0.5]"` is rejected).

## Validation semantics (`openflume_core::validate`, `fluid_spec`)

1. **Unknown name** (not a canonical name or unambiguous alias) → error: _"… is not a CoolProp HEOS fluid."_ The Setup fluid picker renders such a saved value as a visible invalid option instead of silently reverting.
2. **Catalogue fluid without a viscosity model** (`'no'`/`'unknown'`) → error. The solver would otherwise silently run with zero transport (no Darcy friction, no convection). These fluids remain **discoverable** in the picker, marked _"⚠ no transport model"_.
   - **Exception:** the curated favorites (`SUPPORTED_REAL_FLUIDS`, the historical 9-fluid allowlist) are grandfathered. NitrousOxide is the only favorite without a transport model, and its inviscid-limit behavior is long-standing and covered by existing tests.
3. **Missing conductivity only** (viscosity present) → allowed. Convection correlations already fall back when `k` is unavailable. The picker notes it.

## Curated favorites

The picker floats nine fluids to the top of the list, the historical allowlist
that predates the generated catalogue:

| Favorite        | Typical use                                                       |
| --------------- | ----------------------------------------------------------------- |
| `Nitrogen`      | Cryogenic transfer, chilldown, pressurant                         |
| `Oxygen`        | LOX feed systems                                                  |
| `Hydrogen`      | LH₂ feed systems (normal-H₂ equilibrium)                          |
| `ParaHydrogen`  | LH₂ at cryogenic temperatures, where the ortho/para split matters |
| `Helium`        | Pressurant and purge gas                                          |
| `Methane`       | LNG / LCH₄ feed systems                                           |
| `CarbonDioxide` | Supercritical loops, blowdown cases                               |
| `Water`         | Process and coolant loops above the analytic-EOS range            |
| `NitrousOxide`  | Monopropellant and hybrid oxidizer                                |

These are a display and validation convenience, not a capability boundary: any
of the 124 catalogue fluids may be selected. `NitrousOxide` is the one favorite
with no transport model (see validation semantics above).

`SUPPORTED_REAL_FLUIDS` remains exported (backward compatible) as exactly this
list, an alias of `CURATED_REAL_FLUIDS`; every one of the 124 canonical names is accepted.

## Alias canonicalization (`fluids::catalogue`)

`canonicalize_fluid_name(input)` resolves, in order: exact canonical name → exact registered alias → case-insensitive match **only when globally unique**. Ambiguous aliases (a string registered for two fluids) are excluded from the index on first use, so resolution is deterministic and never guesses. The `HEOS::` prefix that CoolProp-style names carry is accepted by `openflume-heos` (`Fluid::by_name`).

## Known data issues

- Two catalogue entries (`Dichloroethane`, `R1336mzz(E)`) list aliases that contain commas (for example `1,2-dichloroethane`) as comma-split fragments (`"1"`, `"2-dichloroethane"`). The fragment `"1"` is ambiguous between the two fluids and is therefore excluded from the alias index, so these two registered aliases do not resolve; the canonical names (and, case-insensitively, the other aliases) do. The `openflume-heos` catalogue lists them whole. This is a defect of the generated table, recorded here rather than fixed in this documentation pass.
- `MethylOleate` is flagged `unknown` for both transport models in the generated table, while `openflume-heos` reports `No`. Validation treats `unknown` as absent, so the behaviour is the same.

## Checking and regenerating

```sh
openflume fluids list                                  # the catalogue the CLI sees (124 lines)
cargo test -p openflume-core --test fluid_catalogue    # the pinned expectations
cargo test -p openflume-heos --test reference_key      # key fluids against the CoolProp reference tables
cargo test -p openflume-heos --features scientific --test reference_all   # every fluid
```

After a change to the embedded fluid data (`crates/heos/data/fluids.bin`, packed by `scripts/rust-port/heos-pack-fluids.mjs`), regenerate the catalogue table, review the diff (new fluids, changed transport flags), and update the pinned expectations in `crates/core/tests/fluid_catalogue.rs` if the fluid set changed.
