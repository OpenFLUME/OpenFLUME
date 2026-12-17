//! The session's job list of the Sweep tab: one card per job with its status,
//! the stale-snapshot banner, Start / Cancel / Rerun / Discard / Export CSV, and
//! (for the selected job) the live progress line, the variants table with the
//! diary button and Promote, and the summary chart.

use egui::{RichText, Ui};

use super::chart;
use super::{SweepUi, theme};
use crate::state::convergence_diary::RunDiary;
use crate::state::diary_presentation::{DiaryExportContext, diary_indicator_text};
use crate::state::solver_runner::SolverRunner;
use crate::state::store::Store;
use crate::state::sweep::ui_policy::{
    CsvOptions, RowFormat, build_sweep_csv, build_sweep_json, format_sweep_value,
    format_variant_row, job_value_unit, sweep_csv_filename, sweep_json_filename,
    sweep_progress_line,
};
use crate::state::sweep::{RerunScope, SolveJob, SolveJobStatus, SweepDefinition, SweepStore};
use crate::state::units::format_number;
use crate::state::workspace::AppTab;
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::results::{ResultsAction, widgets::pill};
use crate::ui::tokens::space;

fn status_color(status: SolveJobStatus) -> egui::Color32 {
    match status {
        SolveJobStatus::Pending => theme::TEXT_3,
        SolveJobStatus::Running => theme::INFO,
        SolveJobStatus::Completed => theme::OK,
        SolveJobStatus::Failed => theme::DANGER,
        SolveJobStatus::Cancelled => theme::WARN,
    }
}

enum JobAction {
    Select(String),
    Start(String),
    Cancel(String),
    Rerun(String, RerunScope),
    Discard(String),
    Export(String),
    ExportJson(String),
    Promote(String, usize),
    Diary(String, usize),
}

pub(super) fn show(
    ui: &mut Ui,
    store: &mut Store,
    sweep: &mut SweepStore,
    runner: &mut SolverRunner,
    st: &mut SweepUi,
    start_blocked: bool,
    out: &mut Vec<ResultsAction>,
) {
    let jobs: &[SolveJob] = sweep.jobs();
    if jobs.is_empty() {
        ui.label(RichText::new("No sweeps yet this session.").color(theme::TEXT_3));
        return;
    }
    let active_job = sweep.active_job_id().map(str::to_string);
    // An empty id is a deliberate "collapsed": no table open.
    let shown = match st.selected_job.clone() {
        Some(id) if id.is_empty() => None,
        Some(id) if jobs.iter().any(|j| j.id == id) => Some(id),
        _ => active_job
            .clone()
            .or_else(|| jobs.last().map(|j| j.id.clone())),
    };
    let mut actions: Vec<JobAction> = Vec::new();
    for job in jobs {
        let is_active = active_job.as_deref() == Some(job.id.as_str());
        let stale = job.base_config_hash != st.cache.live_hash;
        card(
            ui,
            store,
            sweep,
            st,
            job,
            shown.as_deref() == Some(job.id.as_str()),
            is_active,
            stale,
            start_blocked,
            &mut actions,
        );
        ui.add_space(space::S03);
    }
    for a in actions {
        apply(a, store, sweep, runner, st, out);
    }
}

