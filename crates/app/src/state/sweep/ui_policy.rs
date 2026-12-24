//! Pure UI policy of the Sweep workspace: target
//! identity keys, selection-driven preselection, grouping / filtering for the
//! target picker, default ranges, input parsing, per-variant row formatting, the
//! progress line and CSV export.  Nothing here touches egui, so the panel's
//! behavior is testable without a window.
//!
//! Both axis kinds pass through here: a numeric target contributes a default
//! range and a unit, a categorical one a default option selection and
//! per-option labels.  Option values are never formatted as numbers and never
//! carry a unit: an option names itself.
//!
//! **Unit conversion policy.**  The definition form and the variant VALUE column
//! use the descriptor's `unit` verbatim.  That unit is the config-native unit by
//! construction (base SI for real quantity kinds, `deg` for angles, and the
//! truthful raw symbol — kg, J/(kg·K), W/K — for dimensionless-reported raw
//! fields), so entered and submitted values are config-native SI BY
//! CONSTRUCTION and no conversion is ever applied: raw kinds can never be
//! mis-converted.  Result-envelope columns (pressure, temperature, peak |ṁ|)
//! have real quantity kinds and honor the user's unit preferences, exactly like
//! the results tables; the CSV envelope columns carry ONE resolved display unit
//! per column (named in the header).

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::NetworkConfig;
use serde_json::Value;

use super::targets::resolve_sweep_target;
use super::types::{
    NumericSweepDescriptor, OptionSweepDescriptor, SWEEP_MAX_VARIANTS, SolveJob, SolveJobStatus,
    SummaryMode, SweepDefinition, SweepTarget, SweepTargetDescriptor, SweepValue,
    SweepVariantRecord, ValueEnvelope,
};
use super::variants::{SweepValidation, validate_sweep_definition};
use crate::state::csv::{csv_comment_value, csv_text_cell};
use crate::state::format::{ScaleChoice, format_sig, format_with_unit, resolve_scale};
use crate::state::ids::safe_filename;
use crate::state::js_fmt::to_precision;
use crate::state::provenance::iso_timestamp;
use crate::state::selection::Selection;
use crate::state::solve::ProgressPayload;
use crate::state::units::{QuantityKind, UnitPreferences};

/// Default variant count offered by the definition form.
pub const DEFAULT_SWEEP_COUNT: usize = 5;

/* ------------------------------------------------------------------ */
/* Target identity                                                     */
/* ------------------------------------------------------------------ */

/// Stable string key for a sweep target: the canonical JSON
/// (`{"kind":"node","id":"in","field":"pressure"}`; settings carry no `id`).
pub fn target_key(target: &SweepTarget) -> String {
    serde_json::to_string(target).expect("a target always serializes")
}

/// Inverse of [`target_key`].  Shape-checked only: the field name is NOT
/// re-validated here (`resolve_sweep_target` is the authority and reports bad
/// fields without failing).  `None` for malformed keys.
pub fn parse_target_key(key: &str) -> Option<SweepTarget> {
    let raw: Value = serde_json::from_str(key).ok()?;
    let field = raw.get("field")?.as_str().filter(|f| !f.is_empty())?;
    let kind = raw.get("kind")?.as_str()?;
    if kind == "settings" {
        return Some(SweepTarget::settings(field));
    }
    let id = raw.get("id")?.as_str().filter(|i| !i.is_empty())?;
    Some(match kind {
        "node" => SweepTarget::node(id, field),
        "solidNode" => SweepTarget::solid_node(id, field),
        "branch" => SweepTarget::branch(id, field),
        "conductor" => SweepTarget::conductor(id, field),
        _ => return None,
    })
}

/* ------------------------------------------------------------------ */
/* Preselection, grouping, filtering                                   */
/* ------------------------------------------------------------------ */

