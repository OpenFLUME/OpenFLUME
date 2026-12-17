## Summary

Describe the problem and the approach. Keep the change narrow, and keep
existing behavior unless changing it is the point.

Linked issue: #<!-- issue number, if any -->

## Verification performed

The minimum gate ([CONTRIBUTING.md](../CONTRIBUTING.md)):

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test` (fast tier)

When the change affects numerical methods, real-fluid properties, validation
or the app ([test tiers](../docs/testing-slow.md)):

- [ ] `cargo test --workspace --features scientific`
- [ ] `cargo test --workspace --features scientific -- --include-ignored`
- [ ] `cargo run --release -p openflume-validation --bin openflume-report -- check --quick`
      (validation reports, when results or validation data change)
- [ ] `cargo build -p openflume-app --target wasm32-unknown-unknown` and
      `trunk build --release` in `crates/app` (web build, when the app changes)
- [ ] Python package tests ([docs/python.md](../docs/python.md#development)), when
      `crates/python` or `python/` changes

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

Validity ranges, known divergences from references, performance trade-offs.
Research calibration stays out of product code.
