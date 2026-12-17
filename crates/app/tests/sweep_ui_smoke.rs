//! UI smoke tests for the Sweep workspace through `egui_kittest`: define a small
//! sweep on a shipped example, run it to completion on the synchronous backend,
//! read the table, export, promote; a scripted solver for the lock and cancel.
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::solve::{ProgressPayload, SolveOutput};
use openflume_app::state::solver_runner::{JobEvent, RunEvent, ScriptedBackend, SharedScripted};
use openflume_app::state::store::{RunStatus, Store};
use openflume_app::state::sweep::SolveJobStatus;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;
use std::cell::RefCell;
use std::rc::Rc;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 900.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn store_for(slug: &str) -> Store {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    store
}

fn app_for(slug: &str) -> StudioApp {
    StudioApp::with_store(Box::new(TestPlatform::default()), store_for(slug))
}

/// At least one label on screen contains `text` (a status summary appears both in
/// the job header and in the progress line).
#[track_caller]
fn seen(h: &Harness<'static, StudioApp>, text: &str) {
    assert!(
        h.query_all_by_label_contains(text).count() >= 1,
        "nothing on screen contains {text:?}"
    );
}

fn job_status(h: &mut Harness<'static, StudioApp>, i: usize) -> SolveJobStatus {
    h.state_mut().sweep_parts_for_tests().unwrap().sweep.jobs()[i].status
}

fn variant_config(
    h: &mut Harness<'static, StudioApp>,
    job: usize,
    variant: usize,
) -> std::sync::Arc<openflume_core::schema::NetworkConfig> {
    let sweep = h.state_mut().sweep_parts_for_tests().unwrap().sweep;
    openflume_app::state::sweep::runner::sweep_solve_units(&sweep.jobs()[job]).unwrap()[variant]
        .config
        .clone()
}

#[test]
fn a_default_sweep_runs_to_completion_through_the_buttons_and_the_table_renders() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    // The form preselects a target and offers the three actions.
    h.get_by_label("Define a sweep");
    h.get_by_label("New sweep");
    h.get_by_label("Create");
    h.get_by_label("Run Sweep").click();
    h.run_steps(4);

    // The synchronous backend ran the whole job inside the click.
    assert_eq!(job_status(&mut h, 0), SolveJobStatus::Completed);
    seen(&h, "5/5 completed");
    // The table: five numbered rows with a diary button and Promote each.
    assert_eq!(h.query_all_by_label("Promote").count(), 5);
    h.get_by_label_contains("Solve detail");
    h.get_by_label("Export CSV");
    // The session note and the outline entry.
    h.get_by_label_contains("Parameter sweeps are session-only");
    h.get_by_label_contains("Sweeps (1)");
    // The document was never touched.
    let s = &h.state().store;
    assert!(!s.dirty());
    assert!(s.results().run_history.is_empty());
}

#[test]
fn export_csv_writes_one_row_per_variant_and_promote_files_the_run() {
    let platform = TestPlatform::default();
    let saved = platform.saved.clone();
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        store_for("three-pipe-junction"),
    ));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    h.get_by_label("Run Sweep").click();
    h.run_steps(4);

    h.get_by_label("Export JSON").click();
    h.run_steps(2);
    {
        let files = saved.borrow();
        let (name, text) = files.last().expect("the JSON was handed to the platform");
        assert!(name.ends_with(".json"), "{name}");
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["variants"].as_array().unwrap().len(), 5);
    }
    h.get_by_label("Export CSV").click();
    h.run_steps(2);
    {
        let files = saved.borrow();
        let (name, text) = files.last().expect("the CSV was handed to the platform");
        assert!(name.contains("-sweep-") && name.ends_with(".csv"), "{name}");
        assert!(text.contains("# base_config_hash="));
        let header = text.lines().position(|l| l.starts_with("index,")).unwrap();
        assert_eq!(text.lines().count() - header - 1, 5);
    }

    // Promote the third point: a saved variant, its run filed under it, shown.
    h.get_all_by_label("Promote").nth(2).unwrap().click();
    h.run_steps(4);
    let s = &h.state().store;
    assert_eq!(s.variants().len(), 1);
    assert_eq!(s.results().run_history.len(), 1);
    assert_eq!(s.active_variant(), Some(s.variants()[0].id.as_str()));
    assert_eq!(s.view.active_tab, AppTab::Results);
    // …and the sweep row for it is still there for the next promote.
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Promote").count(), 5);
}

