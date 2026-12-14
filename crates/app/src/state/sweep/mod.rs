//! Parameter sweeps ("Exploration"): the UI-agnostic half of the Sweep
//! workspace (ports of `src/ui/sweep/*`).
//!
//! | Module | Role (TypeScript source) |
//! | --- | --- |
//! | `types` | targets, descriptors, definitions, variants, jobs (`types.ts`) |
//! | `targets` | which fields are sweepable, resolve / apply (`targets.ts`) |
//! | `variants` | linspace, validation, materialisation, job creation (`variants.ts`) |
//! | `summary` | per-variant result summary (`summary.ts`) |
//! | `runner` | the sequential solve queue over the shared runner (`runner.ts`) |
//! | `store` | the session-only job store and lifecycle (`store.ts`) |
//! | `ui_policy` | keys, grouping, defaults, row text, progress line, CSV (`uiPolicy.ts`) |

pub mod runner;
pub mod store;
pub mod summary;
pub mod targets;
pub mod types;
pub mod ui_policy;
pub mod variants;

pub use store::{CreateOptions, RerunScope, SweepStore};
pub use summary::summarize_variant;
pub use targets::{
    CURRENT_OPTION_ID, apply_sweep_value, list_sweep_targets, resolve_sweep_target,
    sweepable_component_fields, sweepable_conductor_fields,
};
pub use types::*;
pub use variants::{
    SweepDefinitionError, SweepValidation, create_sweep_job, linspace, materialize_sweep_variants,
    sweep_points, validate_sweep_definition,
};
