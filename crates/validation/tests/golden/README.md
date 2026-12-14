# TypeScript-era goldens of `openflume-validation`

Produced by the TypeScript validation harness (`src/validation`) before the TypeScript tree is removed; regression
evidence for the Rust port — do not regenerate from Rust and do not edit by hand.

| file | content | replayed by |
| ---- | ------- | ----------- |
| `experimental_data.json` | `generated/experimentalData.ts`: 9 transcribed tables, source hash | `tests/experimental_data.rs` |
| `nbs_data.json` | `generated/nbsTraceCorpusData.ts` raw runs, the curated `TraceRun` corpus (sample arrays stripped), Table 6, rig, constants, initial temperatures | `tests/nbs_trace_corpus.rs`, `nbs_chilldown.rs`, `nbs_initial_temperature.rs` |
| `pure_cases.json` | pure functions on fixed inputs and on the real data (trace objectives/baseline, Schumann, MRS, choked-flow QC, Hord/Hasan references, TT-WF plumbing) | `tests/trace_golden.rs`, `schumann.rs`, `mrs_radiator.rs`, `choked_flow.rs`, `cavitation_hord.rs`, `tank_self_pressurization.rs`, `microfluidics.rs`, `a1_engine.rs` |
| `builder_configs.json` | the `NetworkConfig` of every network builder (captured from the solver call where the case does not export it) and the TS solve results of the real-fluid cases | the same files |

Regenerate (only for a deliberate change, from a `last-typescript` checkout with the overlay of
`tools/typescript-reference/` applied — see its README):
`npx vitest run --config crates/validation/tests/golden/vitest.config.ts`
(a vitest file so that it can `vi.mock` the solver to capture the networks).
