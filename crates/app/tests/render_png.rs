//! Developer aid: renders the studio to PNGs for visual review.
//! `OPENFLUME_RENDER_DIR=/tmp/shots cargo test -p openflume-app --test render_png`
//! (a no-op without the variable, so CI never needs a GPU adapter).

mod common;

use common::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::{AppTab, SettingsTab};
use openflume_app::ui::StudioApp;

fn shot(h: &mut egui_kittest::Harness<'static, StudioApp>, dir: &std::path::Path, name: &str) {
    h.run_steps(4);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn render_screens() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = Store::in_memory();
    let ex =
        openflume_app::state::examples::example_by_slug("water-water-counterflow-heat-exchanger")
            .unwrap();
    store.load_example(ex.load().unwrap());
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    shot(&mut h, &dir, "hx-canvas");
    let first_cond = h
        .state()
        .store
        .config()
        .conductors
        .iter()
        .flatten()
        .next()
        .map(|c| c.id.clone());
    if let Some(c) = first_cond {
        h.state_mut().store.set_selection(Selection::Conductor(c));
        shot(&mut h, &dir, "hx-conductor");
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
        shot(&mut h, &dir, "hx-solid");
    }
    let node = h.state().store.config().nodes.first().map(|c| c.id.clone());
    if let Some(c) = node {
        h.state_mut().store.set_selection(Selection::Node(c));
        shot(&mut h, &dir, "hx-node");
    }
    h.state_mut().store.set_active_tab(AppTab::Config);
    for (tab, name) in [
        (SettingsTab::Solver, "solver"),
        (SettingsTab::Fluids, "fluids"),
        (SettingsTab::Units, "units"),
        (SettingsTab::Physics, "physics"),
    ] {
        h.state_mut().store.set_settings_tab(tab);
        shot(&mut h, &dir, &format!("setup-{name}"));
    }
    h.state_mut().store.set_active_tab(AppTab::Editor);
    h.state_mut().store.set_selection(Selection::None);
    h.state_mut().store.set_show_command_palette(true);
    shot(&mut h, &dir, "palette");
    h.state_mut().store.set_show_command_palette(false);
    h.state_mut().request_model_view_for_tests(true);
    shot(&mut h, &dir, "text-view");
    h.state_mut().request_model_view_for_tests(false);
    shot(&mut h, &dir, "table-view");
}

#[test]
fn render_library_and_3d() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = Store::in_memory();
    let ex =
        openflume_app::state::examples::example_by_slug("water-water-counterflow-heat-exchanger")
            .unwrap();
    store.load_example(ex.load().unwrap());
    store.set_canvas_view(openflume_app::state::store::CanvasView::Physical);
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    shot(&mut h, &dir, "3d-iso");
    h.state_mut()
        .store
        .set_camera3d(openflume_app::state::projection3d::ViewPreset::Top.camera());
    shot(&mut h, &dir, "3d-top");
    h.state_mut().open_library_window_for_tests();
    shot(&mut h, &dir, "library-window");
    h.state_mut().open_component_editor_for_tests();
    shot(&mut h, &dir, "component-editor");
}

#[test]
fn render_results() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (slug, name) in [
        ("three-pipe-junction", "results-steady"),
        ("tank-blowdown", "results-transient"),
    ] {
        let mut store = Store::in_memory();
        store.load_example(
            openflume_app::state::examples::example_by_slug(slug)
                .unwrap()
                .load()
                .unwrap(),
        );
        let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
        app.set_run_for_tests(true);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1360.0, 900.0))
            .build_state(
                |ctx, app: &mut StudioApp| {
                    let mut frame = eframe::Frame::_new_kittest();
                    eframe::App::update(app, ctx, &mut frame);
                },
                app,
            );
        h.run_steps(3);
        h.state_mut()
            .store
            .set_color_by(Some(openflume_app::state::channels::ChannelField::Pressure));
        shot(&mut h, &dir, &format!("{name}-canvas"));
        h.state_mut().store.set_active_tab(AppTab::Results);
        h.state_mut().seed_plot_for_tests();
        shot(&mut h, &dir, name);
    }
}

#[test]
fn render_sweep_screens() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = Store::in_memory();
    store.load_example(
        openflume_app::state::examples::example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1360.0, 980.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(2);
    h.state_mut().store.set_active_tab(AppTab::Sweep);
    shot(&mut h, &dir, "sweep-form");
    use egui_kittest::kittest::Queryable;
    h.get_by_label("Run sweep").click();
    shot(&mut h, &dir, "sweep-done");
    {
        let openflume_app::ui::app::SweepParts { store, ui, .. } =
            h.state_mut().sweep_parts_for_tests().unwrap();
        let label = openflume_app::state::sweep::list_sweep_targets(store.config())
            .into_iter()
            .find(|d| !d.is_numeric())
            .map(|d| d.label().to_string())
            .unwrap();
        assert!(ui.choose_target_for_tests(store, &label));
    }
    h.get_by_label("Run sweep").click();
    shot(&mut h, &dir, "sweep-options");
}
