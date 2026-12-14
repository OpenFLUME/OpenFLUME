//! Port of `sweepUi.test.ts`: the pure UI policy of the Sweep workspace — target
//! keys, preselection, grouping and filtering, default ranges, input parsing,
//! row formatting, the progress line and the CSV export.
mod common;

use common::decode;
use common::sweep_fixtures::thermal_config;
use openflume_app::state::provenance::config_hash;
use openflume_app::state::selection::Selection;
use openflume_app::state::solve::ProgressPayload;
use openflume_app::state::sweep::ui_policy::*;
use openflume_app::state::sweep::{
    NumericSweepDescriptor, OptionSweepDescriptor, SolveJob, SolveJobStatus, SummaryMode,
    SweepBounds, SweepDefinition, SweepJobResult, SweepProgress, SweepTarget,
    SweepTargetDescriptor, SweepValue, SweepVariantRecord, ValueEnvelope, VariantSummary,
    list_sweep_targets,
};
use openflume_app::state::units::{QuantityKind, si_preset};
use openflume_core::schema::NetworkConfig;
use serde_json::json;
use std::sync::Arc;

// ── fixtures ───────────────────────────────────────────────────────────────

fn base_config() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "Sweep UI", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
            { "id": "out", "type": "boundary", "x": 100, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "out",
              "component": { "type": "valve", "area": 1e-4, "cd": 0.6, "position": 0.5 } },
            { "id": "b2", "from": "in", "to": "out",
              "component": { "type": "pipe", "length": 2, "diameter": 0.02, "roughness": 1e-5 } }
        ],
        "conductors": [
            { "id": "c1", "from": "in", "to": "out",
              "type": { "kind": "radiation", "emissivity": 0.8, "area": 0.03, "viewFactor": 0.5 } }
        ]
    }))
}

fn fake_descriptor(current: f64, bounds: Option<SweepBounds>) -> NumericSweepDescriptor {
    NumericSweepDescriptor {
        target: SweepTarget::node("in", "pressure"),
        label: "Node in · pressure".into(),
        quantity: QuantityKind::Pressure,
        unit: "Pa".into(),
        current_value: current,
        bounds,
    }
}

fn steady_summary() -> VariantSummary {
    VariantSummary {
        mode: SummaryMode::Steady,
        converged: true,
        aborted: false,
        user_terminated: false,
        iterations: Some(7),
        residual: Some(1.2e-9),
        steps: None,
        rejected_steps: None,
        min_dt: None,
        max_dt: None,
        end_time: None,
        reached_end: None,
        pressure: Some(ValueEnvelope { min: 1e5, max: 2e5 }),
        temperature: Some(ValueEnvelope {
            min: 300.0,
            max: 300.5,
        }),
        peak_abs_mass_flow: Some(0.5),
    }
}

fn transient_summary(f: impl FnOnce(&mut VariantSummary)) -> VariantSummary {
    let mut s = VariantSummary {
        mode: SummaryMode::Transient,
        iterations: None,
        residual: None,
        steps: Some(10),
        rejected_steps: Some(2),
        end_time: Some(5.0),
        reached_end: Some(true),
        pressure: Some(ValueEnvelope { min: 1e5, max: 3e5 }),
        temperature: None,
        peak_abs_mass_flow: Some(1.25),
        ..steady_summary()
    };
    f(&mut s);
    s
}

fn record(
    index: usize,
    value: f64,
    hash: &str,
    status: SolveJobStatus,
    summary: Option<VariantSummary>,
    error: Option<&str>,
    duration: Option<f64>,
) -> SweepVariantRecord {
    SweepVariantRecord {
        index,
        value: SweepValue::Number(value),
        value_label: None,
        config_hash: hash.into(),
        status,
        error: error.map(str::to_string),
        summary,
        result: None,
        diary: None,
        started_at: None,
        duration_ms: duration,
    }
}