fn apply(
    action: JobAction,
    store: &mut Store,
    sweep: &mut SweepStore,
    runner: &mut SolverRunner,
    st: &mut SweepUi,
    out: &mut Vec<ResultsAction>,
) {
    match action {
        JobAction::Select(id) => st.selected_job = Some(id),
        JobAction::Start(id) => {
            st.notice = None;
            match sweep.start_job(runner, &id, store) {
                Ok(()) => st.selected_job = Some(id),
                Err(reason) => st.notice = Some(reason),
            }
        }
        JobAction::Cancel(id) => {
            if let Err(reason) = sweep.cancel_job(runner, &id) {
                st.notice = Some(reason);
            }
        }
        JobAction::Rerun(id, scope) => {
            st.notice = None;
            if let Err(reason) = sweep.rerun_job(&id, scope) {
                st.notice = Some(reason);
                return;
            }
            match sweep.start_job(runner, &id, store) {
                Ok(()) => st.selected_job = Some(id),
                Err(reason) => {
                    st.notice = Some(format!(
                        "{reason} — the job was reset to pending; start it from its card."
                    ))
                }
            }
        }
        JobAction::Discard(id) => match sweep.discard_job(&id) {
            Ok(()) => {
                if st.selected_job.as_deref() == Some(id.as_str()) {
                    st.selected_job = None;
                }
                if st.diary.as_ref().is_some_and(|(j, _)| j == &id) {
                    st.diary = None;
                }
            }
            Err(reason) => st.notice = Some(reason),
        },
        JobAction::Export(id) => {
            if let Some(job) = sweep.get_job(&id) {
                let now = web_time::SystemTime::now()
                    .duration_since(web_time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                out.push(ResultsAction::Export {
                    name: sweep_csv_filename(job),
                    text: build_sweep_csv(
                        job,
                        CsvOptions {
                            unit_prefs: Some(&store.prefs.units),
                            now,
                        },
                    ),
                    filter: "CSV",
                    ext: "csv",
                });
            }
        }
        JobAction::ExportJson(id) => {
            if let Some(job) = sweep.get_job(&id) {
                let now = web_time::SystemTime::now()
                    .duration_since(web_time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as i64);
                out.push(ResultsAction::Export {
                    name: sweep_json_filename(job),
                    text: build_sweep_json(job, now),
                    filter: "JSON",
                    ext: "json",
                });
            }
        }
        JobAction::Promote(id, index) => match sweep.promote_variant(store, &id, index) {
            Ok(_) => store.set_active_tab(AppTab::Results),
            Err(reason) => st.notice = Some(reason),
        },
        JobAction::Diary(id, index) => st.diary = Some((id, index)),
    }
}

#[allow(clippy::too_many_arguments)]
fn card(
    ui: &mut Ui,
    store: &Store,
    sweep: &SweepStore,
    st: &mut SweepUi,
    job: &SolveJob,
    is_selected: bool,
    is_active: bool,
    stale: bool,
    start_blocked: bool,
    actions: &mut Vec<JobAction>,
) {
    let value_unit = job_value_unit(job);
    let axis_text = match &job.sweep {
        SweepDefinition::Range(r) => {
            format!("{} … {}", format_number(r.start), format_number(r.end))
        }
        SweepDefinition::Options(o) => format!("{} options", o.option_ids.len()),
        SweepDefinition::Unsupported { spacing, .. } => spacing.clone(),
    };
    theme::card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let arrow = if is_selected { "▾" } else { "▸" };
            let heading = ui
                .add(
                    egui::Label::new(
                        RichText::new(format!("{arrow} {}", job.target_label)).strong(),
                    )
                    .sense(egui::Sense::click()),
                )
                .on_hover_text(if is_selected {
                    "Hide variant table"
                } else {
                    "Show variant table"
                });
            if heading.clicked() {
                actions.push(JobAction::Select(if is_selected {
                    String::new()
                } else {
                    job.id.clone()
                }));
            }
            ui.label(
                RichText::new(format!("{axis_text} · {} variants", job.variants.len()))
                    .small()
                    .color(theme::TEXT_3),
            );
            pill(ui, job.status.as_str(), status_color(job.status));
            if let Some(s) = &job.summary {
                ui.label(RichText::new(s).small().color(theme::TEXT_3));
            }
            chart::sparkline(ui, job);
            match job.status {
                SolveJobStatus::Pending => {
                    if ui
                        .add_enabled(
                            !start_blocked,
                            egui::Button::new("Start").fill(theme::ACCENT),
                        )
                        .on_hover_text(if start_blocked {
                            "Blocked while another run is active"
                        } else {
                            "Start this sweep"
                        })
                        .clicked()
                    {
                        actions.push(JobAction::Start(job.id.clone()));
                    }
                    if icon_text_button(ui, Icon::Delete, "Discard")
                        .on_hover_text("Remove this sweep job from the session list")
                        .clicked()
                    {
                        actions.push(JobAction::Discard(job.id.clone()));
                    }
                }
                SolveJobStatus::Running => {
                    if ui
                        .add(egui::Button::new(
                            RichText::new("Cancel").color(theme::DANGER),
                        ))
                        .clicked()
                    {
                        actions.push(JobAction::Cancel(job.id.clone()));
                    }
                }
                _ => {
                    if ui
                        .add_enabled_ui(!start_blocked, |ui| {
                            icon_text_button(ui, Icon::Rerun, "Rerun incomplete")
                        })
                        .inner
                        .on_hover_text(
                            "Reset failed/cancelled/unsolved variants to pending and run them \
                                 (completed results are kept)",
                        )
                        .clicked()
                    {
                        actions.push(JobAction::Rerun(job.id.clone(), RerunScope::Incomplete));
                    }
                    if ui
                        .add_enabled_ui(!start_blocked, |ui| {
                            icon_text_button(ui, Icon::Rerun, "Rerun all")
                        })
                        .inner
                        .on_hover_text("Reset every variant to pending and rerun the whole sweep")
                        .clicked()
                    {
                        actions.push(JobAction::Rerun(job.id.clone(), RerunScope::All));
                    }
                    if icon_text_button(ui, Icon::Delete, "Discard")
                        .on_hover_text("Remove this sweep job from the session list")
                        .clicked()
                    {
                        actions.push(JobAction::Discard(job.id.clone()));
                    }
                }
            }
            if icon_text_button(ui, Icon::Download, "Export JSON")
                .on_hover_text(
                    "The same provenance and per-variant results as JSON (raw SI numbers)",
                )
                .clicked()
            {
                actions.push(JobAction::ExportJson(job.id.clone()));
            }
            if icon_text_button(ui, Icon::Csv, "Export CSV")
                .on_hover_text(
                    "Download one-row-per-variant CSV with provenance (base hash, target, \
                         start/end/count)",
                )
                .clicked()
            {
                actions.push(JobAction::Export(job.id.clone()));
            }
        });

        if stale {
            ui.add_space(space::S02);
            super::banner(
                ui,
                &format!(
                    "The model changed since this sweep was created. The job solves a frozen \
                         snapshot taken at creation (base hash {}); its results stay valid for \
                         that snapshot and never overwrite the current model. Create a new sweep \
                         to use the current model.",
                    &job.base_config_hash[..job.base_config_hash.len().min(8)]
                ),
                theme::WARN,
            );
        }
        if let Some(e) = &job.error {
            ui.add_space(space::S02);
            super::banner(ui, e, theme::DANGER);
        }
        if !is_selected {
            return;
        }
        ui.add_space(space::S02);
        ui.label(
            RichText::new(sweep_progress_line(
                job,
                is_active.then(|| sweep.active_variant_index()).flatten(),
                if is_active {
                    sweep.active_progress()
                } else {
                    None
                },
                &value_unit,
                store.prefs.sig_figs,
            ))
            .color(theme::TEXT_2),
        );
        if job.status == SolveJobStatus::Running {
            let frac = if job.progress.total > 0 {
                job.progress.completed as f32 / job.progress.total as f32
            } else {
                0.0
            };
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_width(260.0)
                    .text(format!(
                        "{}/{} variants",
                        job.progress.completed, job.progress.total
                    )),
            );
        }
        ui.add_space(space::S03);
        variants_table(ui, store, job, &value_unit, actions);
        ui.add_space(space::S03);
        chart::metric_picker(ui, &mut st.metric);
        let x_title = if value_unit != "-" {
            format!("{} ({value_unit})", job.sweep.target().field())
        } else {
            job.sweep.target().field().to_string()
        };
        if !chart::summary_chart(ui, job, st.metric, &store.prefs.units, &x_title) {
            ui.label(
                RichText::new("The chart fills in as variants complete.")
                    .small()
                    .color(theme::TEXT_3),
            );
        }
    });
}

