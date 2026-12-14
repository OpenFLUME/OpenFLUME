//! Axis point generation (a deterministic linspace for range sweeps, the chosen
//! option list for option sweeps), sweep-definition validation and immutable
//! variant / job materialisation (port of `sweep/variants.ts`).
//!
//! Validation is layered so a UI can SHOW invalid variants instead of failing
//! the whole sweep:
//!
//! * [`validate_sweep_definition`] returns a discriminated result: structural
//!   problems (non-finite endpoints, bad count, unresolvable target) make it
//!   `Err`; a structurally valid definition returns the descriptor, the exact
//!   values AND any per-value `validate_network` failures in `invalid_values`
//!   (empty when every variant config is valid).
//! * [`materialize_sweep_variants`] / [`create_sweep_job`] are the strict path
//!   for runners: they fail on structural problems and never touch the caller's
//!   base config.

use std::sync::Arc;

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::NetworkConfig;
use openflume_core::validate::validate_network;

use super::targets::{apply_sweep_value, resolve_sweep_target};
use super::types::{
    SWEEP_MAX_VARIANTS, SolveJob, SolveJobStatus, SweepDefinition, SweepProgress,
    SweepTargetDescriptor, SweepValue, SweepVariant, SweepVariantRecord,
};
use crate::state::provenance::config_hash;

/// Structural definition errors (the validator reports them without failing).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{}", .errors.join("; "))]
pub struct SweepDefinitionError {
    pub errors: Vec<String>,
}

impl SweepDefinitionError {
    pub fn new(errors: Vec<String>) -> Self {
        SweepDefinitionError { errors }
    }
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn jsn(x: f64) -> String {
    js_number_to_string(x)
}

/// Deterministic inclusive linspace.
///
/// * `count = 1` yields `[start]` (numpy semantics);
/// * `count >= 2` yields `start + (end - start) * i / (count - 1)` with the last
///   value pinned to `end` exactly (no floating-point drift), so both endpoints
///   are always included;
/// * reversed (`end < start`) and equal ranges are supported.
pub fn linspace(start: f64, end: f64, count: f64) -> Result<Vec<f64>, SweepDefinitionError> {
    if count.fract() != 0.0 || !count.is_finite() || count < 1.0 {
        return Err(SweepDefinitionError::new(vec![format!(
            "linspace count must be an integer >= 1 (got {})",
            jsn(count)
        )]));
    }
    if !start.is_finite() || !end.is_finite() {
        return Err(SweepDefinitionError::new(vec![format!(
            "linspace endpoints must be finite (got {}, {})",
            jsn(start),
            jsn(end)
        )]));
    }
    let n = count as usize;
    if n == 1 {
        return Ok(vec![start]);
    }
    let step = (end - start) / (n - 1) as f64;
    let mut values: Vec<f64> = (0..n - 1).map(|i| start + step * i as f64).collect();
    values.push(end);
    Ok(values)
}

/// One point on a sweep axis, ready to apply.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepPoint {
    pub value: SweepValue,
    /// Display name of an option value; absent for numbers.
    pub label: Option<String>,
}

