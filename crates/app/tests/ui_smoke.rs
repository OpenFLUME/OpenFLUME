//! Headless UI smoke tests: the whole studio shell is built and run for a number
//! of frames through `egui_kittest`, with different documents and tabs, so a
//! panic in any panel (outline, canvas, inspector, setup, model views) fails CI.

mod common;

use common::*;
use egui_kittest::Harness;
use openflume_app::state::examples::examples;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::{AppTab, SettingsTab};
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

fn app_with(store: Store) -> StudioApp {
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

#[test]
fn the_empty_studio_renders() {
    let mut h = harness(app_with(Store::in_memory()));
    h.run_steps(4);
    assert!(h.state().frames >= 4);
}

#[test]
fn every_example_renders_on_the_canvas_with_a_selection_in_the_inspector() {
    for ex in examples() {
        let mut store = Store::in_memory();
        store.load_example(ex.load().unwrap());
        // Select the first node / branch so the inspector draws too.
        if let Some(n) = store.config().nodes.first() {
            let id = n.id.clone();
            store.set_selection(Selection::Node(id));
        }
        let mut h = harness(app_with(store));
        h.run_steps(3);
        let branch = h
            .state()
            .store
            .config()
            .branches
            .first()
            .map(|b| b.id.clone());
        if let Some(b) = branch {
            h.state_mut().store.set_selection(Selection::Branch(b));
            h.run_steps(3);
        }
        let cond = h
            .state()
            .store
            .config()
            .conductors
            .iter()
            .flatten()
            .next()
            .map(|c| c.id.clone());
        if let Some(c) = cond {
            h.state_mut().store.set_selection(Selection::Conductor(c));
            h.run_steps(3);
        }
        let solid = h
            .state()
            .store
            .config()
            .solid_nodes
            .iter()
            .flatten()
            .next()
            .map(|c| c.id.clone());
        if let Some(c) = solid {
            h.state_mut().store.set_selection(Selection::SolidNode(c));
            h.run_steps(3);
        }
    }
}

#[test]
fn every_setup_section_renders_for_a_rich_model() {
    let mut store = Store::in_memory();
    let ex =
        openflume_app::state::examples::example_by_slug("water-water-counterflow-heat-exchanger")
            .unwrap();
    store.load_example(ex.load().unwrap());
    store.set_active_tab(AppTab::Config);
    let mut h = harness(app_with(store));
    for tab in [
        SettingsTab::Solver,
        SettingsTab::Physics,
        SettingsTab::Fluids,
        SettingsTab::Species,
        SettingsTab::Units,
        SettingsTab::Extensibility,
    ] {
        h.state_mut().store.set_settings_tab(tab);
        h.run_steps(3);
    }
    for tab in [AppTab::Sweep, AppTab::Results, AppTab::Editor] {
        h.state_mut().store.set_active_tab(tab);
        h.run_steps(2);
    }
}

#[test]
fn the_command_palette_and_subnetwork_tab_render() {
    let mut store = Store::in_memory();
    let ex = openflume_app::state::examples::example_by_slug("three-pipe-junction").unwrap();
    store.load_example(ex.load().unwrap());
    let ids: Vec<String> = store
        .config()
        .nodes
        .iter()
        .take(2)
        .map(|n| n.id.clone())
        .collect();
    store.set_canvas_selection(ids);
    let gid = store.create_subnetwork().unwrap();
    let mut h = harness(app_with(store));
    h.run_steps(3);
    h.state_mut().store.open_group_tab(&gid);
    h.run_steps(3);
    h.state_mut().store.set_show_command_palette(true);
    h.run_steps(3);
}

#[test]
fn startup_example_link_loads_the_example() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("tank-blowdown".into()),
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(
        Box::new(platform),
        Store::in_memory(),
    ));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "Tank blowdown");
}

#[test]
fn a_startup_link_over_existing_work_asks_before_replacing() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("tank-blowdown".into()),
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(Box::new(platform), store()));
    h.run_steps(2);
    assert_eq!(
        h.state().store.config().meta.name,
        "Test",
        "not replaced until accepted"
    );
}

#[test]
fn an_unknown_example_slug_leaves_the_model_alone() {
    let platform = TestPlatform {
        args: openflume_app::platform::StartupArgs {
            example: Some("nope".into()),
        },
        ..Default::default()
    };
    let mut h = harness(StudioApp::with_store(Box::new(platform), store()));
    h.run_steps(2);
    assert_eq!(h.state().store.config().meta.name, "Test");
}