/// The descriptor to preselect: the first enumerated field of the currently
/// selected element, falling back to the first target overall.  Field-table
/// order is the priority order (a fluid node's pressure, a solid node's
/// temperature, a valve's area, …).
pub fn preselect_target<'a>(
    descriptors: &'a [SweepTargetDescriptor],
    selection: &Selection,
) -> Option<&'a SweepTargetDescriptor> {
    let matches = |d: &&SweepTargetDescriptor| match (selection, d.target()) {
        (Selection::Node(id), SweepTarget::Node { id: t, .. })
        | (Selection::SolidNode(id), SweepTarget::SolidNode { id: t, .. }) => id == t,
        (Selection::Branch(id), SweepTarget::Branch { id: t, .. }) => id == t,
        (Selection::Conductor(id), SweepTarget::Conductor { id: t, .. }) => id == t,
        (Selection::Interface(id), SweepTarget::Interface { id: t, .. }) => id == t,
        (Selection::Shaft(id), SweepTarget::Shaft { id: t, .. }) => id == t,
        (Selection::Tank(id), SweepTarget::Tank { id: t, .. }) => id == t,
        _ => false,
    };
    descriptors
        .iter()
        .find(matches)
        .or_else(|| descriptors.first())
}

/// Target-picker group label per target family.
pub fn sweep_target_group_label(target: &SweepTarget) -> &'static str {
    match target {
        SweepTarget::Settings { .. } => "Settings",
        SweepTarget::Node { .. } => "Fluid nodes",
        SweepTarget::SolidNode { .. } => "Solid nodes",
        SweepTarget::Branch { .. } => "Branches",
        SweepTarget::Conductor { .. } => "Conductors",
        SweepTarget::Interface { .. } => "Interfaces",
        SweepTarget::Shaft { .. } => "Shafts",
        SweepTarget::Tank { .. } => "Tanks",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SweepTargetGroup<'a> {
    pub label: &'static str,
    pub targets: Vec<&'a SweepTargetDescriptor>,
}

/// Group descriptors by family, preserving the enumeration order of
/// `list_sweep_targets`; empty families are omitted.
pub fn group_sweep_targets<'a>(
    descriptors: &[&'a SweepTargetDescriptor],
) -> Vec<SweepTargetGroup<'a>> {
    let mut groups: Vec<SweepTargetGroup<'a>> = Vec::new();
    for d in descriptors {
        let label = sweep_target_group_label(d.target());
        match groups.iter_mut().find(|g| g.label == label) {
            Some(g) => g.targets.push(d),
            None => groups.push(SweepTargetGroup {
                label,
                targets: vec![d],
            }),
        }
    }
    groups
}

/// Case-insensitive substring filter over the human target label.
pub fn filter_sweep_targets<'a>(
    descriptors: &'a [SweepTargetDescriptor],
    query: &str,
) -> Vec<&'a SweepTargetDescriptor> {
    let q = query.trim().to_lowercase();
    descriptors
        .iter()
        .filter(|d| q.is_empty() || d.label().to_lowercase().contains(&q))
        .collect()
}

/* ------------------------------------------------------------------ */
/* Definition defaults and input parsing                               */
/* ------------------------------------------------------------------ */

