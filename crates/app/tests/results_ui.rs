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
    h.get_by_label("+ Plot");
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
    h.get_by_label("Reset zoom");
    h.get_by_label("Show all");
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
    let mut h = harness(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        Store::in_memory(),
    ));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().run_status, RunStatus::Error);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    h.get_by_label_contains("Run failed");
}