#[test]
fn a_transient_option_free_sweep_on_a_real_example_completes_and_is_charted() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    {
        let openflume_app::ui::app::SweepParts {
            store,
            sweep,
            runner,
            ui,
        } = h
            .state_mut()
            .sweep_parts_for_tests()
            .expect("created on frame 1");
        assert!(ui.choose_target_for_tests(store, "Settings · endTime"));
        ui.set_range_for_tests(0.5, 1.0, 2.0);
        assert_eq!(ui.submit(store, sweep, runner, true), None);
    }
    h.run_steps(6);
    assert_eq!(job_status(&mut h, 0), SolveJobStatus::Completed);
    // Two transient variants, charted (the chart title names the metric).
    seen(&h, "2/2 completed");
    assert!(h.query_all_by_label("Peak |mdot|").count() >= 1);
}

#[test]
fn a_blocked_definition_creates_no_job() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    {
        let openflume_app::ui::app::SweepParts {
            store,
            sweep,
            runner,
            ui,
        } = h.state_mut().sweep_parts_for_tests().unwrap();
        assert!(ui.choose_target_for_tests(store, "Settings · tolerance"));
        ui.set_range_for_tests(1e-8, 1e-6, 99.0);
        let notice = ui.submit(store, sweep, runner, true).expect("blocked");
        assert!(notice.contains("count"), "{notice}");
        assert!(sweep.jobs().is_empty());
    }
    h.run_steps(3);
    seen(&h, "Sweep count must be");
}

// ── a scripted solver: lock-out and cancel ─────────────────────────────────

struct ScriptedPlatform {
    inner: TestPlatform,
    script: Rc<RefCell<ScriptedBackend>>,
}

impl openflume_app::platform::Platform for ScriptedPlatform {
    fn storage(&self) -> Box<dyn openflume_app::state::persistence::Storage> {
        self.inner.storage()
    }
    fn save_text(
        &self,
        n: &str,
        c: &str,
        f: &str,
        e: &str,
    ) -> openflume_app::platform::SaveOutcome {
        self.inner.save_text(n, c, f, e)
    }
    fn request_open_model(&self, ctx: &egui::Context) {
        self.inner.request_open_model(ctx)
    }
    fn take_opened(&self) -> Option<Result<openflume_app::platform::OpenedFile, String>> {
        None
    }
    fn startup_args(&self) -> openflume_app::platform::StartupArgs {
        Default::default()
    }
    fn solver_backend(
        &self,
        _wake: openflume_app::platform::Waker,
    ) -> Box<dyn openflume_app::state::solver_runner::SolveBackend> {
        Box::new(SharedScripted(self.script.clone()))
    }
}

