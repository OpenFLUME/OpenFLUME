//! UI smoke tests for the run → results experience: an example is run from the
//! toolbar through the (inline) runner and the Results tab is rendered.
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::store::{RunStatus, Store};
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn app_for(slug: &str) -> StudioApp {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

#[test]
fn clicking_run_solves_a_steady_example_and_the_results_tab_renders_it() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    assert_eq!(h.state().store.results().run_status, RunStatus::Done);
    assert_eq!(h.state().store.results().run_history.len(), 1);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(6);
    // the run title, the plot tabs and the default disclosures are on screen
    h.get_by_label("converged");
    h.get_by_label("New custom view");
    h.get_by_label_contains("Run details");
}

#[test]
fn a_transient_example_streams_and_finishes_and_charts_render() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    assert_eq!(h.state().store.results().run_status, RunStatus::Done);
    h.state_mut().store.set_active_tab(AppTab::Results);
    // a plot with every node pressure and temperature
    {
        let (ids, mode) = {
            let r = h.state().store.results();
            let inv = openflume_app::state::channels::list_channels(
                r.result_config.as_ref().unwrap(),
                r.result.as_deref(),
            );
            let keys: Vec<String> = inv
                .iter()
                .filter(|c| {
                    c.channel.entity == openflume_app::state::channels::ChannelEntity::Node
                        && matches!(
                            c.channel.field,
                            openflume_app::state::channels::ChannelField::Pressure
                                | openflume_app::state::channels::ChannelField::Temperature
                        )
                })
                .map(|c| c.key.clone())
                .collect();
            (keys, openflume_app::state::channels::ResultMode::Transient)
        };
        let s = &mut h.state_mut().store;
        let id = s.add_result_plot(mode);
        let mut p = s
            .results()
            .plots
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .clone();
        p.channels = ids;
        s.update_result_plot(p);
    }
    h.run_steps(8);
    h.get_by_label("More");
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Tank · Pressure");
}

#[test]
fn every_example_runs_and_renders_its_results() {
    for ex in openflume_app::state::examples::examples() {
        // The thruster and tank-fill examples are long solves; they have their own
        // (scientific) coverage in core.  The shell test is about the UI.
        if matches!(
            ex.slug.as_str(),
            "lox-rp-1-thruster-combustor"
                | "lox-rp-1-thruster-transient-startup"
                | "lh2-tank-no-vent-fill"
                | "cryogenic-line-cooldown"
                | "extension-cryo-tank-vent-control-transient"
        ) {
            continue;
        }
        let mut h = harness(app_for(&ex.slug));
        h.run_steps(2);
        h.get_by_label("Run").click();
        h.run_steps(4);
        let status = h.state().store.results().run_status;
        assert!(
            matches!(status, RunStatus::Done | RunStatus::Error),
            "{}: {status:?}",
            ex.slug
        );
        h.state_mut().store.set_active_tab(AppTab::Results);
        h.run_steps(6);
    }
}

#[test]
fn a_failed_preflight_shows_the_error_banner() {
    // One loose boundary: authored, but no network to solve.  (Run on an empty
    // model files no run at all; see tests/ux_polish.rs.)
    let mut store = Store::in_memory();
    store.new_network_from(decode(serde_json::json!({
        "meta": { "name": "Loose", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": []
    })));
    let mut h = harness(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        store,
    ));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_status, RunStatus::Error);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    h.get_by_label_contains("Run failed");
}

#[test]
fn the_canvas_shows_the_scrubber_colour_legend_and_readouts_after_a_transient_run() {
    use openflume_app::state::channels::ChannelField;
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut()
        .store
        .set_color_by(Some(ChannelField::Pressure));
    h.run_steps(4);
    // legend and scrubber are live
    h.get_by_label("Play");
    h.get_by_label("Time index");
    h.get_by_label("Colour range").click();
    h.run_steps(2);
    h.get_by_label("Scale minimum");
    // scrubbing moves the displayed sample
    h.state_mut().store.set_time_index(Some(100));
    h.run_steps(3);
    // playing advances the index and finishes at the end
    h.get_by_label("Play").click();
    for _ in 0..80 {
        h.step();
    }
    assert!(h.state().store.results().time_index.is_some());
}

