//! The Results tab (port of `ResultsPanel.tsx`): run state banners, the channel
//! explorer with its plots, findings, and the secondary disclosures (run details,
//! result tables, solver diary, run history).

mod chart;
pub(crate) mod diary;
mod dock;
mod findings;
mod history;
mod plots;
mod tables;
pub(crate) mod time_control;
pub(crate) mod widgets;

use std::collections::HashMap;

use egui::{RichText, Ui};
use openflume_core::result_findings::{ResultRef, assess_result};
use openflume_core::schema::NetworkConfig;

pub use self::chart::{ChartState, DragMode};
pub use self::dock::{dock_visible, show as dock};
use self::widgets::{banner, disclosure, fact, pill, tone_color};
use crate::state::analysis_shell::{RunStripOutcome, RunStripState, run_strip_view};
use crate::state::channel_export::{
    ChannelCsvOptions, ChannelsExportKind, build_channels_csv, channels_export_filename,
};
use crate::state::channels::list_channels;
use crate::state::diary_presentation::{DiaryExportContext, diary_indicator_text};
use crate::state::fluids_ui::fluids_summary;
use crate::state::format::format_with_unit;
use crate::state::js_fmt::{to_exponential, to_fixed};
use crate::state::provenance::iso_now;
use crate::state::result_tables::{TableContext, result_tables, time_series_csv};
use crate::state::run_history::RunRecord;
use crate::state::selection::Selection;
use crate::state::solve::{ProgressPayload, SolveOutput};
use crate::state::store::{RunStatus, Store};
use crate::state::units::QuantityKind;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;

/// What the shell must do on the Results tab's behalf.
#[derive(Debug, Clone, PartialEq)]
pub enum ResultsAction {
    /// Write a file through the platform.
    Export {
        name: String,
        text: String,
        filter: &'static str,
        ext: &'static str,
    },
    /// Select an element and show it on the canvas.
    Locate(Selection),
    DiscardRun(String),
    DiscardAll,
    /// Open a sweep job's table in the Sweep tab (the outline's Sweeps rows).
    OpenSweepJob(String),
}

#[derive(Default)]
pub struct ResultsUi {
    open: [bool; 4],
    diary_expanded: bool,
    plots: plots::PlotsState,
    history: history::HistoryState,
    table_sorts: HashMap<String, tables::SortState>,
    /// Status line of the last explorer export.
    status: Option<String>,
    /// Set by the run-history "Diary" button: open the diary section next frame.
    show_diary: Option<String>,
    /// The time control's playback (one for the dock and the tab).
    playback: time_control::Playback,
}

impl ResultsUi {
    /// Test hook: whether the time control is playing.
    pub fn playing(&self) -> bool {
        self.playback.playing
    }

    /// Test hook: the chart state (zoom nonce, drag mode, toggles, hidden
    /// series) of a plot, once it has been drawn.
    pub fn chart_state(&self, plot_id: &str) -> Option<&ChartState> {
        self.plots.charts.get(plot_id)
    }
}

/// The displayed run, resolved once per frame for the tab and the dock.
pub(crate) struct Displayed {
    /// The final result, else the live / partial trajectory.
    pub shown: std::sync::Arc<SolveOutput>,
    /// True while what is shown is the live trajectory (no final result).
    pub is_live: bool,
    pub config: std::sync::Arc<NetworkConfig>,
    pub inventory: Vec<crate::state::channels::ChannelDescriptor>,
    pub selected_record: Option<RunRecord>,
    pub baseline: Option<RunRecord>,
    pub history: Vec<RunRecord>,
}

pub(crate) fn displayed(store: &Store) -> Option<Displayed> {
    let r = store.results();
    let shown = r.result.clone().or(r.live_result.clone())?;
    let config = r
        .result_config
        .clone()
        .unwrap_or_else(|| std::sync::Arc::new(store.config().clone()));
    Some(Displayed {
        is_live: r.result.is_none(),
        inventory: list_channels(&config, Some(&shown)),
        config,
        shown,
        selected_record: store.selected_record().cloned(),
        baseline: store.baseline_record().cloned(),
        history: r.run_history.clone(),
    })
}