#[test]
fn a_running_sweep_locks_manual_run_and_cancel_keeps_the_finished_rows() {
    let script: Rc<RefCell<ScriptedBackend>> = Default::default();
    let app = StudioApp::with_store(
        Box::new(ScriptedPlatform {
            inner: TestPlatform::default(),
            script: script.clone(),
        }),
        store_for("three-pipe-junction"),
    );
    let mut h = harness(app);
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    h.get_by_label("Run Sweep").click();
    h.run_steps(3);

    // Variant 1 is in flight on the scripted solver.
    assert_eq!(script.borrow().spawned.len(), 1);
    assert_eq!(job_status(&mut h, 0), SolveJobStatus::Running);
    // The toolbar Run is locked (disabled) and the palette offers Cancel only.
    assert!(
        h.get_by_label("Run").accesskit_node().is_disabled(),
        "manual Run must be paused during a sweep"
    );
    assert_eq!(
        h.state_mut().store.results().run_status,
        RunStatus::Idle,
        "a sweep never touches the manual run status"
    );
    // Live progress reaches the status line.
    let job = script.borrow().spawned[0].id;
    script.borrow_mut().queue.push(JobEvent {
        job,
        event: RunEvent::Progress(ProgressPayload::Steady {
            iteration: 3,
            residual: 1e-4,
        }),
    });
    h.run_steps(3);
    h.get_by_label_contains("Running variant 1/5");
    h.get_by_label_contains("iter 3");

    // Variant 1 completes (a real result), variant 2 starts.
    let config = variant_config(&mut h, 0, 0);
    let result = openflume_app::state::solve::execute_solve(
        &config,
        openflume_core::schema::SolveMode::Steady,
        None,
        0,
        &mut |_| {},
    )
    .unwrap();
    assert!(matches!(result, SolveOutput::Steady(_)));
    script.borrow_mut().queue.push(JobEvent {
        job,
        event: RunEvent::Done(result),
    });
    h.run_steps(3);
    assert_eq!(script.borrow().spawned.len(), 2);

    // Cancel: finished rows stay, the rest become cancelled, and Run is back.
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert_eq!(job_status(&mut h, 0), SolveJobStatus::Cancelled);
    seen(&h, "1/5 completed");
    assert!(!h.get_by_label("Run").accesskit_node().is_disabled());
    h.get_by_label("Rerun incomplete");
}

#[test]
fn a_variants_diary_opens_in_a_window_and_a_promoted_run_keeps_it() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    h.get_by_label("Run Sweep").click();
    h.run_steps(4);

    // The diary column: one button per completed variant ("N events").
    assert_eq!(h.query_all_by_label_contains(" events").count(), 5);
    h.get_all_by_label_contains(" events")
        .next()
        .unwrap()
        .click();
    h.run_steps(3);
    seen(&h, "Solver diary — variant 1");
    seen(&h, "converged");

    // Promote: the run record carries the variant's own diary.
    h.get_all_by_label("Promote").next().unwrap().click();
    h.run_steps(4);
    let s = &h.state().store;
    let rec = s.results().run_history.last().unwrap();
    assert!(rec.diary.is_some());
    assert_eq!(s.results().result_diary.as_ref(), rec.diary.as_ref());
}

#[test]
fn an_option_sweep_shows_the_checklist_and_names_the_options_in_the_table() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    h.run_steps(3);
    let label = {
        let openflume_app::ui::app::SweepParts { store, ui, .. } =
            h.state_mut().sweep_parts_for_tests().unwrap();
        let label = openflume_app::state::sweep::list_sweep_targets(store.config())
            .into_iter()
            .find(|d| !d.is_numeric())
            .map(|d| d.label().to_string())
            .expect("a pipe offers the fluid-inertia axis");
        assert!(ui.choose_target_for_tests(store, &label));
        label
    };
    h.run_steps(3);
    // The checklist: one row per option, with the "Options" caption.
    h.get_by_label("Options");
    seen(&h, "Quasi-steady");
    h.get_by_label("Run Sweep").click();
    h.run_steps(4);
    let (id, status) = {
        let sweep = h.state_mut().sweep_parts_for_tests().unwrap().sweep;
        (sweep.jobs()[0].id.clone(), sweep.jobs()[0].status)
    };
    assert!(
        matches!(status, SolveJobStatus::Completed | SolveJobStatus::Failed),
        "{label}: {status:?}"
    );
    // The first row is named by the option's label, not a number.
    seen(&h, "Quasi-steady");
    let _ = id;
}
