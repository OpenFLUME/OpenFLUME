//! Pure domain contracts of the parameter-sweep ("Exploration") feature.
//!
//! A sweep varies exactly ONE field of a `NetworkConfig` (a settings value, a
//! fluid / solid node value, a branch component value or a conductor value)
//! along ONE of two axis kinds, producing up to [`SWEEP_MAX_VARIANTS`]
//! immutable variant configs that the runner solves one by one:
//!
//! * a NUMERIC axis over an inclusive linear range, for constrained scalar
//!   fields;
//! * an OPTION axis over an explicit list of discrete choices, for the model's
//!   categorical fields (which correlation, which material, fluid inertia, …).
//!
//! Numeric values (start / end, `current_value`, variant values) are in
//! config-native SI units; the only exception is the angle fields, which the
//! schema stores in degrees (the unit system treats `deg` as the angle base
//! unit, so the convention still holds).  Option values are opaque registry
//! ids, never numbers.

use std::sync::Arc;

use openflume_core::schema::NetworkConfig;
use serde::{Deserialize, Serialize};

use crate::state::convergence_diary::RunDiary;
use crate::state::solve::SolveOutput;
use crate::state::units::QuantityKind;

/// Hard cap on variants per sweep (keeps runs bounded and reviewable).
pub const SWEEP_MAX_VARIANTS: usize = 25;

/// A sweep target: which field of which element.
///
/// `field` is a plain string so the target stays a faithful key even when it
/// names something that does not resolve (the resolver reports that without
/// panicking).  The serde form (`{"kind":"branch","id":"b1","field":"area"}`,
/// settings without `id`) is the canonical encoding used by
/// [`target_key`](crate::state::sweep::ui_policy::target_key).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SweepTarget {
    Settings {
        field: String,
    },
    Node {
        id: String,
        field: String,
    },
    SolidNode {
        id: String,
        field: String,
    },
    Branch {
        id: String,
        field: String,
    },
    Conductor {
        id: String,
        field: String,
    },
    Interface {
        id: String,
        field: String,
    },
    Shaft {
        id: String,
        field: String,
    },
    /// A tank field; nested fields by path (`interface.liquidSide.h`).
    Tank {
        id: String,
        field: String,
    },
}

