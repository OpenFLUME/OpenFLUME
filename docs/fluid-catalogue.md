# CoolProp HEOS fluid catalog

Real fluids are evaluated by `openflume-heos`, a Rust implementation of
CoolProp's Helmholtz-energy (HEOS) backend for pure and pseudo-pure fluids. It
is checked against reference tables generated from CoolProp; the
[verification record](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/verification-record.md)
gives the bars. The real-fluid picker and config validation read a static
catalog of every fluid in that backend: 124 fluids at CoolProp 7.2.1dev. The
catalog is the committed, generated file
`crates/core/src/fluids/catalogue_data.rs`, queried through
`openflume_core::fluids` (`canonicalize_fluid_name`,
`get_fluid_catalogue_entry`, `is_catalogue_fluid`, `fluid_has_viscosity_model`,
`fluid_has_conductivity_model`). `openflume fluids list` prints it, and
`openflume_heos::catalogue()` returns the same 124 canonical names.

CoolProp's incompressible coolants (`INCOMP::`) are a separate model,
`incompCoolant`; `openflume fluids list --incomp` lists them.

## Why the catalog is static

Parsing and validating a config must not construct an equation of state. It is
synchronous, free of side effects and independent of the EOS backend. So
whether a fluid exists, and whether it has transport models, is data:

- The catalog was generated offline from CoolProp's `fluids_list` and the
  per-fluid `CAS`, `aliases` and `pure` strings. Transport-model availability
  was probed once per fluid by flashing a state and asking for the viscosity
  and conductivity: `yes`, `no`, or `unknown` when no probe state flashed.
- Validation, the fluid picker in Setup and the solver read only the generated
  table. `validate_network` never builds a real-fluid model.
  `crates/core/tests/fluid_catalogue.rs` checks this, along with the count of
  124, the sort order, landmark fluids, the alias rules and the curated
  favorites.
- If the fluid set changes with a CoolProp update of
  `crates/heos/data/fluids.bin`, regenerate the table from
  `openflume_heos::catalogue()` and review the diff.

## Catalog entry

| field                                            | meaning                                                                                                 |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------- |
| `name`                                           | canonical HEOS name (exactly as in `fluids_list`)                                                       |
| `cas`                                            | CAS registry number, or `*.PPF` pseudo-pure identifier                                                  |
| `pure`                                           | `true` pure fluid; `false` pseudo-pure mixture (Air, R404A, R407C, R410A, R507A, SES36)                 |
| `aliases`                                        | CoolProp-registered aliases (e.g. Water → `water, WATER, H2O, h2o, R718`)                               |
| `transport.viscosity` / `transport.conductivity` | `'yes'` model confirmed at generation time, `'no'` confirmed absent, `'unknown'` no probe state flashed |

The catalog holds HEOS fluids only: no REFPROP-only names and no mixture
strings (`"Water[0.5]&Ammonia[0.5]"` is rejected).

## Validation (`openflume_core::validate`, `fluid_spec`)

1. An unknown name, one that is neither a canonical name nor an unambiguous alias, is an error: _"… is not a CoolProp HEOS fluid."_ The fluid picker shows such a saved value as an invalid option and keeps it.
2. A catalog fluid without a viscosity model (`'no'` or `'unknown'`) is an error, because the solver would run with zero transport: no Darcy friction and no convection. These fluids stay in the picker, marked with a warning icon and _no transport model_. The curated favorites are exempt; each of them has both transport models.
3. A fluid with viscosity but no conductivity model is allowed. Convection correlations fall back when `k` is unavailable. The picker gives these fluids the same _no transport model_ mark.

## Curated favorites

The picker lists nine fluids first:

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

Any of the 124 fluids may be selected; the favorites only change the order and
the transport-model exemption above. In code the list is
`CURATED_REAL_FLUIDS`, also exported as `SUPPORTED_REAL_FLUIDS`.

## Alias canonicalization (`fluids::catalogue`)

`canonicalize_fluid_name(input)` resolves, in order: exact canonical name, exact registered alias, then a case-insensitive match only when it is globally unique. An alias registered for two fluids is left out of the index, so resolution is deterministic and never guesses. `openflume-heos` (`Fluid::by_name`) also accepts the `HEOS::` prefix of CoolProp-style names.

## Known data issues

- Two entries, `Dichloroethane` and `R1336mzz(E)`, list aliases that contain commas, such as `1,2-dichloroethane`, as comma-split fragments (`"1"`, `"2-dichloroethane"`). The fragment `"1"` is ambiguous between the two fluids and is left out of the alias index, so these aliases do not resolve. The canonical names and the other aliases do. The `openflume-heos` catalog lists the aliases whole.
- CoolProp has no transport models for `NitrousOxide`. `openflume-heos` adds the NISTIR 8209 models (user manual, section 5.4), and both catalogs mark them `yes`.
- `MethylOleate` is `unknown` for both transport models in the generated table, while `openflume-heos` reports `No`. Validation treats `unknown` as absent, so the behavior is the same.

## Checking and regenerating

```sh
openflume fluids list                                  # the catalog the CLI sees (124 lines)
cargo test -p openflume-core --test fluid_catalogue    # the pinned expectations
cargo test -p openflume-heos --test reference_key      # key fluids against the CoolProp reference tables
cargo test -p openflume-heos --features scientific --test reference_all   # every fluid
```

After a change to the embedded fluid data (`crates/heos/data/fluids.bin`), regenerate the catalog table, review the diff for new fluids and changed transport flags, and update the pinned expectations in `crates/core/tests/fluid_catalogue.rs` if the fluid set changed. The packer is described in [crates/heos/data/README.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/crates/heos/data/README.md).