/// Round advisory defaults to 6 significant figures so the pre-filled form shows
/// clean numbers (`300000 * 0.9` is `270000.00000000003` in floating point).
fn clean(x: f64) -> f64 {
    if x.is_finite() {
        to_precision(x, 6).parse().unwrap_or(x)
    } else {
        x
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DefaultRange {
    pub start: f64,
    pub end: f64,
    pub count: usize,
}

/// Sensible initial range for a target: ±10 % around the current value (mirrored
/// for negative values so start ≤ end), or `[min ?? 0, max ?? 1]` when the
/// current value is zero (a valve position of 0 sweeps its full `[0, 1]`
/// domain).  Advisory only: per-value validation stays authoritative.
pub fn default_sweep_range(d: &NumericSweepDescriptor) -> DefaultRange {
    let v = d.current_value;
    let (start, end) = if v.is_finite() && v != 0.0 {
        (clean((v * 0.9).min(v * 1.1)), clean((v * 0.9).max(v * 1.1)))
    } else {
        let start = d.bounds.and_then(|b| b.min).unwrap_or(0.0);
        let mut end = d.bounds.and_then(|b| b.max).unwrap_or(1.0);
        if start == end {
            end = start + 1.0;
        }
        (start, end)
    };
    DefaultRange {
        start,
        end,
        count: DEFAULT_SWEEP_COUNT,
    }
}

/// Whether one option yields a valid model, and why not when it doesn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepOptionValidity {
    pub id: String,
    pub ok: bool,
    /// First `validate_network` message for this option's config.
    pub error: Option<String>,
}

/// Validate every option of a categorical target independently.  Each variant
/// config is validated on its own, so an option that fails alone fails in any
/// selection: this is the exact per-option answer, not an estimate.
pub fn check_sweep_options(
    config: &NetworkConfig,
    d: &OptionSweepDescriptor,
) -> Vec<SweepOptionValidity> {
    d.options
        .iter()
        .map(|o| {
            let check = validate_sweep_definition(
                config,
                &SweepDefinition::options(d.target.clone(), &[o.id.as_str()]),
            );
            match check {
                SweepValidation::Err { errors } => SweepOptionValidity {
                    id: o.id.clone(),
                    ok: false,
                    error: errors.into_iter().next(),
                },
                SweepValidation::Ok { invalid_values, .. } => match invalid_values.first() {
                    Some(iv) => SweepOptionValidity {
                        id: o.id.clone(),
                        ok: false,
                        error: iv.errors.first().cloned(),
                    },
                    None => SweepOptionValidity {
                        id: o.id.clone(),
                        ok: true,
                        error: None,
                    },
                },
            }
        })
        .collect()
}

/// Initial option selection: every option that produces a valid model on its
/// own, so the form is runnable as offered.  Options that need something the
/// model lacks are left unchecked rather than hidden (the picker states why).
/// Falls back to the current option when nothing validates, so the axis is never
/// empty.
pub fn default_option_selection(config: &NetworkConfig, d: &OptionSweepDescriptor) -> Vec<String> {
    let valid: Vec<String> = check_sweep_options(config, d)
        .into_iter()
        .filter(|v| v.ok)
        .map(|v| v.id)
        .take(SWEEP_MAX_VARIANTS)
        .collect();
    if !valid.is_empty() {
        return valid;
    }
    d.current_option_id
        .clone()
        .or_else(|| d.options.first().map(|o| o.id.clone()))
        .into_iter()
        .collect()
}

/// Toggle one option id, preserving the list's existing order.
pub fn toggle_option_id(selected: &[String], id: &str) -> Vec<String> {
    if selected.iter().any(|s| s == id) {
        selected.iter().filter(|s| *s != id).cloned().collect()
    } else {
        let mut next = selected.to_vec();
        next.push(id.to_string());
        next
    }
}

/// Parse a free-form numeric input; `None` for blank / non-finite text.
pub fn parse_sweep_number(raw: &str) -> Option<f64> {
    let t = raw.trim();
    if t.is_empty() || t == "-" || t == "." {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Parse the variant-count input; `None` for non-integers (the range is left to
/// `validate_sweep_definition` so the exact value stays visible).
pub fn parse_count_input(raw: &str) -> Option<f64> {
    parse_sweep_number(raw).filter(|v| v.fract() == 0.0)
}

/* ------------------------------------------------------------------ */
/* Per-variant row formatting                                          */
/* ------------------------------------------------------------------ */

/// Display text for one axis value: the option label frozen with the variant
/// (never re-derived, so a later registry rename cannot relabel a finished run),
/// else the number at the reader's significant figures.
pub fn format_sweep_value(value: &SweepValue, label: Option<&str>, sig_figs: usize) -> String {
    if let Some(l) = label {
        return l.to_string();
    }
    match value {
        SweepValue::Number(v) => format_sig(*v, sig_figs),
        SweepValue::Option(id) => id.clone(),
    }
}

pub fn format_duration_ms(ms: Option<f64>) -> String {
    match ms {
        Some(ms) if ms.is_finite() => {
            if ms < 1000.0 {
                format!("{} ms", js_number_to_string(ms.round()))
            } else {
                format!("{} s", format_sig(ms / 1000.0, 3))
            }
        }
        _ => "—".into(),
    }
}

fn envelope_text(
    env: Option<ValueEnvelope>,
    kind: QuantityKind,
    prefs: Option<&UnitPreferences>,
    sig: usize,
) -> String {
    match env {
        None => "—".into(),
        Some(e) => format!(
            "{} – {}",
            format_with_unit(e.min, kind, prefs, sig),
            format_with_unit(e.max, kind, prefs, sig)
        ),
    }
}

/// Everything the variants table needs for one row, pre-formatted.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantRowText {
    pub value: String,
    pub status: SolveJobStatus,
    pub converged: String,
    /// Steady: "N iter · res R"; transient: "N steps · M rejected …"; the error
    /// message for failed variants.
    pub detail: String,
    pub peak_mdot: String,
    pub pressure: String,
    pub temperature: String,
    pub duration: String,
    pub error: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RowFormat<'a> {
    pub unit_prefs: Option<&'a UnitPreferences>,
    /// Significant figures; 0 means the default (4).
    pub sig_figs: usize,
}

pub fn format_variant_row(record: &SweepVariantRecord, opts: RowFormat<'_>) -> VariantRowText {
    let sig = if opts.sig_figs == 0 { 4 } else { opts.sig_figs };
    let prefs = opts.unit_prefs;
    let s = record.summary.as_ref();

    let detail = if let Some(e) = &record.error {
        e.clone()
    } else if let Some(s) = s {
        match s.mode {
            SummaryMode::Steady => format!(
                "{} iter · res {}",
                s.iterations.map_or("—".into(), |i| i.to_string()),
                s.residual.map_or("—".into(), |r| format_sig(r, 2))
            ),
            SummaryMode::Transient => {
                let mut parts = vec![format!("{} steps", s.steps.unwrap_or(0))];
                if let Some(r) = s.rejected_steps.filter(|r| *r > 0) {
                    parts.push(format!("{r} rejected"));
                }
                if s.aborted {
                    parts.push("aborted".into());
                } else if s.user_terminated {
                    parts.push("terminated".into());
                } else if s.reached_end == Some(false) {
                    parts.push("incomplete".into());
                }
                parts.join(" · ")
            }
        }
    } else if record.status == SolveJobStatus::Running {
        "solving…".into()
    } else {
        "—".into()
    };

    VariantRowText {
        value: format_sweep_value(&record.value, record.value_label.as_deref(), sig),
        status: record.status,
        converged: s
            .map_or("—", |s| if s.converged { "yes" } else { "no" })
            .to_string(),
        detail,
        peak_mdot: s
            .and_then(|s| s.peak_abs_mass_flow)
            .map_or("—".into(), |p| {
                format_with_unit(p, QuantityKind::MassFlow, prefs, sig)
            }),
        pressure: envelope_text(
            s.and_then(|s| s.pressure),
            QuantityKind::Pressure,
            prefs,
            sig,
        ),
        temperature: envelope_text(
            s.and_then(|s| s.temperature),
            QuantityKind::Temperature,
            prefs,
            sig,
        ),
        duration: format_duration_ms(record.duration_ms),
        error: record.error.clone().unwrap_or_default(),
    }
}

/* ------------------------------------------------------------------ */
/* Progress / status line                                              */
/* ------------------------------------------------------------------ */

/// One-line live status for a job: "Running variant k/N · value V unit ·
/// iter / residual or t-progress detail" while running; the frozen job summary
/// ("5/5 completed · 4 converged") at terminal states.
pub fn sweep_progress_line(
    job: &SolveJob,
    active_variant_index: Option<usize>,
    active_progress: Option<&ProgressPayload>,
    value_unit: &str,
    sig_figs: usize,
) -> String {
    let sig = if sig_figs == 0 { 4 } else { sig_figs };
    let total = job.variants.len();
    match job.status {
        SolveJobStatus::Running => {
            let record = active_variant_index.and_then(|i| job.variants.get(i));
            // An option value names itself; only a bare number needs a unit.
            let head = match record {
                Some(r) => {
                    let unit = if r.value_label.is_none() && value_unit != "-" {
                        format!(" {value_unit}")
                    } else {
                        String::new()
                    };
                    format!(
                        "Running variant {}/{total} · value {}{unit}",
                        r.index + 1,
                        format_sweep_value(&r.value, r.value_label.as_deref(), sig)
                    )
                }
                None => format!("Running · {}/{total} completed", job.progress.completed),
            };
            match active_progress {
                Some(ProgressPayload::Steady {
                    iteration,
                    residual,
                }) => format!(
                    "{head} · iter {iteration} · residual {}",
                    format_sig(*residual, 2)
                ),
                Some(ProgressPayload::Transient { time, end_time, .. }) => format!(
                    "{head} · t = {} s / {} s",
                    format_sig(*time, 3),
                    format_sig(*end_time, 3)
                ),
                None => head,
            }
        }
        SolveJobStatus::Pending => {
            let kept = job.progress.completed;
            if kept > 0 {
                format!("Ready to rerun · {kept}/{total} completed results kept")
            } else {
                format!("Ready to run · {total} variants")
            }
        }
        _ => job
            .summary
            .clone()
            .unwrap_or_else(|| job.status.label().to_string()),
    }
}

/* ------------------------------------------------------------------ */
/* CSV export                                                          */
/* ------------------------------------------------------------------ */

fn num(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => js_number_to_string(x),
        _ => String::new(),
    }
}

fn scaled(scale: &ScaleChoice, v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => js_number_to_string(scale.convert(x)),
        _ => String::new(),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CsvOptions<'a> {
    pub unit_prefs: Option<&'a UnitPreferences>,
    /// Epoch ms stamped into the `# generated` comment.
    pub now: i64,
}

/// The unit symbol of a job's numeric axis (`-` for an option sweep).
pub fn job_value_unit(job: &SolveJob) -> String {
    match resolve_sweep_target(&job.base_config, job.sweep.target()) {
        Ok(SweepTargetDescriptor::Numeric(d)) => d.unit,
        _ => "-".into(),
    }
}

/// Build the sweep CSV: `# key=value` provenance comments (base config hash,
/// target, the axis definition, status), one header row, and ONE row per variant:
/// failed, cancelled and pending variants keep their rows with empty result
/// columns.  A range sweep's value column is config-native (unit in the header);
/// an option sweep's carries the option id, with the display name in an extra
/// `value_label` column, because an id identifies the choice and a label is what
/// reads.  Pressure / temperature / peak-mdot envelope columns honour the user's
/// unit preferences through ONE resolved scale per column (unit in the header);
/// everything else is raw SI.
pub fn build_sweep_csv(job: &SolveJob, opts: CsvOptions<'_>) -> String {
    let prefs = opts.unit_prefs;
    let value_unit = job_value_unit(job);
    let option_sweep = job.sweep.is_options();

    let summaries: Vec<_> = job.variants.iter().map(|v| v.summary.as_ref()).collect();
    let p_scale = resolve_scale(
        &summaries
            .iter()
            .flat_map(|s| s.and_then(|s| s.pressure).into_iter())
            .flat_map(|e| [e.min, e.max])
            .collect::<Vec<_>>(),
        QuantityKind::Pressure,
        prefs.map(|p| p.get(QuantityKind::Pressure)),
    );
    let t_scale = resolve_scale(
        &summaries
            .iter()
            .flat_map(|s| s.and_then(|s| s.temperature).into_iter())
            .flat_map(|e| [e.min, e.max])
            .collect::<Vec<_>>(),
        QuantityKind::Temperature,
        prefs.map(|p| p.get(QuantityKind::Temperature)),
    );
    let m_scale = resolve_scale(
        &summaries
            .iter()
            .filter_map(|s| s.and_then(|s| s.peak_abs_mass_flow))
            .collect::<Vec<_>>(),
        QuantityKind::MassFlow,
        prefs.map(|p| p.get(QuantityKind::MassFlow)),
    );

    let mut comments = vec![
        format!("# model={}", csv_comment_value(&job.base_config.meta.name)),
        format!("# generated={}", iso_timestamp(opts.now)),
        format!(
            "# mode={}",
            match job.base_config.settings.mode {
                openflume_core::schema::SolveMode::Steady => "steady",
                openflume_core::schema::SolveMode::Transient => "transient",
            }
        ),
        format!("# sweep_target={}", csv_comment_value(&job.target_label)),
    ];
    match &job.sweep {
        SweepDefinition::Range(r) => {
            comments.push(format!("# sweep_start={}", js_number_to_string(r.start)));
            comments.push(format!("# sweep_end={}", js_number_to_string(r.end)));
            comments.push(format!("# sweep_count={}", js_number_to_string(r.count)));
        }
        SweepDefinition::Options(o) => {
            comments.push(format!(
                "# sweep_options={}",
                csv_comment_value(&o.option_ids.join("|"))
            ));
            comments.push(format!("# sweep_count={}", o.option_ids.len()));
        }
        SweepDefinition::Unsupported { .. } => {}
    }
    comments.push(format!("# sweep_spacing={}", job.sweep.spacing()));
    comments.push(format!("# base_config_hash={}", job.base_config_hash));
    comments.push(format!("# job_status={}", job.status.as_str()));
    comments.push(
        "# note=Session-only parameter sweep; one row per variant; the value column is \
         config-native and envelope columns use the units named in the header."
            .into(),
    );

    let mut header: Vec<String> = vec!["index".into()];
    if option_sweep {
        header.push("value".into());
        header.push("value_label".into());
    } else {
        header.push(format!("value ({value_unit})"));
    }
    header.extend([
        "status".to_string(),
        "converged".into(),
        "mode".into(),
        "iterations".into(),
        "residual".into(),
        "steps".into(),
        "rejected_steps".into(),
        "end_time (s)".into(),
        format!("peak_abs_mdot ({})", m_scale.unit_label()),
        format!("pressure_min ({})", p_scale.unit_label()),
        format!("pressure_max ({})", p_scale.unit_label()),
        format!("temperature_min ({})", t_scale.unit_label()),
        format!("temperature_max ({})", t_scale.unit_label()),
        "duration_ms".into(),
        "config_hash".into(),
        "error".into(),
    ]);

    let rows = job.variants.iter().map(|v| {
        let s = v.summary.as_ref();
        let mut cells: Vec<String> = vec![v.index.to_string()];
        match (&v.value, option_sweep) {
            (SweepValue::Option(id), true) => {
                cells.push(csv_text_cell(id));
                cells.push(csv_text_cell(v.value_label.as_deref().unwrap_or("")));
            }
            (SweepValue::Number(n), true) => {
                cells.push(csv_text_cell(&js_number_to_string(*n)));
                cells.push(csv_text_cell(v.value_label.as_deref().unwrap_or("")));
            }
            (SweepValue::Number(n), false) => cells.push(js_number_to_string(*n)),
            (SweepValue::Option(id), false) => cells.push(id.clone()),
        }
        cells.extend([
            v.status.as_str().to_string(),
            s.map_or("", |s| if s.converged { "yes" } else { "no" })
                .to_string(),
            s.map_or("", |s| s.mode.as_str()).to_string(),
            s.and_then(|s| s.iterations)
                .map_or(String::new(), |i| i.to_string()),
            num(s.and_then(|s| s.residual)),
            s.and_then(|s| s.steps)
                .map_or(String::new(), |i| i.to_string()),
            s.and_then(|s| s.rejected_steps)
                .map_or(String::new(), |i| i.to_string()),
            num(s.and_then(|s| s.end_time)),
            scaled(&m_scale, s.and_then(|s| s.peak_abs_mass_flow)),
            scaled(&p_scale, s.and_then(|s| s.pressure).map(|e| e.min)),
            scaled(&p_scale, s.and_then(|s| s.pressure).map(|e| e.max)),
            scaled(&t_scale, s.and_then(|s| s.temperature).map(|e| e.min)),
            scaled(&t_scale, s.and_then(|s| s.temperature).map(|e| e.max)),
            num(v.duration_ms),
            v.config_hash.clone(),
            csv_text_cell(v.error.as_deref().unwrap_or("")),
        ]);
        cells.join(",")
    });

    let mut lines = comments;
    lines.push(header.join(","));
    lines.extend(rows);
    lines.join("\n")
}

/// Download name: model stem + swept field + base-hash prefix.
pub fn sweep_csv_filename(job: &SolveJob) -> String {
    let mut field = String::new();
    let mut in_sep = false;
    for ch in job.sweep.target().field().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
            field.push(ch);
            in_sep = false;
        } else if !in_sep {
            field.push('_');
            in_sep = true;
        }
    }
    format!(
        "{}-sweep-{field}-{}.csv",
        safe_filename(&job.base_config.meta.name),
        &job.base_config_hash[..job.base_config_hash.len().min(8)]
    )
}

