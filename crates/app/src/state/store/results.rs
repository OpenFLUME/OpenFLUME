//! Results state of the store (the results half of `store.ts`): the displayed
//! result and the config it was solved from, the per-variant run ring buffer,
//! selection and baseline, the live trajectory, run status and progress, the
//! plots of the Results tab, and the canvas colouring / time-scrubber state.
//!
//! Invariants kept here:
//!
//! * The displayed result belongs to the variant that produced it, so a variant
//!   switch clears it; a run is FILED under the variant (and document) it
//!   started from, never under whatever is active when it ends.
//! * The ring buffer cap is per variant; a dropped baseline is cleared.
//! * Runs are mirrored to storage after every change to history (an empty
//!   history removes the key), so a reload can never resurrect a discarded run.
//! * Staleness of a selected run is judged against the run's own variant.

use std::sync::Arc;

use openflume_core::schema::NetworkConfig;

use super::{Store, resolve_active};
use crate::state::channels::ResultMode;
use crate::state::color_data::{ColorBy, ColorDomainOverrides, default_color_field};
use crate::state::convergence_diary::RunDiary;
use crate::state::default_series::{opening_view, result_view_kinds};
use crate::state::persistence::KEY_RUNS;
use crate::state::provenance::config_hash;
use crate::state::result_plots::{PlotIds, PlotKind, QuantityView, ResultPlot, new_plot, new_view};
use crate::state::run_history::{
    RUN_HISTORY_CAP, RunRecord, check_run_compatibility, make_run_record,
};
use crate::state::runs_file::{load_runs_from_storage, save_runs_to_storage};
use crate::state::solve::{ProgressPayload, SolveOutput};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunStatus {
    #[default]
    Idle,
    Running,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Default)]
pub struct ResultsState {
    /// Newest last.  Shared: the panels take a snapshot every frame (a
    /// reference count), and the few edits copy on write.
    pub run_history: Arc<Vec<RunRecord>>,
    /// Highest "Run N" seen, so new runs keep unique default names.
    pub run_seq: u64,
    pub selected_run_id: Option<String>,
    pub baseline_run_id: Option<String>,
    /// The displayed result and the config it was solved from.
    pub result: Option<Arc<SolveOutput>>,
    pub result_config: Option<Arc<NetworkConfig>>,
    /// Convergence diary of the displayed result / selection (also the partial
    /// diary of a cancelled or errored run, which owns no record).
    pub result_diary: Option<Arc<RunDiary>>,
    pub run_status: RunStatus,
    pub run_progress: Option<ProgressPayload>,
    /// The trajectory so far of a streaming (or cancelled) transient run.
    pub live_result: Option<Arc<SolveOutput>>,
    pub validation_errors: Vec<String>,
    /// Sample shown by spatial plots and the canvas; `None` = the last.
    pub time_index: Option<usize>,
    pub color_by: ColorBy,
    pub color_domain_overrides: ColorDomainOverrides,
    pub plots: Vec<ResultPlot>,
    pub active_plot_id: Option<String>,
    plot_ids: PlotIds,
    /// The results dock under the canvas was collapsed to its strip by the
    /// user.  Session state: it survives new documents and every later Run
    /// (a Run opens the dock unless this is set), and is never saved.
    pub dock_collapsed: bool,
    /// The user picked a colour quantity this session, so Run no longer
    /// chooses one (the user's choice wins until the app is closed).
    pub color_by_chosen: bool,
    /// The user picked a view (a chip) for this document, so a new result no
    /// longer jumps to its opening view.
    pub view_chosen: bool,
    /// The steady dock shows a plot view instead of its tables.
    pub dock_plot: bool,
}

impl ResultsState {
    pub fn is_running(&self) -> bool {
        self.run_status == RunStatus::Running
    }

    /// The displayed result's mode (live trajectory counts while streaming).
    pub fn displayed_mode(&self) -> Option<ResultMode> {
        match self.result.as_deref().or(self.live_result.as_deref())? {
            SolveOutput::Steady(_) => Some(ResultMode::Steady),
            SolveOutput::Transient(_) => Some(ResultMode::Transient),
        }
    }