#[test]
fn a_second_run_appends_history_and_lists_in_the_outline() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(3);
    h.get_by_label("Run").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_history.len(), 2);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    // the outline lists both runs newest first
    assert!(h.query_all_by_label_contains("Run 2").count() >= 1);
    assert!(h.query_all_by_label_contains("Run 1").count() >= 1);
}

#[test]
fn results_discard_asks_first() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_history.len(), 1);
    h.get_by_label("Discard all").click();
    h.run_steps(3);
    assert_eq!(h.state().confirm_title(), Some("Discard all results?"));
    assert_eq!(h.state().store.results().run_history.len(), 1);
    h.state_mut().resolve_confirm(true);
    h.run_steps(2);
    assert!(h.state().store.results().run_history.is_empty());
}

/// A platform whose solver is driven by the test.
struct ScriptedPlatform {
    inner: TestPlatform,
    script: std::rc::Rc<std::cell::RefCell<openflume_app::state::solver_runner::ScriptedBackend>>,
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
        Box::new(openflume_app::state::solver_runner::SharedScripted(
            self.script.clone(),
        ))
    }
}

#[test]
fn a_running_solve_shows_cancel_and_progress_and_cancel_keeps_the_partial_diary() {
    use openflume_app::state::solve::ProgressPayload;
    use openflume_app::state::solver_runner::{JobEvent, RunEvent};
    let script: std::rc::Rc<std::cell::RefCell<_>> = Default::default();
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let app = StudioApp::with_store(
        Box::new(ScriptedPlatform {
            inner: TestPlatform::default(),
            script: script.clone(),
        }),
        store,
    );
    let mut h = harness(app);
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_status, RunStatus::Running);
    h.get_by_label("Cancel");
    h.get_by_label("Running…");
    // a transient progress report fills the toolbar bar
    let job = script.borrow().spawned.last().unwrap().id;
    script.borrow_mut().queue.push(JobEvent {
        job,
        event: RunEvent::Progress(ProgressPayload::Transient {
            step: 5,
            total_steps: Some(10),
            time: 2.5,
            end_time: 5.0,
            dt: Some(0.01),
            partial: None,
        }),
    });
    h.run_steps(3);
    h.get_by_label_contains("t = 2.5 s / 5 s");
    // the Results tab shows "Running…" while there is nothing to draw yet
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    assert!(h.query_all_by_label_contains("Running").count() >= 2);
    // Cancel: the backend is asked, the job ends as cancelled with a partial diary
    h.get_by_label("Cancel").click();
    h.run_steps(2);
    assert_eq!(script.borrow().cancelled, [job]);
    script.borrow_mut().queue.push(JobEvent {
        job,
        event: RunEvent::Cancelled,
    });
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_status, RunStatus::Cancelled);
    h.get_by_label_contains("Cancelled before completion");
    h.get_by_label_contains("Solver diary");
    h.get_by_label("Run"); // the Run button is back
}

#[test]
fn save_writes_the_model_and_the_runs_sidecar_when_runs_exist() {
    let platform = TestPlatform::default();
    let saved = platform.saved.clone();
    let mut store = Store::in_memory();
    store.load_example(
        example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let mut h = harness(StudioApp::with_store(Box::new(platform), store));
    h.run_steps(2);
    h.get_by_label("Save").click();
    h.run_steps(2);
    assert_eq!(
        saved.borrow().len(),
        1,
        "no runs yet: only the model is written"
    );
    h.get_by_label("Run").click();
    h.run_steps(3);
    h.get_by_label("Save").click();
    h.run_steps(2);
    let files = saved.borrow();
    assert_eq!(files.len(), 3);
    assert!(
        files[1].0.ends_with(".fn") && files[2].0.ends_with(".runs.json"),
        "{:?}",
        files.iter().map(|f| &f.0).collect::<Vec<_>>()
    );
    assert!(openflume_app::state::runs_file::is_runs_file_text(
        &files[2].1
    ));
}
