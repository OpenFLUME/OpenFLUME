# Slow (opt-in) test suites: what a pull request does not cover

Some solver tests are expensive and are opt-in. This keeps the default suite fast without weakening any physics assertion. There are two mechanisms, and both keep suite membership reviewable:

- **Scientific targets.** A whole test file is declared in its crate's `Cargo.toml` with `required-features = ["scientific"]`. It is not built or run unless `--features scientific` is given.
- **Slow cases.** A single test inside any target is marked `#[ignore = "slow: <reason>"]` and runs only with `-- --include-ignored`.

## Run them

```bash
cargo test                                                          # fast tier (every pull request)
cargo test --workspace --features scientific                        # + scientific, benchmark and real-fluid targets
cargo test --workspace --features scientific -- --include-ignored   # + slow cases (one command for EVERYTHING)
cargo test -p openflume-core --features scientific --test benchmarks  # targeted
cargo test --release -p openflume-validation --features scientific --test reports -- --include-ignored   # the slow report regenerations
```

`cargo test` builds with optimisation (the workspace sets `opt-level = 2` for the test profile), so the numbers below refer to the default test profile unless they say release.

## Scientific targets (not in the fast tier)

| Crate | Targets (`required-features = ["scientific"]`) | What they cover |
| --- | --- | --- |
| `openflume-core` | `closure_params`, `diagnostics`, `correlations`, `chilldown_local_tsat`, `dar_hartwig`, `tt_wf`, `tt_wf_network`, `fluid_front`, `physics_golden`, `benchmarks` | Closure parameters and correlations on live real fluids, the chilldown diagnostics baseline (counters all zero), Darr–Hartwig / TT-WF / fluid-front machinery, the GFSSP and SINDA/FLUINT code-to-code benchmarks, physics goldens |
| `openflume-core` | `real_fluid`, `state_ph_dual`, `property_derivatives`, `two_phase_props`, `two_phase_flow`, `two_phase_momentum`, `natural_circulation`, `multi_fluid_real`, `cavitating_venturi`, `analytic_jacobian` | The real-fluid adapter and its derivatives, the homogeneous two-phase path (boiling-pot staircases, supercritical → subcritical blowdown robustness), natural circulation, multi-fluid real-fluid networks, the cavitating-venturi closure, analytic Jacobians |
| `openflume-heos` | `reference_all` | Every catalogue fluid against the CoolProp reference tables (the key fluids are in the fast tier as `reference_key`) |
| `openflume-validation` | `cavitation_hord`, `choked_flow`, `microfluidics`, `tank_self_pressurization`, `reports` | The experimental-data cases (Hord LH₂ venturi cavitation, NASA critical flow, the microfluidic networks, the NASA LH₂ tank) and the quick report regenerations |

## Slow cases (`--include-ignored`)

| Case | Cost | What it covers |
| --- | --- | --- |
| `openflume-core` `tests/examples_golden.rs`: `cryogenic-line-cooldown`, `lox-rp-1-thruster-transient-startup` | about 2.7 s and 8 s in release, much longer in debug | The two longest shipped-example transients against the TypeScript-era goldens |
| `openflume-cli` `tests/cli.rs`: the example transients | seconds | Every example through the command line, including the two above |
| `openflume-validation` `tests/reports.rs`: `combustion` | about 50 s | Regenerates the combustion report (reacting-junction twin Newton iteration, wall-stack and startup solves) and compares it with `docs/validation` |
| `openflume-validation` `tests/reports.rs`: `chilldown` | about 6 min on 8 threads | Regenerates the NBS 9264 chilldown report (about 170 chilldown solves on a thread pool) |
| `openflume-validation` `tests/reports.rs`: `mrs` | minutes | Regenerates the Shuttle Modular Radiator System report (eleven panel-chain solve sets) |

The manually run chilldown baseline sweep (N = 3/4/6, saturated and subcooled) is the example `cargo run --release -p openflume-validation --example chilldown_baseline -- --n=3,4,6` (it was never in CI); the saturated (N = 3–12) and subcooled (N = 3, 6, 12) grid studies are part of the chilldown report. Two more developer tools live beside it: `--example transient_perf` (per-step timing and attribution counters for any transient model) and `--example compare_transient` (element-by-element comparison of two saved results).

## Test tiers

- `cargo test` is the fast pull-request gate. It covers the schema, decoding, validation, components, solvers, the text projection, goldens, the shipped-example solves, the CLI and its local server, and the validation crate's data and metric tests, while leaving out the scientific targets and the slow cases above.
- `cargo test --workspace --features scientific` adds the scientific targets: real-fluid, two-phase / chilldown, venturi, TT-WF and benchmark suites, the all-fluid HEOS reference comparison, and the report tests that regenerate the quick reports.
- Adding `-- --include-ignored` enables the cases guarded as intentionally long.
- In CI, `.github/workflows/ci.yml` runs the fast tier on Linux, macOS and Windows for every pull request and push. `.github/workflows/scientific.yml` runs the scientific tier on pull requests that touch `crates/core`, `crates/heos`, `crates/validation`, `examples`, `validation` or the Cargo manifests, and the scientific tier with `--include-ignored` on every push to main, weekly, and on demand.
- `cargo run --release -p openflume-validation --bin openflume-report -- check` regenerates every validation report into a scratch directory and compares it with `docs/validation` (numbers within a relative tolerance of 1e-6 or one unit of the last printed digit; everything else identical). `--quick` skips the slow reports. `.github/workflows/validation-reports.yml` runs the quick form on pull requests that touch the validation, core or heos crates, and the full form and the slow report tests weekly.

The exact scientific targets live in the crates' `Cargo.toml` files. Keeping the list executable avoids duplicating stale per-test claims in documentation.

## Why the slow report tests stand alone

Each report regeneration is a single long computation. They are `#[ignore]`d so a plain `cargo test` never spends minutes on them, and they run on a thread pool inside the report generator (a solve that exceeds its wall-time limit is stopped cooperatively and reported as a stopped row with its partial histories; a solver error or panic is reported as a `failed` row). Run them in release mode; a debug build is several times slower.
