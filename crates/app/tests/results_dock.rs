//! The results dock and the automatic colouring through `egui_kittest`: what a
//! Run shows on the Model tab without another click.
mod common;

use common::*;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use openflume_app::state::channels::ChannelField;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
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

fn run(h: &mut Harness<'static, StudioApp>) {
    h.get_by_label("Run").click();
    h.run_steps(4);
}

fn chip_on(h: &Harness<'static, StudioApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
        || h.get_by_label(label).accesskit_node().is_selected() == Some(true)
}

#[test]
fn a_steady_run_opens_the_dock_with_tables_and_colours_by_pressure() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    assert!(
        h.query_by_label("Collapse results").is_none(),
        "no dock before a run"
    );
    assert_eq!(h.state().store.results().color_by, None);
    run(&mut h);
    assert_eq!(
        h.state().store.view.active_tab,
        AppTab::Editor,
        "Run stays on the Model tab"
    );
    h.get_by_label("Collapse results");
    // the compact table row of the junction, with its solved pressure
    h.get_by_label_contains("Junction: P (kPa) 283.9");
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Pressure),
        "Run colours the canvas by pressure"
    );
    assert!(chip_on(&h, "Colour by Pressure"));
}

#[test]
fn clicking_a_table_row_selects_its_element() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label_contains("Pipe 2: Flow (kg/s)").click();
    h.run_steps(3);
    assert_eq!(*h.state().store.selection(), Selection::Branch("b2".into()));
    let row = h.get_by_label_contains("Pipe 2: Flow (kg/s)");
    let node = row.accesskit_node();
    assert!(
        node.toggled() == Some(Toggled::True) || node.is_selected() == Some(true),
        "the selected element's row is highlighted"
    );
}

#[test]
fn collapsing_the_dock_survives_later_runs_in_the_session() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Collapse results").click();
    h.run_steps(3);
    assert!(h.state().store.results().dock_collapsed);
    assert!(h.query_by_label("Collapse results").is_none());
    h.get_by_label("Show results");
    run(&mut h);
    assert!(
        h.query_by_label("Collapse results").is_none(),
        "a second Run keeps the dock collapsed"
    );
    // a new document is the same session
    h.state_mut()
        .store
        .load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Collapse results").is_none());
    h.get_by_label("Show results").click();
    h.run_steps(3);
    h.get_by_label("Collapse results");
    assert!(!h.state().store.results().dock_collapsed);
}

#[test]
fn clicking_a_colour_chip_recolours_and_the_choice_survives_the_next_run() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Colour by Mass flow").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().color_by, Some(ChannelField::Mdot));
    assert!(chip_on(&h, "Colour by Mass flow"));
    assert!(!chip_on(&h, "Colour by Pressure"));
    h.get_by_label("Colour by ΔP").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().color_by, Some(ChannelField::DP));
    run(&mut h);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::DP),
        "the user's choice wins over Run's default"
    );
}

#[test]
fn the_quality_chip_is_offered_only_for_a_two_phase_result() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Colour by Quality").is_none());
    let mut h = harness(app_for("cryogenic-line-cooldown"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Colour by Quality").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Quality)
    );
}

#[test]
fn the_colour_range_sliders_sit_behind_the_range_toggle() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Scale minimum").is_none());
    h.get_by_label("Colour range").click();
    h.run_steps(3);
    h.get_by_label("Scale minimum");
    h.get_by_label("Scale maximum");
}

#[test]
fn the_open_dock_goes_idle() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Collapse results");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let frames = h.try_run().expect("the app goes idle with the dock open");
    assert!(frames <= 10, "{frames} frames");
}