/// The run strip's inputs (title, outcome, detail) for the displayed run.
pub(crate) fn strip_state(store: &Store, d: Option<&Displayed>) -> RunStripState {
    let r = store.results();
    let status = r.run_status;
    let running = status == RunStatus::Running;
    let cancelled = status == RunStatus::Cancelled;
    let is_live = d.is_none_or(|d| d.is_live);
    let (converged, detail, mode_text) = match d.map(|d| &*d.shown) {
        Some(SolveOutput::Steady(s)) => (
            Some(s.converged),
            Some(format!(
                "{} iter · res {}",
                s.iterations,
                to_exponential(s.residual, 2)
            )),
            "steady",
        ),
        Some(SolveOutput::Transient(t)) if !is_live => (
            Some(t.converged),
            Some(format!("{} accepted steps", t.times.len())),
            "transient",
        ),
        Some(SolveOutput::Transient(t)) => (
            None,
            t.times.last().map(|x| format!("t = {} s", to_fixed(*x, 2))),
            "transient",
        ),
        None => (None, None, store.config().settings.mode_str()),
    };
    let outcome = if running {
        Some(RunStripOutcome::Running)
    } else if cancelled {
        Some(RunStripOutcome::Cancelled)
    } else if status == RunStatus::Error {
        Some(RunStripOutcome::Error)
    } else {
        match converged {
            Some(true) if !is_live => Some(RunStripOutcome::Converged),
            Some(false) if !is_live => Some(RunStripOutcome::NotConverged),
            _ => None,
        }
    };
    let selected = store.selected_record();
    let baseline = store.baseline_record();
    let diary = r.result_diary.as_ref();
    RunStripState {
        run_name: selected.map(|r| r.name.clone()),
        mode: Some(mode_text),
        outcome,
        outcome_detail: detail,
        stale: store.result_stale() && !is_live,
        partial: cancelled,
        baseline_name: baseline.map(|b| b.name.clone()),
        run_count: r.run_history.len(),
        diary_event_count: diary.map(|d| d.events.len()),
        diary_warning_count: diary.map_or(0, |d| d.summary.warning_count),
    }
}

/// The findings of a final result (`None` while live).
pub(crate) fn findings_of(
    d: &Displayed,
) -> Option<Vec<openflume_core::result_findings::ResultFinding>> {
    if d.is_live {
        return None;
    }
    let result_ref = match &*d.shown {
        SolveOutput::Steady(s) => ResultRef::Steady(s),
        SolveOutput::Transient(t) => ResultRef::Transient(t),
    };
    Some(assess_result(Some(&d.config), Some(result_ref)))
}

/// The plots of the displayed run (the dock and the tab draw the same).
pub(crate) fn plots_for(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut ResultsUi,
    d: &Displayed,
    table_chip: bool,
    out: &mut Vec<ResultsAction>,
) {
    let selected_id = d.selected_record.as_ref().map(|r| r.id.clone());
    let comparable: Vec<&RunRecord> = d
        .history
        .iter()
        .filter(|r| {
            Some(&r.id) != selected_id.as_ref() && !std::sync::Arc::ptr_eq(&r.result, &d.shown)
        })
        .collect();
    let model_name = d.config.meta.name.clone();
    plots::show(
        ui,
        store,
        &mut st.plots,
        &plots::PlotsInput {
            config: &d.config,
            result: &d.shown,
            inventory: &d.inventory,
            baseline: d.baseline.as_ref(),
            comparable: &comparable,
            primary_run_name: d.selected_record.as_ref().map(|r| r.name.as_str()),
            model_name: &model_name,
            table_chip,
        },
        out,
    );
}