fn fake_job() -> SolveJob {
    let base = base_config();
    SolveJob {
        id: "job-1".into(),
        status: SolveJobStatus::Completed,
        base_config_hash: config_hash(&base),
        base_config: Arc::new(base),
        sweep: SweepDefinition::range(SweepTarget::branch("b2", "diameter"), 0.01, 0.03, 3.0),
        target_label: "Pipe b2 · diameter".into(),
        variants: vec![
            record(
                0,
                0.01,
                "aaa",
                SolveJobStatus::Completed,
                Some(steady_summary()),
                None,
                Some(12.0),
            ),
            // Comma in the error exercises CSV quoting.
            record(
                1,
                0.02,
                "bbb",
                SolveJobStatus::Failed,
                None,
                Some("solver exploded, badly"),
                Some(2500.0),
            ),
            record(
                2,
                0.03,
                "ccc",
                SolveJobStatus::Completed,
                Some(VariantSummary {
                    converged: false,
                    ..steady_summary()
                }),
                None,
                Some(1500.0),
            ),
        ],
        created_at: 1000,
        started_at: Some(1000),
        finished_at: Some(5000),
        duration_ms: Some(4000.0),
        progress: SweepProgress {
            completed: 2,
            total: 3,
        },
        error: None,
        result: Some(SweepJobResult {
            total: 3,
            completed: 2,
            failed: 1,
            converged: 1,
        }),
        summary: Some("2/3 completed · 1 failed · 1 converged".into()),
    }
}

fn descriptors() -> Vec<SweepTargetDescriptor> {
    list_sweep_targets(&base_config())
}

fn refs(d: &[SweepTargetDescriptor]) -> Vec<&SweepTargetDescriptor> {
    d.iter().collect()
}

// ── target keys ────────────────────────────────────────────────────────────

#[test]
fn target_keys_round_trip_every_family_including_correlation_sub_fields() {
    let targets: Vec<SweepTarget> = descriptors().iter().map(|d| d.target().clone()).collect();
    assert!(!targets.is_empty());
    for t in &targets {
        assert_eq!(parse_target_key(&target_key(t)).as_ref(), Some(t));
    }
    let corr = SweepTarget::conductor("c1", "correlation.diameter");
    assert_eq!(parse_target_key(&target_key(&corr)), Some(corr));
}

#[test]
fn target_keys_are_the_canonical_json_with_a_fixed_key_order() {
    assert_eq!(
        target_key(&SweepTarget::node("in", "pressure")),
        r#"{"kind":"node","id":"in","field":"pressure"}"#
    );
    assert_eq!(
        target_key(&SweepTarget::settings("dt")),
        r#"{"kind":"settings","field":"dt"}"#
    );
    assert_eq!(
        target_key(&SweepTarget::solid_node("w", "cp.material")),
        r#"{"kind":"solidNode","id":"w","field":"cp.material"}"#
    );
}