impl SweepTarget {
    pub fn settings(field: &str) -> Self {
        SweepTarget::Settings {
            field: field.into(),
        }
    }
    pub fn node(id: &str, field: &str) -> Self {
        SweepTarget::Node {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn solid_node(id: &str, field: &str) -> Self {
        SweepTarget::SolidNode {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn branch(id: &str, field: &str) -> Self {
        SweepTarget::Branch {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn conductor(id: &str, field: &str) -> Self {
        SweepTarget::Conductor {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn interface(id: &str, field: &str) -> Self {
        SweepTarget::Interface {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn tank(id: &str, field: &str) -> Self {
        SweepTarget::Tank {
            id: id.into(),
            field: field.into(),
        }
    }
    pub fn shaft(id: &str, field: &str) -> Self {
        SweepTarget::Shaft {
            id: id.into(),
            field: field.into(),
        }
    }

    pub fn field(&self) -> &str {
        match self {
            SweepTarget::Settings { field }
            | SweepTarget::Node { field, .. }
            | SweepTarget::SolidNode { field, .. }
            | SweepTarget::Branch { field, .. }
            | SweepTarget::Conductor { field, .. }
            | SweepTarget::Interface { field, .. }
            | SweepTarget::Shaft { field, .. }
            | SweepTarget::Tank { field, .. } => field,
        }
    }

    /// The element id; settings have no element of their own.
    pub fn id(&self) -> Option<&str> {
        match self {
            SweepTarget::Settings { .. } => None,
            SweepTarget::Node { id, .. }
            | SweepTarget::SolidNode { id, .. }
            | SweepTarget::Branch { id, .. }
            | SweepTarget::Conductor { id, .. }
            | SweepTarget::Interface { id, .. }
            | SweepTarget::Shaft { id, .. }
            | SweepTarget::Tank { id, .. } => Some(id),
        }
    }
}

/// Advisory bounds of a sweepable field, derived from the validation rules.
/// `min` may be exclusive (strictly positive fields report `min: 0`): treat
/// bounds as UI guidance; the authoritative check is always `validate_network`
/// on the modified config.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SweepBounds {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// One choice on an option axis.  `id` is the stable registry key stored in
/// definitions and variant records; `label` is display-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepOption {
    pub id: String,
    pub label: String,
    /// One-line note: provenance, validity envelope, or what the choice replaces.
    pub hint: Option<String>,
}

/// A resolved numeric target.
#[derive(Debug, Clone, PartialEq)]
pub struct NumericSweepDescriptor {
    pub target: SweepTarget,
    /// "Settings · dt", "Node in · pressure", "Pipe b1 · diameter", …
    pub label: String,
    /// Fields with no exact unit kind (node mass, cp, ua, …) report
    /// `Dimensionless` (raw SI) rather than an invented unit; [`unit`](Self::unit)
    /// still carries the truthful SI symbol.
    pub quantity: QuantityKind,
    /// Display symbol of the stored value's unit (`Pa`, `deg`, `kg`, `W/K`, `-`).
    pub unit: String,
    /// Current value in config-native units.
    pub current_value: f64,
    pub bounds: Option<SweepBounds>,
}

/// A resolved categorical target: the choices offered on this element and which
/// one the config currently holds.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionSweepDescriptor {
    pub target: SweepTarget,
    pub label: String,
    /// In a stable display order.  Whether a choice yields a VALID config is
    /// answered per variant by `validate_network`, not here.
    pub options: Vec<SweepOption>,
    /// The option matching the config's current value, when one does (a cp
    /// given as a hand-entered table matches no material).
    pub current_option_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SweepTargetDescriptor {
    Numeric(NumericSweepDescriptor),
    Options(OptionSweepDescriptor),
}

impl SweepTargetDescriptor {
    pub fn target(&self) -> &SweepTarget {
        match self {
            SweepTargetDescriptor::Numeric(d) => &d.target,
            SweepTargetDescriptor::Options(d) => &d.target,
        }
    }
    pub fn label(&self) -> &str {
        match self {
            SweepTargetDescriptor::Numeric(d) => &d.label,
            SweepTargetDescriptor::Options(d) => &d.label,
        }
    }
    pub fn is_numeric(&self) -> bool {
        matches!(self, SweepTargetDescriptor::Numeric(_))
    }
    pub fn as_numeric(&self) -> Option<&NumericSweepDescriptor> {
        match self {
            SweepTargetDescriptor::Numeric(d) => Some(d),
            _ => None,
        }
    }
    pub fn as_options(&self) -> Option<&OptionSweepDescriptor> {
        match self {
            SweepTargetDescriptor::Options(d) => Some(d),
            _ => None,
        }
    }
}

/// One point on a sweep axis: an SI number, or an option id.
#[derive(Debug, Clone, PartialEq)]
pub enum SweepValue {
    Number(f64),
    Option(String),
}

impl SweepValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            SweepValue::Number(v) => Some(*v),
            SweepValue::Option(_) => None,
        }
    }
}

/// A validated-before-use sweep specification.
#[derive(Debug, Clone, PartialEq)]
pub enum SweepDefinition {
    /// Spacing `linear`: an inclusive linspace.
    Range(RangeSweepDefinition),
    /// Spacing `options`: the chosen registry ids, in the order they are solved
    /// and reported.
    Options(OptionSweepDefinition),
    /// A spacing this version does not implement (a hand-built or future
    /// definition).  Always reported as a structural error.
    Unsupported {
        target: SweepTarget,
        spacing: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RangeSweepDefinition {
    pub target: SweepTarget,
    /// Inclusive range start, config-native units.
    pub start: f64,
    /// Inclusive range end; may equal or be less than `start`.
    pub end: f64,
    /// Variant count, an integer in `1..=SWEEP_MAX_VARIANTS` (a float so that a
    /// malformed value is reported, not unrepresentable).
    pub count: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionSweepDefinition {
    pub target: SweepTarget,
    /// 1..=`SWEEP_MAX_VARIANTS` registry option ids; duplicates are rejected.
    pub option_ids: Vec<String>,
}

impl SweepDefinition {
    pub fn range(target: SweepTarget, start: f64, end: f64, count: f64) -> Self {
        SweepDefinition::Range(RangeSweepDefinition {
            target,
            start,
            end,
            count,
        })
    }
    pub fn options(target: SweepTarget, ids: &[&str]) -> Self {
        SweepDefinition::Options(OptionSweepDefinition {
            target,
            option_ids: ids.iter().map(|s| s.to_string()).collect(),
        })
    }
    pub fn target(&self) -> &SweepTarget {
        match self {
            SweepDefinition::Range(d) => &d.target,
            SweepDefinition::Options(d) => &d.target,
            SweepDefinition::Unsupported { target, .. } => target,
        }
    }
    /// The persisted name of the spacing (`linear`, `options`, or the
    /// unsupported one).
    pub fn spacing(&self) -> &str {
        match self {
            SweepDefinition::Range(_) => "linear",
            SweepDefinition::Options(_) => "options",
            SweepDefinition::Unsupported { spacing, .. } => spacing,
        }
    }
    pub fn is_range(&self) -> bool {
        matches!(self, SweepDefinition::Range(_))
    }
    pub fn is_options(&self) -> bool {
        matches!(self, SweepDefinition::Options(_))
    }
}

/// One materialised sweep point: an immutable config snapshot and its hash.
#[derive(Debug, Clone)]
pub struct SweepVariant {
    /// 0-based position along the axis.
    pub index: usize,
    pub value: SweepValue,
    /// Display name of an option value, frozen with the variant so a later
    /// registry rename cannot relabel a finished run.
    pub value_label: Option<String>,
    /// Shared and never mutated: exactly the target field differs from the base.
    pub config: Arc<NetworkConfig>,
    /// FNV-1a/64 of the canonical config JSON (the run-record hash).
    pub config_hash: String,
}

/// Min / max envelope of a scalar quantity across a variant's result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ValueEnvelope {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryMode {
    Steady,
    Transient,
}

impl SummaryMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SummaryMode::Steady => "steady",
            SummaryMode::Transient => "transient",
        }
    }
}

/// Compact summary of one variant's solve result.  Envelope fields are `None`
/// (never NaN / infinity) when the result carries no data for them.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantSummary {
    pub mode: SummaryMode,
    pub converged: bool,
    pub aborted: bool,
    pub user_terminated: bool,
    /* Steady only. */
    pub iterations: Option<u32>,
    pub residual: Option<f64>,
    /* Transient only.  Steps / rejected / dt come from the adaptive stats when
     * present; otherwise `steps` is derived from the accepted-step grid. */
    pub steps: Option<u32>,
    pub rejected_steps: Option<u32>,
    pub min_dt: Option<f64>,
    pub max_dt: Option<f64>,
    /// Last recorded time (`None` for an empty trajectory).
    pub end_time: Option<f64>,
    /// Whether the solve ran to the configured end time.
    pub reached_end: Option<bool>,
    pub pressure: Option<ValueEnvelope>,
    pub temperature: Option<ValueEnvelope>,
    /// Peak |ṁ| across all branches (and times).
    pub peak_abs_mass_flow: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SolveJobStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl SolveJobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SolveJobStatus::Pending => "pending",
            SolveJobStatus::Running => "running",
            SolveJobStatus::Completed => "completed",
            SolveJobStatus::Failed => "failed",
            SolveJobStatus::Cancelled => "cancelled",
        }
    }
    /// The status as shown in the editor. `as_str` is the persisted token.
    pub fn label(self) -> &'static str {
        match self {
            SolveJobStatus::Cancelled => "canceled",
            other => other.as_str(),
        }
    }
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SolveJobStatus::Completed | SolveJobStatus::Failed | SolveJobStatus::Cancelled
        )
    }
}