/// One variant value whose modified config failed `validate_network`.
#[derive(Debug, Clone, PartialEq)]
pub struct InvalidSweepValue {
    pub index: usize,
    pub value: SweepValue,
    pub value_label: Option<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SweepValidation {
    Ok {
        descriptor: SweepTargetDescriptor,
        /// Exact swept values, in solve order.
        values: Vec<SweepValue>,
        /// Per-value validation failures; empty when all variants are valid.
        /// Non-empty does NOT fail the definition: the UI shows those variants
        /// as invalid and lets the user decide.
        invalid_values: Vec<InvalidSweepValue>,
    },
    Err {
        errors: Vec<String>,
    },
}

impl SweepValidation {
    pub fn is_ok(&self) -> bool {
        matches!(self, SweepValidation::Ok { .. })
    }
}

/// Structural definition-error messages (empty when structurally valid).
fn structural_errors(config: &NetworkConfig, definition: &SweepDefinition) -> Vec<String> {
    let mut errors = Vec::new();
    let resolved = resolve_sweep_target(config, definition.target());
    if let Err(e) = &resolved {
        errors.push(e.clone());
    }

    match definition {
        SweepDefinition::Range(r) => {
            if let Ok(SweepTargetDescriptor::Options(d)) = &resolved {
                errors.push(format!(
                    "{} is a choice between options, not a range — sweep it as an option list",
                    d.label
                ));
            }
            if !r.start.is_finite() || !r.end.is_finite() {
                errors.push(format!(
                    "Sweep endpoints must be finite numbers (got start={}, end={})",
                    jsn(r.start),
                    jsn(r.end)
                ));
            }
            if !r.count.is_finite() || r.count.fract() != 0.0 {
                errors.push(format!(
                    "Sweep count must be an integer (got {})",
                    jsn(r.count)
                ));
            } else if r.count < 1.0 || r.count > SWEEP_MAX_VARIANTS as f64 {
                errors.push(format!(
                    "Sweep count must be in 1..{SWEEP_MAX_VARIANTS} (got {})",
                    jsn(r.count)
                ));
            }
        }
        SweepDefinition::Unsupported { spacing, .. } => {
            errors.push(format!(
                "Unsupported spacing {} (expected 'linear' or 'options')",
                js(spacing)
            ));
        }
        SweepDefinition::Options(o) => {
            let ids = &o.option_ids;
            if ids.is_empty() {
                errors.push("An option sweep needs at least one selected option".into());
            } else if ids.len() > SWEEP_MAX_VARIANTS {
                errors.push(format!(
                    "Option sweeps are limited to {SWEEP_MAX_VARIANTS} options (got {})",
                    ids.len()
                ));
            } else {
                let mut seen = std::collections::HashSet::new();
                for id in ids {
                    if !seen.insert(id.as_str()) {
                        errors.push(format!("Option {} is selected more than once", js(id)));
                    }
                }
            }
            match &resolved {
                Ok(SweepTargetDescriptor::Numeric(d)) => errors.push(format!(
                    "{} takes a numeric range, not an option list",
                    d.label
                )),
                Ok(SweepTargetDescriptor::Options(d)) => {
                    let known: Vec<&str> = d.options.iter().map(|o| o.id.as_str()).collect();
                    for id in ids {
                        if !known.contains(&id.as_str()) {
                            errors.push(format!(
                                "{} is not an option of {} (options: {})",
                                js(id),
                                d.label,
                                known.join(", ")
                            ));
                        }
                    }
                }
                Err(_) => {}
            }
        }
    }
    errors
}

/// The exact points a structurally valid definition sweeps, in solve order.
pub fn sweep_points(
    config: &NetworkConfig,
    definition: &SweepDefinition,
) -> Result<Vec<SweepPoint>, SweepDefinitionError> {
    let errors = structural_errors(config, definition);
    if !errors.is_empty() {
        return Err(SweepDefinitionError::new(errors));
    }
    match definition {
        SweepDefinition::Range(r) => Ok(linspace(r.start, r.end, r.count)?
            .into_iter()
            .map(|v| SweepPoint {
                value: SweepValue::Number(v),
                label: None,
            })
            .collect()),
        SweepDefinition::Options(o) => {
            let options = match resolve_sweep_target(config, &o.target) {
                Ok(SweepTargetDescriptor::Options(d)) => d.options,
                _ => Vec::new(),
            };
            Ok(o.option_ids
                .iter()
                .map(|id| SweepPoint {
                    value: SweepValue::Option(id.clone()),
                    label: options
                        .iter()
                        .find(|x| &x.id == id)
                        .map(|x| x.label.clone()),
                })
                .collect())
        }
        SweepDefinition::Unsupported { .. } => unreachable!("reported as a structural error"),
    }
}

/// Validate a definition against a config without failing on per-value
/// problems: structural problems yield `Err`; otherwise the definition is
/// usable and the `validate_network` failures of individual values are listed so
/// the UI can mark invalid variants instead of rejecting the whole sweep.
pub fn validate_sweep_definition(
    config: &NetworkConfig,
    definition: &SweepDefinition,
) -> SweepValidation {
    let errors = structural_errors(config, definition);
    if !errors.is_empty() {
        return SweepValidation::Err { errors };
    }
    let descriptor = resolve_sweep_target(config, definition.target())
        .expect("structural validation guarantees the target resolves");
    let points = match sweep_points(config, definition) {
        Ok(p) => p,
        Err(e) => return SweepValidation::Err { errors: e.errors },
    };
    let mut invalid_values = Vec::new();
    for (i, point) in points.iter().enumerate() {
        let errors = match apply_sweep_value(config, definition.target(), &point.value) {
            Ok(modified) => validate_network(&modified),
            Err(e) => vec![e],
        };
        if !errors.is_empty() {
            invalid_values.push(InvalidSweepValue {
                index: i,
                value: point.value.clone(),
                value_label: point.label.clone(),
                errors,
            });
        }
    }
    SweepValidation::Ok {
        descriptor,
        values: points.into_iter().map(|p| p.value).collect(),
        invalid_values,
    }
}

/// Materialise immutable variant snapshots for a structurally valid definition.
/// Each variant config is a new, shared (`Arc`) value with no ties to the base
/// config; its hash matches the run-record scheme.  Per-value validation
/// failures do NOT fail here (see [`validate_sweep_definition`]).
pub fn materialize_sweep_variants(
    config: &NetworkConfig,
    definition: &SweepDefinition,
) -> Result<Vec<SweepVariant>, SweepDefinitionError> {
    sweep_points(config, definition)?
        .into_iter()
        .enumerate()
        .map(|(index, point)| {
            let snapshot = apply_sweep_value(config, definition.target(), &point.value)
                .map_err(|e| SweepDefinitionError::new(vec![e]))?;
            let hash = config_hash(&snapshot);
            Ok(SweepVariant {
                index,
                value: point.value,
                value_label: point.label,
                config: Arc::new(snapshot),
                config_hash: hash,
            })
        })
        .collect()
}

/// A pending parameter-sweep job: validates the definition, materialises the
/// variant records and stores the immutable base snapshot and its hash.
pub fn create_sweep_job(
    id: &str,
    base_config: &NetworkConfig,
    definition: &SweepDefinition,
    now: i64,
) -> Result<SolveJob, SweepDefinitionError> {
    let errors = structural_errors(base_config, definition);
    if !errors.is_empty() {
        return Err(SweepDefinitionError::new(errors));
    }
    let descriptor = resolve_sweep_target(base_config, definition.target())
        .expect("structural validation guarantees the target resolves");
    let variants = materialize_sweep_variants(base_config, definition)?;
    let base = Arc::new(base_config.clone());
    let total = variants.len();
    Ok(SolveJob {
        id: id.to_string(),
        status: SolveJobStatus::Pending,
        base_config_hash: config_hash(&base),
        base_config: base,
        sweep: definition.clone(),
        target_label: descriptor.label().to_string(),
        variants: variants
            .into_iter()
            .map(|v| SweepVariantRecord::pending(v.index, v.value, v.value_label, v.config_hash))
            .collect(),
        created_at: now,
        started_at: None,
        finished_at: None,
        duration_ms: None,
        progress: SweepProgress {
            completed: 0,
            total,
        },
        error: None,
        result: None,
        summary: None,
    })
}