#[test]
fn malformed_target_keys_parse_to_none() {
    assert_eq!(parse_target_key("not json"), None);
    assert_eq!(parse_target_key(r#"{"kind":"node"}"#), None); // missing field
    assert_eq!(
        parse_target_key(r#"{"kind":"node","field":"pressure"}"#),
        None
    ); // missing id
    assert_eq!(
        parse_target_key(r#"{"kind":"weird","id":"x","field":"y"}"#),
        None
    );
}

// ── preselection / grouping / filtering ────────────────────────────────────

#[test]
fn preselects_the_first_enumerated_field_of_the_selected_element() {
    let d = descriptors();
    let pick = |sel: Selection| preselect_target(&d, &sel).map(|x| x.target().clone());
    assert_eq!(
        pick(Selection::Node("in".into())),
        Some(SweepTarget::node("in", "pressure"))
    );
    assert_eq!(
        pick(Selection::Branch("b1".into())),
        Some(SweepTarget::branch("b1", "area"))
    );
    assert_eq!(
        pick(Selection::Branch("b2".into())),
        Some(SweepTarget::branch("b2", "length"))
    );
    assert_eq!(
        pick(Selection::Conductor("c1".into())),
        Some(SweepTarget::conductor("c1", "emissivity"))
    );
}

#[test]
fn falls_back_to_the_first_target_for_none_group_and_unknown_selections() {
    let d = descriptors();
    let first = &d[0];
    assert!(std::ptr::eq(
        preselect_target(&d, &Selection::None).unwrap(),
        first
    ));
    assert!(std::ptr::eq(
        preselect_target(&d, &Selection::Group("g1".into())).unwrap(),
        first
    ));
    assert!(std::ptr::eq(
        preselect_target(&d, &Selection::Branch("ghost".into())).unwrap(),
        first
    ));
}

#[test]
fn preselection_is_none_when_nothing_is_sweepable() {
    assert!(preselect_target(&[], &Selection::None).is_none());
}

#[test]
fn groups_by_family_in_enumeration_order_omitting_empty_families() {
    let d = descriptors();
    let groups = group_sweep_targets(&refs(&d));
    assert_eq!(
        groups.iter().map(|g| g.label).collect::<Vec<_>>(),
        vec!["Settings", "Fluid nodes", "Branches", "Conductors"]
    );
    assert!(
        groups[1]
            .targets
            .iter()
            .all(|t| matches!(t.target(), SweepTarget::Node { .. }))
    );
}

#[test]
fn filters_case_insensitively_on_the_human_label_and_passes_blank_queries() {
    let d = descriptors();
    assert_eq!(filter_sweep_targets(&d, "  ").len(), d.len());
    let pipes = filter_sweep_targets(&d, "pipe");
    assert!(!pipes.is_empty());
    assert!(
        pipes
            .iter()
            .all(|t| t.label().to_lowercase().contains("pipe"))
    );
    assert_eq!(
        filter_sweep_targets(&d, "VALVE"),
        filter_sweep_targets(&d, "valve")
    );
}

// ── defaults / parsing ─────────────────────────────────────────────────────

#[test]
fn default_range_is_plus_minus_ten_percent_with_the_default_count() {
    let r = default_sweep_range(&fake_descriptor(300000.0, None));
    assert_eq!(
        r,
        DefaultRange {
            start: 270000.0,
            end: 330000.0,
            count: DEFAULT_SWEEP_COUNT
        }
    );
    assert_eq!(DEFAULT_SWEEP_COUNT, 5);
}

#[test]
fn default_range_mirrors_the_band_for_negative_values() {
    let mut d = fake_descriptor(-3.0, None);
    d.quantity = QuantityKind::Length;
    d.unit = "m".into();
    let r = default_sweep_range(&d);
    assert!((r.start - -3.3).abs() < 1e-12);
    assert!((r.end - -2.7).abs() < 1e-12);
}

#[test]
fn default_range_uses_bounds_or_zero_one_when_the_current_value_is_zero() {
    let r = default_sweep_range(&fake_descriptor(
        0.0,
        Some(SweepBounds {
            min: Some(0.0),
            max: Some(1.0),
        }),
    ));
    assert_eq!((r.start, r.end), (0.0, 1.0));
    let r = default_sweep_range(&fake_descriptor(0.0, None));
    assert_eq!((r.start, r.end), (0.0, 1.0));
    // Degenerate equal bounds are widened rather than producing an empty range.
    let r = default_sweep_range(&fake_descriptor(
        0.0,
        Some(SweepBounds {
            min: Some(2.0),
            max: Some(2.0),
        }),
    ));
    assert_eq!((r.start, r.end), (2.0, 3.0));
}

#[test]
fn parses_finite_numbers_and_rejects_blanks_and_garbage() {
    assert_eq!(parse_sweep_number("0.1"), Some(0.1));
    assert_eq!(parse_sweep_number(" 2e5 "), Some(200000.0));
    assert_eq!(parse_sweep_number("-3.5"), Some(-3.5));
    assert_eq!(parse_sweep_number(""), None);
    assert_eq!(parse_sweep_number("abc"), None);
    assert_eq!(parse_sweep_number("Infinity"), None);
}

#[test]
fn count_input_requires_an_integer_and_leaves_the_range_to_validation() {
    assert_eq!(parse_count_input("5"), Some(5.0));
    // A structural error surfaces via validate_sweep_definition.
    assert_eq!(parse_count_input("0"), Some(0.0));
    assert_eq!(parse_count_input("30"), Some(30.0));
    assert_eq!(parse_count_input("2.5"), None);
    assert_eq!(parse_count_input(""), None);
}

// ── row formatting ─────────────────────────────────────────────────────────

#[test]
fn formats_durations_as_ms_and_seconds() {
    assert_eq!(format_duration_ms(None), "—");
    assert_eq!(format_duration_ms(Some(12.0)), "12 ms");
    assert_eq!(format_duration_ms(Some(1500.0)), "1.5 s");
}

#[test]
fn formats_a_completed_steady_row_with_envelopes_in_si_prefs() {
    let r = record(
        0,
        0.02,
        "x",
        SolveJobStatus::Completed,
        Some(steady_summary()),
        None,
        Some(12.0),
    );
    let prefs = si_preset();
    let row = format_variant_row(
        &r,
        RowFormat {
            unit_prefs: Some(&prefs),
            sig_figs: 0,
        },
    );
    assert_eq!(row.value, "0.02");
    assert_eq!(row.status, SolveJobStatus::Completed);
    assert_eq!(row.converged, "yes");
    assert_eq!(row.detail, "7 iter · res 1.2e-9");
    // Base-SI prefs auto-scale (the format convention).
    assert_eq!(row.peak_mdot, "500 g/s");
    assert_eq!(row.pressure, "100 kPa – 200 kPa");
    assert_eq!(row.temperature, "300 K – 300.5 K");
    assert_eq!(row.duration, "12 ms");
    assert_eq!(row.error, "");
}

#[test]
fn honors_unit_preferences_for_envelope_columns() {
    let r = record(
        0,
        1.0,
        "x",
        SolveJobStatus::Completed,
        Some(steady_summary()),
        None,
        None,
    );
    let mut prefs = si_preset();
    prefs.set(QuantityKind::Pressure, "bar");
    prefs.set(QuantityKind::Temperature, "C");
    let row = format_variant_row(
        &r,
        RowFormat {
            unit_prefs: Some(&prefs),
            sig_figs: 0,
        },
    );
    assert_eq!(row.pressure, "1 bar – 2 bar");
    assert!(row.temperature.contains("°C"), "{}", row.temperature);
}

#[test]
fn formats_a_transient_row_with_steps_rejected_and_end_reached_nuance() {
    let ok = record(
        1,
        1.0,
        "x",
        SolveJobStatus::Completed,
        Some(transient_summary(|_| {})),
        None,
        None,
    );
    assert_eq!(
        format_variant_row(&ok, RowFormat::default()).detail,
        "10 steps · 2 rejected"
    );
    let incomplete = SweepVariantRecord {
        summary: Some(transient_summary(|s| s.reached_end = Some(false))),
        ..ok.clone()
    };
    assert_eq!(
        format_variant_row(&incomplete, RowFormat::default()).detail,
        "10 steps · 2 rejected · incomplete"
    );
    let aborted = SweepVariantRecord {
        summary: Some(transient_summary(|s| s.aborted = true)),
        ..ok
    };
    assert!(
        format_variant_row(&aborted, RowFormat::default())
            .detail
            .contains("aborted")
    );
}

#[test]
fn shows_the_error_as_the_detail_for_failed_variants_and_dashes_elsewhere() {
    let failed = record(
        1,
        0.02,
        "x",
        SolveJobStatus::Failed,
        None,
        Some("solver exploded"),
        None,
    );
    let row = format_variant_row(&failed, RowFormat::default());
    assert_eq!(row.detail, "solver exploded");
    assert_eq!(row.converged, "—");
    assert_eq!(row.peak_mdot, "—");
    assert_eq!(row.pressure, "—");
    assert_eq!(row.error, "solver exploded");
}

#[test]
fn marks_pending_and_running_rows() {
    let pending = record(0, 1.0, "x", SolveJobStatus::Pending, None, None, None);
    assert_eq!(
        format_variant_row(&pending, RowFormat::default()).detail,
        "—"
    );
    let running = SweepVariantRecord {
        status: SolveJobStatus::Running,
        ..pending
    };
    assert_eq!(
        format_variant_row(&running, RowFormat::default()).detail,
        "solving…"
    );
}

// ── progress line ──────────────────────────────────────────────────────────

fn running_job() -> SolveJob {
    SolveJob {
        status: SolveJobStatus::Running,
        ..fake_job()
    }
}

#[test]
fn describes_the_in_flight_variant_with_steady_progress_detail() {
    let line = sweep_progress_line(
        &running_job(),
        Some(1),
        Some(&ProgressPayload::Steady {
            iteration: 4,
            residual: 1e-7,
        }),
        "m",
        0,
    );
    assert_eq!(
        line,
        "Running variant 2/3 · value 0.02 m · iter 4 · residual 1e-7"
    );
}

#[test]
fn describes_transient_progress_detail() {
    let line = sweep_progress_line(
        &running_job(),
        Some(0),
        Some(&ProgressPayload::Transient {
            step: 10,
            total_steps: None,
            time: 0.5,
            end_time: 5.0,
            dt: None,
            partial: None,
        }),
        "-",
        0,
    );
    assert_eq!(line, "Running variant 1/3 · value 0.01 · t = 0.5 s / 5 s");
}

#[test]
fn falls_back_to_the_frozen_summary_at_terminal_states_and_a_ready_line_when_pending() {
    assert_eq!(
        sweep_progress_line(&fake_job(), None, None, "m", 0),
        "2/3 completed · 1 failed · 1 converged"
    );
    let pending = SolveJob {
        status: SolveJobStatus::Pending,
        progress: SweepProgress {
            completed: 0,
            total: 3,
        },
        ..fake_job()
    };
    assert_eq!(
        sweep_progress_line(&pending, None, None, "m", 0),
        "Ready to run · 3 variants"
    );
    let kept = SolveJob {
        progress: SweepProgress {
            completed: 2,
            total: 3,
        },
        ..pending
    };
    assert_eq!(
        sweep_progress_line(&kept, None, None, "m", 0),
        "Ready to rerun · 2/3 completed results kept"
    );
}

// ── CSV export ─────────────────────────────────────────────────────────────

#[test]
fn csv_emits_provenance_comments_a_unit_labeled_header_and_one_row_per_variant() {
    let job = fake_job();
    let prefs = si_preset();
    let csv = build_sweep_csv(
        &job,
        CsvOptions {
            unit_prefs: Some(&prefs),
            now: 1_700_000_000_000,
        },
    );
    let lines: Vec<&str> = csv.split('\n').collect();

    assert_eq!(lines[0], "# model=Sweep UI");
    assert!(lines.contains(&format!("# base_config_hash={}", job.base_config_hash).as_str()));
    assert!(lines.contains(&"# sweep_target=Pipe b2 · diameter"));
    assert!(lines.contains(&"# sweep_start=0.01"));
    assert!(lines.contains(&"# sweep_end=0.03"));
    assert!(lines.contains(&"# sweep_count=3"));
    assert!(lines.contains(&"# sweep_spacing=linear"));
    assert!(lines.contains(&"# job_status=completed"));
    assert!(lines.contains(&"# generated=2023-11-14T22:13:20.000Z"));

    let header_idx = lines.iter().position(|l| l.starts_with("index,")).unwrap();
    let header = lines[header_idx];
    assert!(header.contains("value (m)"), "{header}"); // pipe diameter: config-native metres
    assert!(header.contains("pressure_min (kPa)"), "{header}"); // auto-scaled SI display unit
    assert!(header.contains("temperature_min (K)"), "{header}");
    assert!(header.contains("peak_abs_mdot (g/s)"), "{header}"); // 0.5 kg/s auto-scales to g/s

    let rows = &lines[header_idx + 1..];
    assert_eq!(rows.len(), 3); // failures keep their rows
    let first: Vec<&str> = rows[0].split(',').collect();
    assert_eq!(first[0], "0");
    assert_eq!(first[1], "0.01"); // raw full-precision config-native value
    assert_eq!(first[2], "completed");
    assert_eq!(first[3], "yes");
    assert_eq!(first[4], "steady");
    assert_eq!(first[5], "7");
    assert_eq!(first[11], "100"); // 1e5 Pa → 100 kPa in the resolved column scale
    assert_eq!(first[16], "aaa");

    // The failed row keeps status and quoted error, with empty result cells.
    assert!(rows[1].contains("failed"));
    assert!(rows[1].contains("\"solver exploded, badly\""));
    assert_eq!(rows[1].split(',').nth(3).unwrap(), "");

    // Non-converged completed variant reports converged=no.
    assert_eq!(rows[2].split(',').nth(3).unwrap(), "no");
}

#[test]
fn csv_honors_explicit_unit_preferences_in_envelope_headers_and_values() {
    let mut prefs = si_preset();
    prefs.set(QuantityKind::Pressure, "bar");
    let csv = build_sweep_csv(
        &fake_job(),
        CsvOptions {
            unit_prefs: Some(&prefs),
            now: 0,
        },
    );
    let lines: Vec<&str> = csv.split('\n').collect();
    let hi = lines.iter().position(|l| l.starts_with("index,")).unwrap();
    assert!(lines[hi].contains("pressure_min (bar)"));
    assert_eq!(lines[hi + 1].split(',').nth(11).unwrap(), "1"); // 1e5 Pa → 1 bar
}

#[test]
fn csv_neutralizes_spreadsheet_formula_triggers_in_the_free_text_error_column() {
    for trigger in ["=", "+", "-", "@", "\t"] {
        let mut job = fake_job();
        job.variants[1].error = Some(format!("{trigger}HYPERLINK(\"http://x\")"));
        let csv = build_sweep_csv(&job, CsvOptions::default());
        let lines: Vec<&str> = csv.split('\n').collect();
        let hi = lines.iter().position(|l| l.starts_with("index,")).unwrap();
        let row = lines[hi + 2]; // variant 1
        assert!(row.contains(&format!("'{trigger}HYPERLINK(")), "{row}");
        assert!(!row.contains(&format!("\"{trigger}HYPERLINK")), "{row}");
    }
    // A quote in a triggered cell is still RFC-4180 escaped after the prefix.
    let mut job = fake_job();
    job.variants[1].error = Some("=\"x\"".into());
    let csv = build_sweep_csv(&job, CsvOptions::default());
    assert!(csv.contains("\"'=\"\"x\"\"\""), "{csv}");
}

#[test]
fn csv_filename_is_filesystem_safe_and_carries_the_swept_field_and_hash_prefix() {
    let job = fake_job();
    let name = sweep_csv_filename(&job);
    assert_eq!(
        name,
        format!("Sweep_UI-sweep-diameter-{}.csv", &job.base_config_hash[..8])
    );
    assert!(
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    );
}

// ── option axes ────────────────────────────────────────────────────────────

fn option_descriptor_of(cfg: &NetworkConfig, label: &str) -> OptionSweepDescriptor {
    list_sweep_targets(cfg)
        .into_iter()
        .find(|t| t.label() == label)
        .and_then(|t| t.as_options().cloned())
        .unwrap_or_else(|| panic!("no option target {label}"))
}

fn option_record(
    index: usize,
    id: &str,
    label: &str,
    hash: &str,
    status: SolveJobStatus,
    error: Option<&str>,
    duration: f64,
) -> SweepVariantRecord {
    SweepVariantRecord {
        value: SweepValue::Option(id.into()),
        value_label: Some(label.into()),
        summary: (status == SolveJobStatus::Completed).then(steady_summary),
        ..record(index, 0.0, hash, status, None, error, Some(duration))
    }
}

/// Option-axis twin of `fake_job`: three materials, one of them failed.
fn fake_option_job() -> SolveJob {
    let base = thermal_config("Sweep Options");
    SolveJob {
        base_config_hash: config_hash(&base),
        base_config: Arc::new(base),
        sweep: SweepDefinition::options(
            SweepTarget::solid_node("wall", "cp.material"),
            &["current", "ofhc-copper", "ptfe"],
        ),
        target_label: "Solid node wall · cp material".into(),
        variants: vec![
            option_record(
                0,
                "current",
                "Current — 385 J/(kg·K)",
                "aaa",
                SolveJobStatus::Completed,
                None,
                12.0,
            ),
            option_record(
                1,
                "ofhc-copper",
                "OFHC copper",
                "bbb",
                SolveJobStatus::Failed,
                Some("solver exploded, badly"),
                2500.0,
            ),
            option_record(
                2,
                "ptfe",
                "PTFE (Teflon)",
                "ccc",
                SolveJobStatus::Completed,
                None,
                1500.0,
            ),
        ],
        ..fake_job()
    }
}

#[test]
fn marks_every_option_that_validates_on_its_own_and_preselects_those() {
    let cfg = thermal_config("Sweep Options");
    let d = option_descriptor_of(&cfg, "Solid node wall · cp material");
    let validity = check_sweep_options(&cfg, &d);
    assert_eq!(validity.len(), d.options.len());
    assert!(validity.iter().all(|v| v.ok));
    assert_eq!(
        default_option_selection(&cfg, &d),
        d.options.iter().map(|o| o.id.clone()).collect::<Vec<_>>()
    );
}

#[test]
fn reports_the_model_validation_reason_for_an_option_that_cannot_be_used() {
    let cfg = thermal_config("Sweep Options");
    let d = option_descriptor_of(&cfg, "Convection cwall · heat-transfer model");
    let validity = check_sweep_options(&cfg, &d);

    // The chilldown closures need an axial position this conductor lacks.
    let darr = validity.iter().find(|v| v.id == "darrHartwig").unwrap();
    assert!(!darr.ok);
    assert!(darr.error.as_deref().unwrap().contains("axialPosition"));
    assert!(
        validity
            .iter()
            .find(|v| v.id == "dittusBoelter")
            .unwrap()
            .ok
    );

    // Only the usable ones are preselected, so the form runs as offered.
    assert_eq!(
        default_option_selection(&cfg, &d),
        vec!["dittusBoelter", "miropolskii"]
    );
}

#[test]
fn falls_back_to_the_current_option_when_nothing_validates() {
    let mut v = serde_json::to_value(thermal_config("Sweep Options")).unwrap();
    // Named correlations require the realFluid model; on an incompressible fluid
    // every choice fails, and the axis still must not be empty.
    v["fluid"] = json!({ "model": "incompressible", "preset": "water" });
    let cfg: NetworkConfig = serde_json::from_value(v).unwrap();
    let d = option_descriptor_of(&cfg, "Convection cwall · heat-transfer model");
    assert!(check_sweep_options(&cfg, &d).iter().all(|v| !v.ok));
    assert_eq!(default_option_selection(&cfg, &d), vec!["dittusBoelter"]);
}

#[test]
fn toggles_membership_while_preserving_selection_order() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(toggle_option_id(&s(&["a", "b"]), "c"), s(&["a", "b", "c"]));
    assert_eq!(toggle_option_id(&s(&["a", "b", "c"]), "b"), s(&["a", "c"]));
}

#[test]
fn prefers_the_frozen_option_label_and_falls_back_to_formatted_numbers() {
    assert_eq!(
        format_sweep_value(
            &SweepValue::Option("ofhc-copper".into()),
            Some("OFHC copper"),
            4
        ),
        "OFHC copper"
    );
    assert_eq!(
        format_sweep_value(&SweepValue::Number(0.012345), None, 3),
        "0.0123"
    );
    // A label-less option id still reads as itself rather than as NaN.
    assert_eq!(
        format_sweep_value(&SweepValue::Option("ptfe".into()), None, 4),
        "ptfe"
    );
}

#[test]
fn names_the_option_instead_of_a_number_in_variant_rows_and_the_progress_line() {
    let job = fake_option_job();
    assert_eq!(
        format_variant_row(&job.variants[0], RowFormat::default()).value,
        "Current — 385 J/(kg·K)"
    );
    let line = sweep_progress_line(
        &SolveJob {
            status: SolveJobStatus::Running,
            ..job
        },
        Some(1),
        None,
        "J/(kg·K)",
        0,
    );
    // No unit is appended to a named choice: it is not a measurement.
    assert_eq!(line, "Running variant 2/3 · value OFHC copper");
}

#[test]
fn exports_the_option_id_with_its_label_and_the_selection_as_provenance() {
    let prefs = si_preset();
    let csv = build_sweep_csv(
        &fake_option_job(),
        CsvOptions {
            unit_prefs: Some(&prefs),
            now: 0,
        },
    );
    let lines: Vec<&str> = csv.split('\n').collect();
    assert!(lines.contains(&"# sweep_options=current|ofhc-copper|ptfe"));
    assert!(lines.contains(&"# sweep_count=3"));
    assert!(lines.contains(&"# sweep_spacing=options"));
    assert!(!lines.iter().any(|l| l.starts_with("# sweep_start=")));

    let hi = lines.iter().position(|l| l.starts_with("index,")).unwrap();
    assert!(lines[hi].contains("value,value_label,status"));

    let first: Vec<&str> = lines[hi + 1].split(',').collect();
    assert_eq!(first[0], "0");
    assert_eq!(first[1], "current");
    assert_eq!(first[2], "Current — 385 J/(kg·K)");
    assert_eq!(first[3], "completed");
}

#[test]
fn names_the_swept_field_in_the_download_filename() {
    assert!(sweep_csv_filename(&fake_option_job()).contains("-sweep-cp.material-"));
}

// ── JSON export (an addition to the TypeScript app, which exports CSV only) ──

#[test]
fn json_export_carries_the_provenance_and_one_object_per_variant() {
    let job = fake_job();
    let text = build_sweep_json(&job, 1_700_000_000_000);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["model"], "Sweep UI");
    assert_eq!(v["generated"], "2023-11-14T22:13:20.000Z");
    assert_eq!(v["baseConfigHash"], json!(job.base_config_hash));
    assert_eq!(v["status"], "completed");
    assert_eq!(
        v["sweep"],
        json!({
            "spacing": "linear",
            "target": { "kind": "branch", "id": "b2", "field": "diameter" },
            "start": 0.01, "end": 0.03, "count": 3.0
        })
    );
    let variants = v["variants"].as_array().unwrap();
    assert_eq!(variants.len(), 3);
    assert_eq!(variants[0]["value"], 0.01);
    assert_eq!(variants[0]["converged"], true);
    assert_eq!(variants[0]["pressure"], json!({ "min": 1e5, "max": 2e5 }));
    assert_eq!(variants[1]["status"], "failed");
    assert_eq!(variants[1]["error"], "solver exploded, badly");
    assert!(variants[1]["converged"].is_null());
    assert_eq!(variants[2]["converged"], false);
    assert_eq!(
        sweep_json_filename(&job),
        format!(
            "Sweep_UI-sweep-diameter-{}.json",
            &job.base_config_hash[..8]
        )
    );
}

#[test]
fn json_export_names_option_values_by_id_and_label() {
    let v: serde_json::Value =
        serde_json::from_str(&build_sweep_json(&fake_option_job(), 0)).unwrap();
    assert_eq!(
        v["sweep"]["optionIds"],
        json!(["current", "ofhc-copper", "ptfe"])
    );
    assert_eq!(v["variants"][1]["value"], "ofhc-copper");
    assert_eq!(v["variants"][1]["valueLabel"], "OFHC copper");
}

#[test]
fn returns_undefined_when_nothing_is_sweepable() {
    assert!(preselect_target(&[], &Selection::None).is_none());
}