/// The view chips alone, with "Table" active (the steady dock's table view).
pub(crate) fn table_views_row(ui: &mut Ui, store: &mut Store, st: &mut ResultsUi, d: &Displayed) {
    let kinds = crate::state::default_series::result_view_kinds(&d.shown);
    store.ensure_result_views(&kinds);
    plots::views_row(
        ui,
        store,
        &mut st.plots,
        crate::state::channels::result_mode(&d.shown),
        &kinds,
        Some(true),
    );
}

const SUMMARY: usize = 0;
const FINAL: usize = 1;
const DIARY: usize = 2;
const RUNS: usize = 3;

/// Paint the whole tab.
pub fn show(ui: &mut Ui, store: &mut Store, st: &mut ResultsUi) -> Vec<ResultsAction> {
    let mut out = Vec::new();
    theme::tab_page(ui, "results", None, |ui| view(ui, store, st, &mut out));
    if let Some(id) = st.show_diary.take() {
        let _ = id;
        st.open[DIARY] = true;
    }
    out
}

fn view(ui: &mut Ui, store: &mut Store, st: &mut ResultsUi, out: &mut Vec<ResultsAction>) {
    time_control::tick(ui, store, &mut st.playback);
    time_control::keys(ui, store, &mut st.playback, true);
    let r = store.results();
    let status = r.run_status;
    let running = status == RunStatus::Running;
    let cancelled = status == RunStatus::Cancelled;
    let final_result = r.result.clone();
    let live = r.live_result.clone();
    let has_data = final_result.is_some() || live.is_some();
    let stale = store.result_stale();
    let validation_errors = r.validation_errors.clone();
    let progress = r.run_progress.clone();
    let has_history = !r.run_history.is_empty();
    let diary = r.result_diary.clone();
    let display_config: std::sync::Arc<NetworkConfig> = r
        .result_config
        .clone()
        .unwrap_or_else(|| std::sync::Arc::new(store.config().clone()));
    let mode_is_steady = store.config().settings.mode == openflume_core::schema::SolveMode::Steady;

    // ── banners ─────────────────────────────────────────────────────────
    if status == RunStatus::Error {
        let msg = match validation_errors.first() {
            Some(e) => format!("Run failed — {e}"),
            None => "The run failed before producing results.".into(),
        };
        banner(ui, &msg, theme::DANGER);
    }
    if stale && final_result.is_some() {
        banner(
            ui,
            "Results are from an earlier model state. Rerun before using these values for a design decision.",
            theme::WARN,
        );
    }
    if cancelled {
        let at = live.as_deref().and_then(|l| match l {
            SolveOutput::Transient(t) => t.times.last().copied(),
            SolveOutput::Steady(_) => None,
        });
        banner(
            ui,
            &match at {
                Some(t) => format!(
                    "Cancelled at t = {} s — showing partial data",
                    to_fixed(t, 2)
                ),
                None => {
                    "Cancelled before completion — the solver diary holds the partial evidence."
                        .into()
                }
            },
            theme::WARN,
        );
    }
    if running && mode_is_steady {
        let extra = match &progress {
            Some(ProgressPayload::Steady {
                iteration,
                residual,
            }) => format!(
                "   Iter {iteration} | Residual {}",
                to_exponential(*residual, 2)
            ),
            _ => String::new(),
        };
        ui.label(RichText::new(format!("Running steady solve…{extra}")).color(theme::TEXT_2));
        ui.add_space(8.0);
    }

    // ── no data ─────────────────────────────────────────────────────────
    if !has_data && !running {
        if let Some(d) = &diary {
            let badge = diary_indicator_text(d);
            disclosure(
                ui,
                "Solver diary",
                Some((&badge, theme::TEXT_2)),
                &mut st.open[DIARY],
                |ui| {
                    diary::show(
                        ui,
                        d,
                        &DiaryExportContext::default(),
                        &mut st.diary_expanded,
                        out,
                    );
                },
            );
        }
        if has_history {
            let n = store.results().run_history.len().to_string();
            disclosure(
                ui,
                "Run history",
                Some((&n, theme::TEXT_2)),
                &mut st.open[RUNS],
                |ui| {
                    history::show(ui, store, &mut st.history, &mut st.show_diary, out);
                },
            );
        }
        if diary.is_none() {
            widgets::empty_state(
                ui,
                Icon::Play,
                if has_history {
                    "Select a past run to review it, or run the model again."
                } else {
                    "Run a simulation to see results"
                },
            );
        }
        return;
    }

    // ── populated ───────────────────────────────────────────────────────
    let shown: Option<std::sync::Arc<SolveOutput>> = final_result.clone().or(live.clone());
    let Some(shown) = shown else {
        // Running a transient before the first progress report.
        ui.label(RichText::new("Running…").color(theme::TEXT_2));
        return;
    };
    let is_live = final_result.is_none();
    let inventory = list_channels(&display_config, Some(&shown));
    let history = store.results().run_history.clone();
    let baseline: Option<RunRecord> = store.baseline_record().cloned();
    let selected_record: Option<RunRecord> = store.selected_record().cloned();

    explorer_header(
        ui,
        store,
        st,
        &shown,
        is_live,
        &selected_record,
        &baseline,
        &history,
        &diary,
        status,
        stale,
        &progress,
        out,
        &inventory,
        &display_config,
    );

    let model_name = display_config.meta.name.clone();
    if let Some(d) = displayed(store) {
        plots_for(ui, store, st, &d, false, out);
    }

    // Findings under the plot (final results only).
    if let Some(final_r) = &final_result {
        let result_ref = match &**final_r {
            SolveOutput::Steady(s) => ResultRef::Steady(s),
            SolveOutput::Transient(t) => ResultRef::Transient(t),
        };
        let f = assess_result(Some(&display_config), Some(result_ref));
        if let Some(sel) = findings::show(ui, &f) {
            out.push(ResultsAction::Locate(sel));
        }
    }
    ui.add_space(8.0);

    // ── disclosures ─────────────────────────────────────────────────────
    disclosure(ui, "Run details", None, &mut st.open[SUMMARY], |ui| {
        if final_result.is_some() {
            precision_selector(ui, store);
        }
        run_summary(ui, store, &shown, &display_config);
        if let SolveOutput::Transient(_) = &*shown
            && final_result.is_some()
            && icon_text_button(ui, Icon::Download, "Download complete time series (CSV)")
                .on_hover_text("Download t + every node pressure/temperature + every branch mass flow as one CSV (displayed units, captured-config provenance)")
                .clicked()
            && let Some(text) = time_series_csv(&display_config, &shown, &store.prefs.units, &iso_now())
        {
            out.push(ResultsAction::Export {
                name: format!("{}-timeseries.csv", crate::state::ids::safe_filename(&model_name)),
                text,
                filter: "CSV",
                ext: "csv",
            });
        }
    });
    if let Some(final_r) = &final_result {
        let title = if matches!(**final_r, SolveOutput::Steady(_)) {
            "Result tables"
        } else {
            "Final-state tables"
        };
        let units = store.prefs.units.clone();
        let sig = store.prefs.sig_figs;
        let baseline_result = baseline.as_ref().map(|b| b.result.clone());
        disclosure(ui, title, None, &mut st.open[FINAL], |ui| {
            if let (Some(b), SolveOutput::Steady(_)) = (&baseline, &**final_r)
                && matches!(*b.result, SolveOutput::Steady(_))
            {
                banner(
                    ui,
                    &format!(
                        "Δ columns compare against baseline: {} ({}).",
                        b.name,
                        crate::state::provenance::iso_timestamp(b.timestamp)
                    ),
                    theme::INFO,
                );
            }
            let tables_data = result_tables(
                final_r,
                &TableContext {
                    config: &display_config,
                    units: &units,
                    sig_figs: sig,
                    baseline: baseline_result.as_deref(),
                },
            );
            let now = iso_now();
            for t in &tables_data {
                ui.label(RichText::new(t.title).strong());
                let sort = st.table_sorts.entry(t.name.clone()).or_default();
                tables::show(ui, t, sort, &display_config, &model_name, &now, out);
            }
        });
    }
    if let Some(d) = &diary {
        let badge = diary_indicator_text(d);
        let owner = history.iter().find(|r| r.diary.as_ref() == Some(d));
        let ctx = DiaryExportContext {
            run_id: owner.map(|r| r.id.clone()),
            run_name: owner.map(|r| r.name.clone()),
        };
        let warn = d.summary.warning_count > 0;
        disclosure(
            ui,
            "Solver diary",
            Some((&badge, if warn { theme::WARN } else { theme::TEXT_2 })),
            &mut st.open[DIARY],
            |ui| {
                diary::show(ui, d, &ctx, &mut st.diary_expanded, out);
            },
        );
    } else if selected_record.as_ref().is_some_and(|r| r.diary.is_none()) && final_result.is_some()
    {
        disclosure(ui, "Solver diary", None, &mut st.open[DIARY], |ui| {
            ui.label(RichText::new("No solver diary was recorded for this run — the record predates diary capture.").color(theme::TEXT_3));
        });
    }
    if has_history {
        let n = history.len().to_string();
        disclosure(
            ui,
            "Run history",
            Some((&n, theme::TEXT_2)),
            &mut st.open[RUNS],
            |ui| {
                history::show(ui, store, &mut st.history, &mut st.show_diary, out);
            },
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn explorer_header(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut ResultsUi,
    shown: &SolveOutput,
    is_live: bool,
    selected: &Option<RunRecord>,
    baseline: &Option<RunRecord>,
    history: &[RunRecord],
    diary: &Option<crate::state::convergence_diary::RunDiary>,
    status: RunStatus,
    stale: bool,
    progress: &Option<ProgressPayload>,
    out: &mut Vec<ResultsAction>,
    inventory: &[crate::state::channels::ChannelDescriptor],
    display_config: &NetworkConfig,
) {
    let running = status == RunStatus::Running;
    let cancelled = status == RunStatus::Cancelled;
    let final_r = matches!(status, RunStatus::Done) || !is_live;
    let (converged, detail, mode_text): (Option<bool>, Option<String>, &'static str) = match shown {
        SolveOutput::Steady(s) => (
            Some(s.converged),
            Some(format!(
                "{} iter · res {}",
                s.iterations,
                to_exponential(s.residual, 2)
            )),
            "steady",
        ),
        SolveOutput::Transient(t) if !is_live => (
            Some(t.converged),
            Some(format!("{} accepted steps", t.times.len())),
            "transient",
        ),
        SolveOutput::Transient(t) => (
            None,
            t.times.last().map(|x| format!("t = {} s", to_fixed(*x, 2))),
            "transient",
        ),
    };
    let outcome = if running {
        Some(RunStripOutcome::Running)
    } else if cancelled {
        Some(RunStripOutcome::Cancelled)
    } else {
        match converged {
            Some(true) if !is_live => Some(RunStripOutcome::Converged),
            Some(false) if !is_live => Some(RunStripOutcome::NotConverged),
            _ if status == RunStatus::Error => Some(RunStripOutcome::Error),
            _ => None,
        }
    };
    let detail = detail.or_else(|| match progress {
        Some(ProgressPayload::Steady {
            iteration,
            residual,
        }) if running => Some(format!(
            "iter {iteration} · res {}",
            to_exponential(*residual, 2)
        )),
        _ => None,
    });
    let strip = run_strip_view(&RunStripState {
        run_name: selected.as_ref().map(|r| r.name.clone()),
        mode: Some(mode_text),
        outcome,
        outcome_detail: detail,
        stale: stale && !is_live,
        partial: cancelled,
        baseline_name: baseline.as_ref().map(|b| b.name.clone()),
        run_count: history.len(),
        diary_event_count: diary.as_ref().map(|d| d.events.len()),
        diary_warning_count: diary.as_ref().map_or(0, |d| d.summary.warning_count),
    });
    let _ = final_r;

    ui.horizontal_wrapped(|ui| {
        // The run title doubles as the run selector.
        let mut pick: Option<Option<String>> = None;
        egui::ComboBox::from_id_salt("run-title-select")
            .selected_text(RichText::new(&strip.title).strong())
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(selected.is_none(), "Latest run")
                    .clicked()
                {
                    pick = Some(None);
                }
                for r in history.iter().rev() {
                    if ui
                        .selectable_label(Some(&r.id) == selected.as_ref().map(|s| &s.id), &r.name)
                        .clicked()
                    {
                        pick = Some(Some(r.id.clone()));
                    }
                }
            });
        if let Some(p) = pick {
            store.select_run(p.as_deref());
        }
        if let Some(t) = strip.outcome_text {
            pill(ui, t, tone_color(strip.outcome_tone));
        }
        if let Some(d) = &strip.detail_text {
            ui.label(RichText::new(d).small().color(theme::TEXT_3));
        }
        if strip.partial {
            pill(ui, "partial", theme::WARN);
        }
        if let Some(b) = &strip.baseline_text {
            pill(ui, b, theme::INFO);
        }
        if strip.stale {
            pill(ui, "stale", theme::WARN);
        }
        if is_live && running {
            pill(ui, "live", theme::INFO);
        }
        if !is_live {
            ui.separator();
            time_control::show(ui, store, &mut st.playback);
        }
        ui.add_space(theme::SPACE_SM);
        ui.separator();
        let drawn = st_drawn(store, st, inventory);
        if icon_text_button(ui, Icon::Csv, "Export CSV")
            .on_hover_text("This plot's channels, with provenance")
            .clicked()
        {
            let csv = build_channels_csv(&ChannelCsvOptions {
                config: display_config,
                result: Some(shown),
                channels: &drawn,
                config_hash: selected.as_ref().map(|r| r.config_hash.as_str()),
                generated_at: &iso_now(),
                units: Some(&store.prefs.units),
            });
            st.status = Some(format!(
                "Exported {} channel{}.",
                drawn.len(),
                if drawn.len() == 1 { "" } else { "s" }
            ));
            out.push(ResultsAction::Export {
                name: channels_export_filename(
                    Some(display_config),
                    drawn.len(),
                    ChannelsExportKind::View,
                ),
                text: csv,
                filter: "CSV",
                ext: "csv",
            });
        }
        if icon_text_button(ui, Icon::Download, "Export all")
            .on_hover_text("Every result channel, with provenance")
            .clicked()
        {
            let csv = build_channels_csv(&ChannelCsvOptions {
                config: display_config,
                result: Some(shown),
                channels: inventory,
                config_hash: selected.as_ref().map(|r| r.config_hash.as_str()),
                generated_at: &iso_now(),
                units: Some(&store.prefs.units),
            });
            st.status = Some(format!("Exported {} channels.", inventory.len()));
            out.push(ResultsAction::Export {
                name: channels_export_filename(
                    Some(display_config),
                    inventory.len(),
                    ChannelsExportKind::All,
                ),
                text: csv,
                filter: "CSV",
                ext: "csv",
            });
        }
        if let Some(s) = &st.status {
            ui.label(RichText::new(s).small().color(theme::TEXT_3));
        }
        if inventory.is_empty() {
            ui.label(
                RichText::new("This result carries no numeric channels.").color(theme::TEXT_3),
            );
        }
    });
    ui.add_space(theme::SPACE_MD);
}

/// The active plot's drawn channels (what "Export CSV" writes).
fn st_drawn(
    store: &Store,
    _st: &ResultsUi,
    inventory: &[crate::state::channels::ChannelDescriptor],
) -> Vec<crate::state::channels::ChannelDescriptor> {
    let r = store.results();
    let plot = r
        .plots
        .iter()
        .find(|p| Some(&p.id) == r.active_plot_id.as_ref())
        .or_else(|| r.plots.first());
    match plot {
        Some(p) => crate::state::result_plots::plot_channels(p, inventory)
            .into_iter()
            .take(crate::state::result_plots::PLOT_CHANNEL_CAP)
            .cloned()
            .collect(),
        None => Vec::new(),
    }
}

fn precision_selector(ui: &mut Ui, store: &mut Store) {
    ui.horizontal(|ui| {
        ui.label("Precision");
        for n in [3usize, 4, 5, 6] {
            if ui
                .selectable_label(store.prefs.sig_figs == n, n.to_string())
                .clicked()
            {
                store.set_sig_figs(n);
            }
        }
        ui.label(RichText::new("sig figs").small().color(theme::TEXT_3));
    });
}

fn run_summary(ui: &mut Ui, store: &Store, result: &SolveOutput, config: &NetworkConfig) {
    let units = &store.prefs.units;
    let time_unit = units.unit(QuantityKind::Time).symbol;
    ui.horizontal_wrapped(|ui| {
        fact(ui, "Mode", config.settings.mode_str(), None);
        let (converged, extra): (bool, Vec<(String, String)>) = match result {
            SolveOutput::Steady(s) => {
                let mut v = vec![
                    ("Iterations".into(), s.iterations.to_string()),
                    ("Residual".into(), to_exponential(s.residual, 2)),
                ];
                // Worst of the global and per-node closure, relative to the
                // network's energy throughput.
                if let Some(c) = &s.energy_closure {
                    v.push((
                        "Energy closure".into(),
                        format!(
                            "{} of {} W (worst {})",
                            to_exponential(c.global_relative.max(c.worst_node_relative), 2),
                            to_exponential(c.scale_w, 2),
                            c.worst_node.as_deref().unwrap_or("—")
                        ),
                    ));
                }
                (s.converged, v)
            }
            SolveOutput::Transient(t) => {
                let mut v = vec![("Steps".into(), t.times.len().to_string())];
                if let Some(s) = &t.stats {
                    v.push(("Accepted".into(), s.steps.to_string()));
                    v.push(("Rejected".into(), s.rejected_steps.to_string()));
                    v.push((
                        "dt range".into(),
                        format!(
                            "{} – {}",
                            format_with_unit(s.min_dt, QuantityKind::Time, Some(units), 2),
                            format_with_unit(s.max_dt, QuantityKind::Time, Some(units), 2)
                        ),
                    ));
                    if let Some(n) = s.dt_at_min_count.filter(|n| *n > 0) {
                        v.push(("dtMin hits".into(), n.to_string()));
                    }
                }
                (t.converged, v)
            }
        };
        fact(
            ui,
            "Converged",
            if converged { "Yes" } else { "No" },
            Some(if converged { theme::OK } else { theme::DANGER }),
        );
        for (k, v) in extra {
            fact(ui, &k, &v, None);
        }
        fact(ui, "Fluid", &fluids_summary(config), None);
        fact(ui, "Time unit", time_unit, None);
    });
    ui.add_space(6.0);
}

trait ModeStr {
    fn mode_str(&self) -> &'static str;
}
impl ModeStr for openflume_core::schema::Settings {
    fn mode_str(&self) -> &'static str {
        match self.mode {
            openflume_core::schema::SolveMode::Steady => "steady",
            openflume_core::schema::SolveMode::Transient => "transient",
        }
    }
}