/// The job as JSON: the same provenance and one object per variant as the CSV,
/// but with the raw (SI) numbers and the full summary.
pub fn build_sweep_json(job: &SolveJob, now: i64) -> String {
    use serde_json::{Value, json};

    let env = |e: Option<ValueEnvelope>| -> Value {
        e.map_or(Value::Null, |e| json!({ "min": e.min, "max": e.max }))
    };
    let sweep = match &job.sweep {
        SweepDefinition::Range(r) => json!({
            "spacing": "linear", "target": r.target, "start": r.start, "end": r.end,
            "count": r.count,
        }),
        SweepDefinition::Options(o) => json!({
            "spacing": "options", "target": o.target, "optionIds": o.option_ids,
        }),
        SweepDefinition::Unsupported { target, spacing } => {
            json!({ "spacing": spacing, "target": target })
        }
    };
    let variants: Vec<Value> = job
        .variants
        .iter()
        .map(|v| {
            let s = v.summary.as_ref();
            json!({
                "index": v.index,
                "value": match &v.value {
                    SweepValue::Number(n) => json!(n),
                    SweepValue::Option(id) => json!(id),
                },
                "valueLabel": v.value_label,
                "status": v.status.as_str(),
                "converged": s.map(|s| s.converged),
                "mode": s.map(|s| s.mode.as_str()),
                "iterations": s.and_then(|s| s.iterations),
                "residual": s.and_then(|s| s.residual).filter(|r| r.is_finite()),
                "steps": s.and_then(|s| s.steps),
                "rejectedSteps": s.and_then(|s| s.rejected_steps),
                "endTime": s.and_then(|s| s.end_time),
                "peakAbsMassFlow": s.and_then(|s| s.peak_abs_mass_flow),
                "pressure": env(s.and_then(|s| s.pressure)),
                "temperature": env(s.and_then(|s| s.temperature)),
                "durationMs": v.duration_ms,
                "configHash": v.config_hash,
                "error": v.error,
            })
        })
        .collect();
    let doc = json!({
        "model": job.base_config.meta.name,
        "generated": iso_timestamp(now),
        "mode": job.base_config.settings.mode,
        "targetLabel": job.target_label,
        "sweep": sweep,
        "baseConfigHash": job.base_config_hash,
        "status": job.status.as_str(),
        "summary": job.summary,
        "note": "Session-only parameter sweep; values and envelopes are config-native SI.",
        "variants": variants,
    });
    serde_json::to_string_pretty(&doc).expect("a JSON value serializes")
}

/// Download name of the JSON export (the CSV name with a `.json` extension).
pub fn sweep_json_filename(job: &SolveJob) -> String {
    let csv = sweep_csv_filename(job);
    format!("{}.json", csv.trim_end_matches(".csv"))
}
