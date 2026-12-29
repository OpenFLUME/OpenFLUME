# Test tiers

The test suite has three tiers. Membership is declared in the code, so it is
reviewable:

- **Fast tier.** `cargo test` builds the default members (`openflume-heos`,
  `openflume-core`, `openflume-validation`, `openflume-cli`) and runs every
  target that is not gated or ignored. It is the pull-request gate.
- **Scientific targets.** A test file declared in its crate's `Cargo.toml`
  with `required-features = ["scientific"]` is built and run only with
  `--features scientific`.
- **Slow cases.** A single test in any target marked
  `#[ignore = "slow: <reason>"]` runs only with `-- --include-ignored`.

No tier weakens a physics assertion. The opt-in tiers hold the expensive
solves.

## Run them

```bash
cargo test                                                          # fast tier
cargo test --workspace --features scientific                        # + scientific targets
cargo test --workspace --features scientific -- --include-ignored   # + slow cases: everything
cargo test -p openflume-core --features scientific --test benchmarks  # one target
cargo test --release -p openflume-validation --features scientific --test reports -- --include-ignored   # slow report regenerations
cargo run --release -p openflume-validation --bin openflume-report -- check   # every report against docs/validation
```

The test profile builds with `opt-level = 2`. Timings below are for that
profile unless they say release.

The fast tier covers the schema, decoding, validation, components, solvers,
the text format, the goldens, the shipped-example solves, the CLI and its
local server, and the validation crate's data and metric tests.

`openflume-report check` regenerates every validation report into a scratch
directory and compares it with `docs/validation`: numbers within 1e-6
relative or one unit of the last printed digit, everything else identical.
`--quick` skips the slow reports (combustion, MRS, chilldown). It generates
the reports in parallel, the slow ones first, and prints them in list order;
the full check takes about 3.5 min on an 18-core M-series Mac.

## Scientific targets

| Crate | Targets | What they cover |
| --- | --- | --- |
| `openflume-core` | `closure_params`, `diagnostics`, `correlations`, `chilldown_local_tsat`, `dar_hartwig`, `tt_wf`, `tt_wf_network`, `fluid_front`, `physics_golden`, `benchmarks` | Closure parameters and correlations on live real fluids, the chilldown diagnostics baseline, the Darr–Hartwig, TT-WF and fluid-front machinery, the GFSSP and SINDA/FLUINT code-to-code benchmarks, physics goldens |
| `openflume-core` | `real_fluid`, `state_ph_dual`, `property_derivatives`, `two_phase_props`, `two_phase_flow`, `two_phase_momentum`, `natural_circulation`, `multi_fluid_real`, `cavitating_venturi`, `analytic_jacobian`, `tabular_vs_heos` | The real-fluid adapter and its derivatives, the homogeneous two-phase path (boiling-pot staircases, supercritical-to-subcritical blowdown), natural circulation, multi-fluid networks, the cavitating-venturi closure, analytic Jacobians, the tabular backend against HEOS |
| `openflume-heos` | `reference_all`, `incomp_reference`, `tabular_accuracy` | Every catalog fluid against the CoolProp reference tables (the key fluids run in the fast tier as `reference_key`), the incompressible coolants against native CoolProp, the tabular backend's accuracy against HEOS |
| `openflume-validation` | `cavitation_hord`, `choked_flow`, `microfluidics`, `tank_self_pressurization`, `mixture_tank`, `chill_sensitivity_ensemble`, `reports` | The experimental-data cases (Hord LH₂ venturi cavitation, NASA critical flow, the microfluidic networks, the NASA LH₂ tank), the mixture ullage against its RK4 reference, the chilldown perturbation statistics, and the quick report regenerations |

The `Cargo.toml` files are the authoritative list.

## Slow cases

| Case | Cost | What it covers |
| --- | --- | --- |
| `openflume-core` `tests/examples_golden.rs`: `cryogenic-line-cooldown`, `lox-rp-1-thruster-transient-startup` | 2.7 s and 8 s in release | The two longest shipped-example transients against the 0.4.1 goldens |
| `openflume-cli` `tests/cli.rs`: the example transients | seconds | Every example through the command line |
| `openflume-validation` `tests/reports.rs`: `combustion` | about 50 s | Regenerates the combustion report and compares it with `docs/validation` |
| `openflume-validation` `tests/reports.rs`: `chilldown` | about 6 min on 8 threads | Regenerates the NBS 9264 chilldown report (about 170 solves on a thread pool) |
| `openflume-validation` `tests/reports.rs`: `mrs` | minutes | Regenerates the Shuttle Modular Radiator System report |

Each report regeneration is one long computation on the generator's thread
pool. A solve that exceeds its wall-time limit stops cooperatively and is
reported as a stopped row with its partial histories; a solver error or panic
is a `failed` row. Run them in release mode.

## In CI

- `.github/workflows/ci.yml`: the fast tier on Linux, macOS and Windows for
  every pull request and push.
- `.github/workflows/scientific.yml`: the scientific tier on pull requests
  that touch `crates/core`, `crates/heos`, `crates/validation`, `examples`,
  `validation` or the Cargo manifests; with `--include-ignored` on every push
  to main, weekly and on demand.
- `.github/workflows/validation-reports.yml`: `check --quick` on the default
  backend and `check --quick --backend heos --against-default` on pull
  requests that touch the validation, core or heos crates; the full checks
  and the slow report tests weekly.

## Developer tools

`tests/mixture_pure_limit.rs` checks every component kind at a `realMixture`
node against the pure fluid. Its passing cases run in the fast tier, and the
two-phase cases that take 5 s or more are ignored as slow; the two that take
about 300 s belong to the feature below. The
`openflume-core` feature `pure-limit` adds the known failures, as ignored
cases, those two cases and the matrix of
[docs/dev/mixture-pure-limit.md](https://github.com/OpenFLUME/OpenFLUME/blob/main/docs/dev/mixture-pure-limit.md),
which belong to no tier. Run every ignored case, slow and failing, with
`cargo test --release -p openflume-core --features pure-limit --test mixture_pure_limit -- --ignored --skip pure_limit_matrix`,
and print the matrix, about six minutes, with
`cargo test --release -p openflume-core --features pure-limit --test mixture_pure_limit -- --ignored pure_limit_matrix --nocapture`.

These are examples in `openflume-validation`, run by hand:

- `cargo run --release -p openflume-validation --example chilldown_baseline -- --n=3,4,6`:
  the chilldown baseline sweep, saturated and subcooled.
- `--example chill_sensitivity`: the chilldown perturbation study.
- `--example transient_perf`: per-step timing and attribution counters for
  any transient model.
- `--example compare_transient`: element-by-element comparison of two saved
  results.
