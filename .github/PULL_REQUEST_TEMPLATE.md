## Summary

Describe the problem and the approach taken. Keep changes focused; preserve
existing behavior unless this PR is explicitly behavioral.

Linked issue: #<!-- issue number, if any -->

## Verification performed

Per [CONTRIBUTING.md](../CONTRIBUTING.md) and [AGENTS.md](../AGENTS.md), the
minimum gate is:

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test` (fast tier)

Broader tiers, required when the change affects numerical methods, real-fluid
properties, validation, or the web/desktop app (see
[Architecture — Test tiers](../docs/architecture.md#test-tiers)):

- [ ] `cargo test --workspace --features scientific` (scientific, benchmark and
      real-fluid suites)
- [ ] `cargo test --workspace --features scientific -- --include-ignored`
      (slow sweeps and convergence studies)
- [ ] `cargo run --release -p openflume-validation --bin openflume-report -- check --quick`
      (validation reports, when results or validation data change)
- [ ] `cargo build -p openflume-app --target wasm32-unknown-unknown` and
      `trunk build --release` in `crates/app` (web build, when the app changes)
- [ ] Python package tests (`python/README.md`), when `crates/python` or
      `python/` changes

List what you actually ran and the outcome. If a tier was skipped, say why.

## Numerical claims

If this PR makes or changes a numerical claim, state the reference, tolerance,
units, and assumptions here. Do not weaken existing tolerances or replace
validation data without explaining the physical or numerical reason.

- Reference:
- Tolerance:
- Units / assumptions:

## Schema / persistence

- [ ] This PR does not change persisted config
- [ ] Persisted config changed and the current schema documentation was updated

## Scientific and product limitations

Note any limitations a reviewer or user should know (validity ranges, known
divergences from references, performance trade-offs). Keep research
calibration and product behavior separate, as described in the architecture
document.
