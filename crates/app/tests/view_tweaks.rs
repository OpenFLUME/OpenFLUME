//! The view tweaks through `egui_kittest`: the canvas grid toggle and the 3D
//! ground grid, the view options' eye toggles, the global-map icon, the colour
//! range slider, Change type on the selection bar and the Duplicate / Repeat
//! naming.
mod common;

use common::*;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::persistence::{MemoryStorage, Prefs, Storage};
use openflume_app::state::store::{CanvasView, Store};
use openflume_app::ui::StudioApp;

type H = Harness<'static, StudioApp>;

fn harness(app: StudioApp) -> H {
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
    app_in(Store::in_memory(), slug)
}

fn app_in(mut store: Store, slug: &str) -> StudioApp {
    store.load_example(
        openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .load()
            .unwrap(),
    );
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn ready(slug: &str) -> H {
    let mut h = harness(app_for(slug));
    h.run_steps(4);
    h
}

// ── 1. the grid toggle and the 3D ground grid ───────────────────────────

#[test]
fn the_grid_toggle_hides_and_shows_the_grid_and_persists() {
    let storage = MemoryStorage::default();
    let mut h = harness(app_in(
        Store::boot(Box::new(storage.clone())),
        "tank-blowdown",
    ));
    h.run_steps(4);
    assert!(h.state().store.prefs.show_grid, "shown by default");
    h.get_by_label("Grid").click();
    h.run_steps(2);
    assert!(!h.state().store.prefs.show_grid);
    assert!(
        !Prefs::load(&storage).show_grid,
        "persisted with the view prefs"
    );
    // the bare G shortcut on the canvas
    h.key_press(Key::G);
    h.run_steps(2);
    assert!(h.state().store.prefs.show_grid);
    assert!(Prefs::load(&storage).show_grid);
    // a reload keeps it
    storage.set("fluids-network-show-grid-v1", "0").unwrap();
    let h2 = {
        let mut h2 = harness(app_in(
            Store::boot(Box::new(storage.clone())),
            "tank-blowdown",
        ));
        h2.run_steps(2);
        h2
    };
    assert!(!h2.state().store.prefs.show_grid);
}

#[test]
fn g_does_not_toggle_the_grid_while_typing() {
    let mut h = ready("tank-blowdown");
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    h.get_by_label("Search commands").type_text("g");
    h.run_steps(2);
    assert!(h.state().store.prefs.show_grid, "typing g is text");
}

#[test]
fn the_palette_toggles_the_grid() {
    let mut h = ready("tank-blowdown");
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    h.get_by_label("Search commands").type_text("canvas grid");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert!(!h.state().store.prefs.show_grid);
}

#[test]
fn the_3d_view_draws_a_ground_grid_that_follows_the_camera() {
    let mut h = ready("spacecraft-radiator-panel-ammonia-loop-heat-pipe");
    assert!(
        h.state_mut()
            .canvas_for_tests()
            .ground_grid_pieces()
            .is_empty(),
        "no ground grid in 2D"
    );
    h.state_mut().store.set_canvas_view(CanvasView::Physical);
    h.run_steps(3);
    let iso: Vec<_> = h
        .state_mut()
        .canvas_for_tests()
        .ground_grid_pieces()
        .to_vec();
    assert!(!iso.is_empty(), "a ground grid in 3D");
    // orbiting moves it (it is in world coordinates, not on the screen)
    h.state_mut().store.orbit_camera(40.0, 20.0);
    h.run_steps(2);
    let orbited = h
        .state_mut()
        .canvas_for_tests()
        .ground_grid_pieces()
        .to_vec();
    assert!(!orbited.is_empty());
    assert_ne!(iso, orbited, "the grid turned with the model");
    // edge-on (the Front camera) the plane is a line: nothing to draw
    h.state_mut()
        .store
        .set_camera3d(openflume_app::state::projection3d::ViewPreset::Front.camera());
    h.run_steps(2);
    assert!(
        h.state_mut()
            .canvas_for_tests()
            .ground_grid_pieces()
            .is_empty()
    );
    // the toggle applies to the 3D grid too
    h.state_mut()
        .store
        .set_camera3d(openflume_app::state::projection3d::ViewPreset::Top.camera());
    h.run_steps(2);
    assert!(
        !h.state_mut()
            .canvas_for_tests()
            .ground_grid_pieces()
            .is_empty()
    );
    h.get_by_label("Grid").click();
    h.run_steps(2);
    assert!(
        h.state_mut()
            .canvas_for_tests()
            .ground_grid_pieces()
            .is_empty()
    );
}

// ── 2. eyes instead of checkboxes ───────────────────────────────────────

#[test]
fn the_view_options_are_eye_toggles_that_hide_and_show() {
    let mut h = ready("spacecraft-radiator-panel-ammonia-loop-heat-pipe");
    h.get_by_label_contains("View options").click();
    h.run_steps(3);
    for name in [
        "fluid nodes",
        "thermal nodes",
        "fluid branches",
        "conduction ties",
        "convection ties",
        "radiation ties",
    ] {
        h.get_by_label(&format!("Hide {name}"));
    }
    assert!(
        h.query_by_label("Fluid nodes").is_none(),
        "no bare checkbox labels"
    );
    h.get_by_label("Hide radiation ties").click();
    h.run_steps(3);
    assert!(!h.state().store.prefs.canvas_visibility.radiation);
    // the row flipped to its show action and the list stayed open
    h.get_by_label("Show radiation ties").click();
    h.run_steps(3);
    assert!(h.state().store.prefs.canvas_visibility.radiation);
    h.get_by_label("Hide radiation ties");
}

// ── 3. the global-map icon ──────────────────────────────────────────────

#[test]
fn the_global_map_toggle_has_a_map_icon_distinct_from_the_grid() {
    use openflume_app::ui::icons::Icon;
    assert_eq!(Icon::Map.glyph(), egui_phosphor::regular::MAP_TRIFOLD);
    assert_ne!(Icon::Map.glyph(), Icon::Grid.glyph());
    let mut h = ready("tank-blowdown");
    let map_rect = h.get_by_label("Global map").rect();
    let grid_rect = h.get_by_label("Grid").rect();
    assert_ne!(map_rect, grid_rect, "two controls");
    let (grid, open) = (
        h.state().store.prefs.show_grid,
        h.state().store.prefs.global_map_open,
    );
    h.get_by_label("Global map").click();
    h.run_steps(3);
    assert_eq!(h.state().store.prefs.global_map_open, !open);
    assert_eq!(
        h.state().store.prefs.show_grid,
        grid,
        "the grid is untouched"
    );
}