    fn clear_displayed(&mut self) {
        self.result = None;
        self.result_config = None;
        self.result_diary = None;
        self.selected_run_id = None;
    }

    fn clear_runs(&mut self) {
        self.clear_displayed();
        self.run_history = Arc::default();
        self.run_seq = 0;
        self.baseline_run_id = None;
    }
}

/// A completed run to file.
pub struct RunToFile {
    pub result: Arc<SolveOutput>,
    pub config: Arc<NetworkConfig>,
    pub diary: Option<RunDiary>,
    /// The variant the run STARTED under (`None` = Base).
    pub variant_id: Option<String>,
}

impl Store {
    pub fn results(&self) -> &ResultsState {
        &self.results
    }

    pub fn results_mut(&mut self) -> &mut ResultsState {
        &mut self.results
    }

    /// Reattach the mirrored runs of this document and land on the newest one
    /// (staleness judged against the run's own snapshot hash), as a reload does.
    pub(super) fn restore_runs(&mut self) {
        let runs = load_runs_from_storage(self.storage.as_ref(), &self.base, &self.document_token);
        let Some(latest) = runs.last().cloned() else {
            return;
        };
        self.results.run_seq = runs
            .iter()
            .filter_map(|r| {
                r.name
                    .strip_prefix("Run ")
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .max()
            .unwrap_or(0)
            .max(runs.len() as u64);
        self.results.selected_run_id = Some(latest.id.clone());
        self.results.result = Some(latest.result.clone());
        self.results.result_config = Some(latest.config.clone());
        self.results.result_diary = latest.diary.clone();
        self.result_stale = latest.config_hash != config_hash(&self.config);
        self.results.run_history = Arc::new(runs);
    }

    /// Everything a new document must forget (called by `clear_session`).
    pub(super) fn clear_results_session(&mut self) {
        self.storage.remove(KEY_RUNS);
        self.results.clear_runs();
        self.results.plots.clear();
        self.results.active_plot_id = None;
        self.results.view_chosen = false;
        self.results.dock_plot = false;
        self.results.validation_errors.clear();
        self.results.live_result = None;
        self.results.run_progress = None;
        self.results.run_status = RunStatus::Idle;
        self.results.time_index = None;
        self.result_stale = false;
    }

    /// A variant switch / creation clears what is displayed (it belongs to the
    /// variant that made it) but keeps history.
    pub(super) fn clear_displayed_result(&mut self) {
        self.results.clear_displayed();
        self.result_stale = false;
    }

    /// Drop the runs of a deleted variant (they cannot be reproduced or
    /// meaningfully compared); fix the selection and baseline up.
    pub(super) fn drop_runs_of_variant(&mut self, id: &str, was_active: bool) {
        Arc::make_mut(&mut self.results.run_history)
            .retain(|r| r.variant_id.as_deref() != Some(id));
        let has = |s: &Option<String>, h: &[RunRecord]| {
            s.as_ref().is_some_and(|s| h.iter().any(|r| &r.id == s))
        };
        if !has(&self.results.selected_run_id, &self.results.run_history) {
            self.results.selected_run_id = None;
        }
        if !has(&self.results.baseline_run_id, &self.results.run_history) {
            self.results.baseline_run_id = None;
        }
        if was_active {
            self.results.clear_displayed();
        }
        self.persist_runs();
    }

    /// Mirror history after any edit to it.  An empty history removes the key
    /// rather than writing an empty file.
    fn persist_runs(&self) {
        if self.results.run_history.is_empty() {
            self.storage.remove(KEY_RUNS);
        } else {
            save_runs_to_storage(
                self.storage.as_ref(),
                &self.base,
                &self.results.run_history,
                &self.document_token,
            );
        }
    }

    // ── a run's lifecycle ────────────────────────────────────────────────

    /// The state a new run starts from: nothing displayed, no diary, no live
    /// trajectory, no errors, no progress, scrubber back to the end.
    pub fn begin_run_state(&mut self) {
        self.results.result = None;
        self.results.result_config = None;
        self.results.result_diary = None;
        self.results.live_result = None;
        self.results.validation_errors.clear();
        self.results.run_progress = None;
        self.results.time_index = None;
        self.result_stale = false;
    }

    /// Display a result of the CURRENT config (a fresh result is never stale).
    pub fn set_result(&mut self, result: Option<Arc<SolveOutput>>) {
        self.results.result_config = result.as_ref().map(|_| Arc::clone(&self.config));
        self.results.result = result;
        self.result_stale = false;
        // A fresh / cleared result has no diary yet; the run paths re-attach it.
        self.results.result_diary = None;
    }

    pub fn set_result_diary(&mut self, diary: Option<RunDiary>) {
        self.results.result_diary = diary.map(Arc::new);
    }

    pub fn set_run_status(&mut self, status: RunStatus) {
        self.results.run_status = status;
    }

    pub fn set_run_progress(&mut self, progress: Option<ProgressPayload>) {
        self.results.run_progress = progress;
    }

    pub fn set_live_result(&mut self, live: Option<Arc<SolveOutput>>) {
        self.results.live_result = live;
    }

    pub fn set_validation_errors(&mut self, errors: Vec<String>) {
        self.results.validation_errors = errors;
    }

    /// File a completed run (ring buffer, newest last), under the variant it
    /// STARTED from.  Returns false when that variant was deleted mid-solve: a
    /// ghost under an id the picker cannot show would be unrecoverable.
    pub fn push_run_record(&mut self, run: RunToFile) -> bool {
        let owner = run.variant_id;
        if let Some(v) = &owner
            && self.variant(v).is_none()
        {
            return false;
        }
        let display = owner.as_deref() == self.active_variant.as_deref();
        let seq = self.results.run_seq + 1;
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64);
        let record = make_run_record(seq, run.config, run.result, now, run.diary, owner.clone());
        let mut history = Arc::unwrap_or_clone(std::mem::take(&mut self.results.run_history));
        history.push(record.clone());
        // The cap is per variant: one you iterate on hard must not evict the runs
        // of the variant you compare it against.
        let own: Vec<String> = history
            .iter()
            .filter(|r| r.variant_id == owner)
            .map(|r| r.id.clone())
            .collect();
        if own.len() > RUN_HISTORY_CAP {
            let dropped: Vec<String> = own[..own.len() - RUN_HISTORY_CAP].to_vec();
            history.retain(|r| !dropped.contains(&r.id));
            if self
                .results
                .baseline_run_id
                .as_ref()
                .is_some_and(|b| dropped.contains(b))
            {
                self.results.baseline_run_id = None;
            }
        }
        if let Some(b) = self
            .results
            .baseline_run_id
            .as_ref()
            .and_then(|b| history.iter().find(|r| &r.id == b))
            && !check_run_compatibility(&record, b).ok
        {
            self.results.baseline_run_id = None;
        }
        self.results.run_history = Arc::new(history);
        self.results.run_seq = seq;
        // Pushing under the active variant selects the new record — its diary
        // becomes current.  Filing under another variant leaves the display alone.
        if display {
            self.results.selected_run_id = Some(record.id.clone());
            self.results.result_config = Some(record.config.clone());
            self.results.result_diary = record.diary.clone();
        }
        self.persist_runs();
        true
    }

    /// Show a recorded run.  Staleness is judged against the record's OWN
    /// variant as it stands now, not against whichever variant is active: viewing
    /// a run from another variant for comparison must not brand it stale.
    pub fn select_run(&mut self, id: Option<&str>) {
        let Some(id) = id else {
            // Deselect only clears the pointer; the displayed result stays.
            self.results.selected_run_id = None;
            return;
        };
        let Some(record) = self
            .results
            .run_history
            .iter()
            .find(|r| r.id == id)
            .cloned()
        else {
            return;
        };
        let owning = resolve_active(&self.base, record.variant_id.as_deref()).ok();
        let baseline = self
            .results
            .baseline_run_id
            .as_ref()
            .and_then(|b| self.results.run_history.iter().find(|r| &r.id == b));
        let keep_baseline = baseline.is_some_and(|b| check_run_compatibility(&record, b).ok);
        self.results.selected_run_id = Some(id.to_string());
        self.results.result = Some(record.result.clone());
        self.results.result_config = Some(record.config.clone());
        self.results.result_diary = record.diary.clone();
        self.result_stale = owning.is_none_or(|c| record.config_hash != config_hash(&c));
        if !keep_baseline {
            self.results.baseline_run_id = None;
        }
    }

    /// Attach the runs of a sidecar to the open model: dedupe by id, order by
    /// timestamp, `run_seq` = the highest "Run N" seen.  Never asks for
    /// confirmation (the records carry their own hash and simply show as stale).
    /// Returns how many records were new.
    pub fn import_runs(&mut self, incoming: Vec<RunRecord>) -> usize {
        let existing: std::collections::HashSet<String> = self
            .results
            .run_history
            .iter()
            .map(|r| r.id.clone())
            .collect();
        let fresh: Vec<RunRecord> = incoming
            .into_iter()
            .filter(|r| !existing.contains(&r.id))
            .collect();
        let added = fresh.len();
        let mut history = Arc::unwrap_or_clone(std::mem::take(&mut self.results.run_history));
        history.extend(fresh);
        history.sort_by_key(|r| r.timestamp);
        self.results.run_seq = history
            .iter()
            .filter_map(|r| {
                r.name
                    .strip_prefix("Run ")
                    .and_then(|n| n.parse::<u64>().ok())
            })
            .fold(self.results.run_seq, u64::max);
        self.results.run_history = Arc::new(history);
        self.persist_runs();
        added
    }

    pub fn rename_run(&mut self, id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        for r in Arc::make_mut(&mut self.results.run_history) {
            if r.id == id {
                r.name = name.to_string();
            }
        }
        self.persist_runs();
    }

    pub fn delete_run(&mut self, id: &str) {
        let was_selected = self.results.selected_run_id.as_deref() == Some(id);
        Arc::make_mut(&mut self.results.run_history).retain(|r| r.id != id);
        if self.results.baseline_run_id.as_deref() == Some(id) {
            self.results.baseline_run_id = None;
        }
        if was_selected {
            let replacement = self.results.run_history.last().cloned();
            self.results.selected_run_id = replacement.as_ref().map(|r| r.id.clone());
            self.result_stale = replacement
                .as_ref()
                .is_some_and(|r| r.config_hash != config_hash(&self.config));
            self.results.result = replacement.as_ref().map(|r| r.result.clone());
            self.results.result_config = replacement.as_ref().map(|r| r.config.clone());
            self.results.result_diary = replacement.and_then(|r| r.diary);
        }
        self.persist_runs();
    }

    /// Discard every run and the displayed result with them (the half-state of a
    /// result on screen with no record behind it is the confusing one).
    pub fn discard_runs(&mut self) {
        self.storage.remove(KEY_RUNS);
        self.results.clear_runs();
        self.result_stale = false;
    }

    /// Pin (or with `None` clear) the comparison baseline; only a run compatible
    /// with the selected one can be pinned.
    pub fn set_baseline_run_id(&mut self, id: Option<&str>) {
        let Some(id) = id else {
            self.results.baseline_run_id = None;
            return;
        };
        let history = &self.results.run_history;
        let current = self
            .results
            .selected_run_id
            .as_ref()
            .and_then(|s| history.iter().find(|r| &r.id == s));
        let candidate = history.iter().find(|r| r.id == id);
        if let (Some(c), Some(b)) = (current, candidate)
            && check_run_compatibility(c, b).ok
        {
            self.results.baseline_run_id = Some(id.to_string());
        }
    }

    pub fn baseline_record(&self) -> Option<&RunRecord> {
        let id = self.results.baseline_run_id.as_ref()?;
        self.results.run_history.iter().find(|r| &r.id == id)
    }

    pub fn selected_record(&self) -> Option<&RunRecord> {
        let id = self.results.selected_run_id.as_ref()?;
        self.results.run_history.iter().find(|r| &r.id == id)
    }

    /// The run history of the variant on screen.
    pub fn visible_runs(&self) -> impl Iterator<Item = &RunRecord> {
        self.results.run_history.iter()
    }

    // ── scrubber, colouring, plots ───────────────────────────────────────

    pub fn set_time_index(&mut self, index: Option<usize>) {
        self.results.time_index = index;
    }

    pub fn set_color_by(&mut self, color_by: ColorBy) {
        self.results.color_by = color_by;
    }

    /// A colour quantity picked by the user (a chip, the More list): it
    /// replaces Run's automatic choice for the rest of the session.
    pub fn choose_color_by(&mut self, color_by: ColorBy) {
        self.results.color_by = color_by;
        self.results.color_by_chosen = true;
    }

    /// Run's automatic colouring: unless the user picked a quantity this
    /// session, colour by [`default_color_field`] of the displayed result
    /// (Pressure while nothing is displayed yet, so a streaming run is
    /// coloured from its first sample).
    pub fn apply_default_color(&mut self) {
        if self.results.color_by_chosen {
            return;
        }
        let field = match (
            self.results.result_config.as_deref(),
            self.results.result.as_deref(),
        ) {
            (Some(c), Some(r)) => default_color_field(c, Some(r)),
            _ => default_color_field(&self.config, None),
        };
        self.results.color_by = Some(field);
    }

    /// Collapse the results dock to its one-line strip, or expand it.
    pub fn set_dock_collapsed(&mut self, collapsed: bool) {
        self.results.dock_collapsed = collapsed;
    }

    /// Pin a legend range for the current colour-by field; `None` reverts to auto.
    pub fn set_color_domain_override(&mut self, color_by: ColorBy, domain: Option<(f64, f64)>) {
        let Some(field) = color_by else {
            return;
        };
        match domain {
            Some(d) => {
                self.results.color_domain_overrides.insert(field, d);
            }
            None => {
                self.results.color_domain_overrides.remove(&field);
            }
        }
    }

    /// Make sure a view exists for each of `kinds` (quantity views and the
    /// profile, following the rule), ahead of the custom plots and in the
    /// given order.  Custom plots are never touched.
    pub fn ensure_result_views(&mut self, kinds: &[PlotKind]) {
        for (i, kind) in kinds.iter().enumerate() {
            if self.results.plots.iter().any(|p| p.kind == *kind) {
                continue;
            }
            let id = self.results.plot_ids.next_id();
            let at = i.min(self.results.plots.len());
            self.results.plots.insert(at, new_view(id, *kind));
        }
    }

    /// The plot of a view kind, if it exists.
    pub fn result_view_id(&self, kind: PlotKind) -> Option<String> {
        self.results
            .plots
            .iter()
            .find(|p| p.kind == kind)
            .map(|p| p.id.clone())
    }

    /// A view chip picked by the user: it stays active across later runs of
    /// this document.
    pub fn choose_result_plot(&mut self, id: &str) {
        self.set_active_result_plot(id);
        self.results.view_chosen = true;
        self.follow_view_colour();
    }

    /// Until the user picks a colour chip, the canvas colour follows the
    /// active quantity view (the plot and the diagram show one quantity).
    fn follow_view_colour(&mut self) {
        if self.results.color_by_chosen {
            return;
        }
        let kind = self
            .results
            .active_plot_id
            .as_ref()
            .and_then(|id| self.results.plots.iter().find(|p| &p.id == id))
            .map(|p| p.kind);
        match kind {
            Some(PlotKind::Quantity(q)) => self.results.color_by = Some(q.field()),
            Some(PlotKind::Profile) => {
                let q = self
                    .results
                    .active_plot_id
                    .as_ref()
                    .and_then(|id| self.results.plots.iter().find(|p| &p.id == id))
                    .and_then(|p| p.profile_quantity);
                if let Some(q) = q {
                    self.results.color_by = Some(q.field());
                }
            }
            _ => {}
        }
    }

    /// Show the steady dock's tables (`false`) or its active plot view.
    pub fn set_dock_plot(&mut self, plot: bool) {
        self.results.dock_plot = plot;
    }

    /// Hand a view back to the default-series rule.
    /// A profile view's quantity chip: the view draws `q` along its path,
    /// following the rule again, and the canvas colour follows it until the
    /// user picks a colour chip.
    pub fn set_profile_quantity(&mut self, id: &str, q: QuantityView) {
        if let Some(p) = self.results.plots.iter_mut().find(|p| p.id == id)
            && p.kind == PlotKind::Profile
        {
            p.profile_quantity = Some(q);
            p.auto = true;
            p.channels.clear();
        }
        self.follow_view_colour();
    }

    pub fn reset_plot_to_auto(&mut self, id: &str) {
        if let Some(p) = self.results.plots.iter_mut().find(|p| p.id == id)
            && p.kind != PlotKind::Custom
        {
            p.auto = true;
            p.channels.clear();
        }
    }

    /// After a run: the views of the displayed result exist, and unless the
    /// user picked a view for this document the opening view is active (the
    /// result's [`opening_view`] for a transient run, the profile for a steady
    /// one, whose dock shows its tables).
    pub fn apply_default_view(&mut self) {
        let (Some(config), Some(result)) = (
            self.results.result_config.clone(),
            self.results.result.clone(),
        ) else {
            return;
        };
        let kinds = result_view_kinds(&result);
        self.ensure_result_views(&kinds);
        let active_ok = self
            .results
            .active_plot_id
            .as_ref()
            .and_then(|id| self.results.plots.iter().find(|p| &p.id == id))
            .is_some_and(|p| p.kind == PlotKind::Custom || kinds.contains(&p.kind));
        if self.results.view_chosen && active_ok {
            return;
        }
        let opening = match &*result {
            SolveOutput::Transient(_) => PlotKind::Quantity(opening_view(&config, &result)),
            SolveOutput::Steady(_) => PlotKind::Profile,
        };
        if let Some(id) = self.result_view_id(opening) {
            self.results.active_plot_id = Some(id);
        }
        self.follow_view_colour();
    }

    pub fn add_result_plot(&mut self, mode: ResultMode) -> String {
        let id = self.results.plot_ids.next_id();
        let mut plot = new_plot(id.clone(), mode);
        // A steady custom view starts on the main path's pressures (the
        // profile's default), not on an empty plot.
        if mode == ResultMode::Steady
            && let (Some(config), Some(result)) = (
                self.results.result_config.clone(),
                self.results.result.clone(),
            )
        {
            plot.channels = crate::state::default_series::profile_channels(
                &config,
                &result,
                QuantityView::Pressure,
                None,
            );
            plot.name = crate::state::result_plots::derive_plot_name(
                plot.x_axis,
                &crate::state::result_plots::plot_channels(
                    &plot,
                    &crate::state::channels::list_channels(&config, Some(&result)),
                ),
            );
        }
        self.results.plots.push(plot);
        self.results.active_plot_id = Some(id.clone());
        id
    }

    pub fn remove_result_plot(&mut self, id: &str) {
        let plots = &mut self.results.plots;
        let Some(index) = plots.iter().position(|p| p.id == id) else {
            return;
        };
        plots.remove(index);
        // Closing the active tab lands on its neighbour, not on nothing.
        if self.results.active_plot_id.as_deref() == Some(id) {
            self.results.active_plot_id = plots
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|i| plots.get(i)))
                .map(|p| p.id.clone());
        }
    }

    pub fn set_active_result_plot(&mut self, id: &str) {
        if self.results.plots.iter().any(|p| p.id == id) {
            self.results.active_plot_id = Some(id.to_string());
        }
    }

    /// Replace a plot with an edited copy (the id never changes).
    pub fn update_result_plot(&mut self, plot: ResultPlot) {
        if let Some(slot) = self.results.plots.iter_mut().find(|p| p.id == plot.id) {
            *slot = plot;
        }
    }
}