/// Variants share the job's vocabulary.
pub type SweepVariantStatus = SolveJobStatus;

/// Per-variant record inside a job.  The immutable config itself is NOT stored
/// here: the runner re-materialises variant configs deterministically from
/// (base config, sweep) and matches them by index and hash.
///
/// `result` is retained only on the live, session-only job so a completed
/// variant can be promoted into run history; it is never persisted.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepVariantRecord {
    pub index: usize,
    pub value: SweepValue,
    pub value_label: Option<String>,
    pub config_hash: String,
    pub status: SweepVariantStatus,
    pub error: Option<String>,
    pub summary: Option<VariantSummary>,
    /// Present iff `status` is completed.
    pub result: Option<Arc<SolveOutput>>,
    /// Convergence diary of this variant's solve, one collector per variant
    /// run: completed variants get a result diary, failed ones a partial error
    /// diary, one cancelled mid-flight a partial cancelled diary.  A variant
    /// cancelled before it started has none.
    pub diary: Option<RunDiary>,
    /// Epoch ms.
    pub started_at: Option<i64>,
    pub duration_ms: Option<f64>,
}

impl SweepVariantRecord {
    pub fn pending(
        index: usize,
        value: SweepValue,
        value_label: Option<String>,
        config_hash: String,
    ) -> Self {
        SweepVariantRecord {
            index,
            value,
            value_label,
            config_hash,
            status: SolveJobStatus::Pending,
            error: None,
            summary: None,
            result: None,
            diary: None,
            started_at: None,
            duration_ms: None,
        }
    }
}

/// Aggregate job outcome, filled when the job reaches a terminal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SweepJobResult {
    pub total: usize,
    pub completed: usize,
    pub failed: usize,
    /// Variants whose solve reported converged.
    pub converged: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SweepProgress {
    pub completed: usize,
    pub total: usize,
}

/// A parameter-sweep solve job.  `base_config` is an immutable (shared)
/// snapshot taken at creation; `base_config_hash` labels it exactly like run
/// records, so a sweep result can be audited against the model that produced it.
#[derive(Debug, Clone)]
pub struct SolveJob {
    pub id: String,
    pub status: SolveJobStatus,
    pub base_config: Arc<NetworkConfig>,
    pub base_config_hash: String,
    pub sweep: SweepDefinition,
    /// Denormalised descriptor label for list displays.
    pub target_label: String,
    pub variants: Vec<SweepVariantRecord>,
    /// Epoch ms.
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub duration_ms: Option<f64>,
    pub progress: SweepProgress,
    /// Job-level error (preflight failure, "N of M variants failed", …).
    pub error: Option<String>,
    pub result: Option<SweepJobResult>,
    /// One-line summary, e.g. "5/5 completed · 4 converged".
    pub summary: Option<String>,
}