fn variants_table(
    ui: &mut Ui,
    store: &Store,
    job: &SolveJob,
    value_unit: &str,
    actions: &mut Vec<JobAction>,
) {
    let sig = store.prefs.sig_figs;
    let rows: Vec<_> = job
        .variants
        .iter()
        .map(|v| {
            format_variant_row(
                v,
                RowFormat {
                    unit_prefs: Some(&store.prefs.units),
                    sig_figs: sig,
                },
            )
        })
        .collect();
    // The numeric-column rule (as the result tables): a column whose values
    // share a unit carries it in the header and shows bare, right-aligned
    // numbers.
    let peak_unit = column_unit(rows.iter().map(|r| r.peak_mdot.as_str()));
    let p_unit = column_unit(rows.iter().map(|r| r.pressure.as_str()));
    let t_unit = column_unit(rows.iter().map(|r| r.temperature.as_str()));
    let with_unit = |name: &str, unit: &Option<String>| match unit {
        Some(u) => format!("{name} ({u})"),
        None => name.to_string(),
    };
    let num = |ui: &mut Ui, text: &str, unit: &Option<String>| {
        let shown = match unit {
            Some(u) => text.replace(&format!(" {u}"), ""),
            None => text.to_string(),
        };
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(shown)
        });
    };
    egui::ScrollArea::horizontal()
        .id_salt(("sweep-variants-scroll", &job.id))
        .show(ui, |ui| {
            egui::Grid::new(("sweep-variants", &job.id))
                .striped(true)
                .num_columns(11)
                .spacing([14.0, 4.0])
                .show(ui, |ui| {
                    let head = |ui: &mut Ui, t: &str| {
                        ui.label(RichText::new(t).small().strong().color(theme::TEXT_3));
                    };
                    head(ui, "#");
                    head(
                        ui,
                        &if value_unit != "-" {
                            format!("Value ({value_unit})")
                        } else {
                            "Value".to_string()
                        },
                    );
                    head(ui, "Status");
                    head(ui, "Converged");
                    head(ui, "Solve detail");
                    head(ui, "Diary");
                    head(ui, &with_unit("Peak |mdot|", &peak_unit));
                    head(ui, &with_unit("Pressure range", &p_unit));
                    head(ui, &with_unit("Temperature range", &t_unit));
                    head(ui, "Duration");
                    head(ui, "Actions");
                    ui.end_row();
                    for (v, row) in job.variants.iter().zip(&rows) {
                        num(ui, &format!("{}", v.index + 1), &None);
                        num(
                            ui,
                            &format_sweep_value(&v.value, v.value_label.as_deref(), sig),
                            &None,
                        );
                        pill(ui, v.status.as_str(), status_color(v.status));
                        ui.label(&row.converged);
                        let detail = ui.label(if row.error.is_empty() {
                            RichText::new(&row.detail)
                        } else {
                            RichText::new(&row.detail).color(theme::DANGER)
                        });
                        if !row.error.is_empty() {
                            detail.on_hover_text(&row.error);
                        }
                        match &v.diary {
                            Some(d) => {
                                let warn = d.summary.warning_count > 0;
                                let text = RichText::new(diary_indicator_text(d))
                                    .small()
                                    .color(if warn { theme::WARN } else { theme::TEXT_2 });
                                if ui
                                    .add(egui::Button::new(text).small().frame(false))
                                    .on_hover_text(format!(
                                        "Convergence diary captured during the variant's solve — {}",
                                        d.summary.digest
                                    ))
                                    .clicked()
                                {
                                    actions.push(JobAction::Diary(job.id.clone(), v.index));
                                }
                            }
                            None => {
                                ui.label("—");
                            }
                        }
                        num(ui, &row.peak_mdot, &peak_unit);
                        num(ui, &row.pressure, &p_unit);
                        num(ui, &row.temperature, &t_unit);
                        num(ui, &row.duration, &None);
                        if v.status == SolveJobStatus::Completed {
                            if icon_text_button(ui, Icon::Upload, "Promote")
                                .on_hover_text(
                                    "Save this point as a simulation variant carrying the swept \
                                     field, file its run under it, and show it",
                                )
                                .clicked()
                            {
                                actions.push(JobAction::Promote(job.id.clone(), v.index));
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
        });
}

/// The solver diary of one variant, in a window.
pub(super) fn diary_window(
    ctx: &egui::Context,
    sweep: &SweepStore,
    st: &mut SweepUi,
    out: &mut Vec<ResultsAction>,
) {
    let Some((job_id, index)) = st.diary.clone() else {
        return;
    };
    let Some(job) = sweep.get_job(&job_id) else {
        st.diary = None;
        return;
    };
    let Some(record) = job.variants.iter().find(|v| v.index == index) else {
        st.diary = None;
        return;
    };
    let Some(diary): Option<&RunDiary> = record.diary.as_ref() else {
        st.diary = None;
        return;
    };
    let label = format!(
        "{} = {}",
        job.target_label,
        format_sweep_value(&record.value, record.value_label.as_deref(), 4)
    );
    let context = DiaryExportContext {
        run_id: Some(format!("{job_id}#{}", index + 1)),
        run_name: Some(label.clone()),
    };
    let mut open = true;
    egui::Window::new(format!("Solver diary — variant {}", index + 1))
        .frame(crate::ui::theme::window_frame(ctx))
        .id(egui::Id::new("sweep-diary-window"))
        .open(&mut open)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(label).small().color(theme::TEXT_3));
            ui.add_space(space::S02);
            crate::ui::results::diary::show(ui, diary, &context, &mut st.diary_expanded, out);
        });
    if !open {
        st.diary = None;
    }
}

/// The unit every value of a column shares (`"12.3 g/s"`, `"1 kPa – 2 kPa"`;
/// "—" for a missing value is ignored), if they share one.
fn column_unit<'a>(texts: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut unit: Option<&str> = None;
    for t in texts.filter(|t| *t != "—") {
        for part in t.split(" – ") {
            let (number, u) = crate::ui::components::split_value(part);
            if number.is_none() || u.is_empty() || unit.is_some_and(|x| x != u) {
                return None;
            }
            unit = Some(u);
        }
    }
    unit.map(str::to_string)
}
