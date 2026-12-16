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
fn the_2d_grid_draws_at_every_zoom_when_on_and_never_when_off() {
    let mut h = ready("tank-blowdown");
    for zoom in [0.2_f32, 1.0, 4.0] {
        h.state_mut().canvas_for_tests().view_for(None).zoom = zoom;
        h.run_steps(2);
        let n = h.state_mut().canvas_for_tests().grid_lines_2d();
        assert!(n >= 4, "zoom {zoom}: {n} lines");
        // only the visible lines: bounded by the canvas size, not the world
        assert!(n < 1000, "zoom {zoom}: {n} lines");
    }
    h.state_mut().store.set_show_grid(false);
    for zoom in [0.2_f32, 1.0, 4.0] {
        h.state_mut().canvas_for_tests().view_for(None).zoom = zoom;
        h.run_steps(2);
        assert_eq!(
            h.state_mut().canvas_for_tests().grid_lines_2d(),
            0,
            "off at {zoom}"
        );
    }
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

// ── 4. the colour-range slider ──────────────────────────────────────────

use openflume_app::state::channels::{ChannelEntity, ChannelField};
use openflume_app::state::color_data::{
    ColorData, ColorInputs, color_for_value, ramp_end_colors, resolve_color_data,
};

/// The colour data the canvas paints this frame (the same inputs as
/// `ui::canvas::show`).
fn canvas_colors(h: &H) -> ColorData {
    let store = &h.state().store;
    let r = store.results();
    let f = r.color_by.expect("colouring on");
    resolve_color_data(&ColorInputs {
        config: store.config(),
        result: r.result.as_deref(),
        live_result: r.live_result.as_deref(),
        running: r.is_running(),
        color_by: Some(f),
        time_index: r.time_index,
        result_stale: store.result_stale(),
        domain_override: r.color_domain_overrides.get(&f).copied(),
    })
}

/// Tank blowdown run, coloured by temperature, the range editor open.
fn range_editor() -> H {
    let mut h = ready("tank-blowdown");
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    assert!(h.state().store.results().result.is_some());
    h.state_mut()
        .store
        .choose_color_by(Some(ChannelField::Temperature));
    h.run_steps(3);
    h.get_by_label("Colour range").click();
    h.run_steps(3);
    h
}

fn pinned(h: &H) -> Option<(f64, f64)> {
    h.state()
        .store
        .results()
        .color_domain_overrides
        .get(&ChannelField::Temperature)
        .copied()
}

fn drag_x(h: &mut H, from: egui::Pos2, dx: f32) {
    let to = from + egui::vec2(dx, 0.0);
    h.hover_at(from);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=8 {
        h.hover_at(from + (to - from) * (i as f32 / 8.0));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
}

#[test]
fn dragging_the_knobs_pins_a_range_within_the_data_range() {
    let mut h = range_editor();
    let natural = canvas_colors(&h).natural_domain;
    assert_eq!(pinned(&h), None, "auto until touched");
    assert!(
        h.query_by_label("auto").is_none(),
        "no auto link while auto"
    );
    let min = h.get_by_label("Scale minimum").rect();
    let max = h.get_by_label("Scale maximum").rect();
    let track = max.center().x - min.center().x;
    drag_x(&mut h, min.center(), track * 0.25);
    let (lo, hi) = pinned(&h).expect("the drag pinned a range");
    assert!(lo > natural.0 && lo < natural.1, "{lo} inside {natural:?}");
    let expect = natural.0 + 0.25 * (natural.1 - natural.0);
    assert!(
        (lo - expect).abs() < 0.05 * (natural.1 - natural.0),
        "{lo} vs {expect}: the knob is relative to the data range"
    );
    assert_eq!(hi, natural.1, "the other end stays");
    let max = h.get_by_label("Scale maximum").rect();
    drag_x(&mut h, max.center(), -track * 0.25);
    let (lo2, hi2) = pinned(&h).unwrap();
    assert_eq!(lo2, lo);
    assert!(hi2 < natural.1);
    assert_eq!(canvas_colors(&h).domain, (lo2, hi2), "the canvas uses it");
    h.get_by_label("auto");
}

#[test]
fn the_minimum_knob_cannot_pass_the_maximum() {
    let mut h = range_editor();
    let min = h.get_by_label("Scale minimum").rect();
    let max = h.get_by_label("Scale maximum").rect();
    drag_x(
        &mut h,
        min.center(),
        (max.center().x - min.center().x) * 1.5,
    );
    let (lo, hi) = pinned(&h).unwrap();
    assert!(lo < hi, "{lo} < {hi}");
    // parked against the maximum, at the 2 % minimum gap of moveSliderEdge
    let gap = hi - lo;
    let span = canvas_colors(&h).natural_domain;
    assert!(
        gap > 0.0 && gap <= 0.021 * (span.1 - span.0) + 1e-9,
        "{gap}"
    );
    // and the maximum cannot pass the minimum
    let max = h.get_by_label("Scale maximum").rect();
    drag_x(&mut h, max.center(), -2000.0);
    let (lo2, hi2) = pinned(&h).unwrap();
    assert!(lo2 < hi2);
}

fn type_bound(h: &mut H, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label(label).type_text(text);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

#[test]
fn typing_a_bound_pins_it_and_invalid_input_is_rejected() {
    let mut h = range_editor();
    let natural = canvas_colors(&h).natural_domain;
    type_bound(&mut h, "Temperature scale minimum (K)", "250");
    assert_eq!(pinned(&h), Some((250.0, natural.1)));
    // not a number: rejected, the field shows the range again
    type_bound(&mut h, "Temperature scale maximum (K)", "warm");
    assert_eq!(pinned(&h), Some((250.0, natural.1)));
    // a maximum below the minimum would invert the ramp: rejected
    type_bound(&mut h, "Temperature scale maximum (K)", "240");
    assert_eq!(pinned(&h), Some((250.0, natural.1)));
    // equal ends would collapse it: rejected
    type_bound(&mut h, "Temperature scale maximum (K)", "250");
    assert_eq!(pinned(&h), Some((250.0, natural.1)));
    // beyond the data range is allowed when typed (the knob parks at the end)
    type_bound(&mut h, "Temperature scale maximum (K)", "350");
    assert_eq!(pinned(&h), Some((250.0, 350.0)));
    assert_eq!(canvas_colors(&h).domain, (250.0, 350.0));
}

#[test]
fn typed_bounds_are_in_display_units() {
    let mut h = range_editor();
    h.state_mut()
        .store
        .set_unit_preference(openflume_app::state::units::QuantityKind::Temperature, "C");
    h.run_steps(3);
    type_bound(&mut h, "Temperature scale minimum (°C)", "-20");
    let (lo, _) = pinned(&h).expect("pinned");
    assert!((lo - 253.15).abs() < 1e-9, "stored in SI: {lo}");
}

#[test]
fn auto_resets_to_the_data_range() {
    let mut h = range_editor();
    h.state_mut()
        .store
        .set_color_domain_override(Some(ChannelField::Temperature), Some((250.0, 260.0)));
    h.run_steps(3);
    h.get_by_label("auto").click();
    h.run_steps(3);
    assert_eq!(pinned(&h), None);
    let cd = canvas_colors(&h);
    assert_eq!(cd.domain, cd.natural_domain);
    assert!(h.query_by_label("auto").is_none());
}

#[test]
fn a_pinned_range_survives_time_scrubbing_and_auto_follows_the_step() {
    let mut h = range_editor();
    let last = canvas_colors(&h);
    // auto: the range follows the displayed time step (TypeScript: the
    // natural domain is the data at that step, not the whole history)
    h.state_mut().store.set_time_index(Some(0));
    h.run_steps(3);
    let first = canvas_colors(&h);
    assert_ne!(first.natural_domain, last.natural_domain);
    assert_eq!(first.domain, first.natural_domain);
    // pinned: the same range at every step
    h.state_mut()
        .store
        .set_color_domain_override(Some(ChannelField::Temperature), Some((250.0, 280.0)));
    for i in [0, 100, 250, 400] {
        h.state_mut().store.set_time_index(Some(i));
        h.run_steps(2);
        let cd = canvas_colors(&h);
        assert_eq!(cd.domain, (250.0, 280.0), "step {i}");
        assert!(cd.domain_is_override);
    }
    // per quantity: pressure keeps its own (auto) range
    h.state_mut()
        .store
        .choose_color_by(Some(ChannelField::Pressure));
    h.run_steps(2);
    let p = canvas_colors(&h);
    assert_eq!(p.domain, p.natural_domain);
    h.state_mut()
        .store
        .choose_color_by(Some(ChannelField::Temperature));
    h.run_steps(2);
    assert_eq!(canvas_colors(&h).domain, (250.0, 280.0));
}

#[test]
fn an_element_outside_the_pinned_range_takes_the_end_colour() {
    let mut h = range_editor();
    let cd = canvas_colors(&h);
    let tank = cd.value_of(ChannelEntity::Node, "tank").expect("tank T");
    let ambient = cd
        .value_of(ChannelEntity::Node, "ambient")
        .expect("ambient T");
    // pin a range strictly between the two
    let (lo, hi) = (tank.min(ambient) + 1.0, tank.max(ambient) - 1.0);
    h.state_mut()
        .store
        .set_color_domain_override(Some(ChannelField::Temperature), Some((lo, hi)));
    h.run_steps(2);
    let cd = canvas_colors(&h);
    let (cold, hot) = ramp_end_colors(cd.ramp());
    assert_eq!(
        cd.map,
        openflume_app::state::colormap::ColorMap::Temperature,
        "temperature draws with the diverging cold → warm map"
    );
    let paint = |v: f64| color_for_value(Some(v), cd.domain, cd.ramp());
    assert_eq!(
        paint(tank.min(ambient)),
        cold,
        "below the minimum: blue end"
    );
    assert_eq!(paint(tank.max(ambient)), hot, "above the maximum: red end");
}

// ── 5. Change type on the selection bar ─────────────────────────────────

fn branch_type(h: &H, id: &str) -> String {
    h.state()
        .store
        .config()
        .branches
        .iter()
        .find(|b| b.id == id)
        .map(|b| b.component.type_name().to_string())
        .expect("branch")
}

#[test]
fn a_selected_branch_changes_type_from_the_selection_bar_in_one_undo_step() {
    use openflume_app::state::selection::Selection;
    let mut h = ready("tank-blowdown");
    let id = h.state().store.config().branches[0].id.clone();
    assert_eq!(branch_type(&h, id.as_str()), "orifice");
    // a plain selection (a click), not the context menu
    h.state_mut()
        .store
        .set_selection(Selection::Branch(id.clone()));
    h.run_steps(3);
    let bar = h.get_by_label("Change type: Orifice").rect();
    let dup = h.get_by_label("Duplicate").rect();
    assert!(bar.center().x < dup.center().x, "it leads the bar");
    h.get_by_label("Change type: Orifice").click();
    h.run_steps(3);
    // the type chip's short list, with its search and "All … components"
    assert!(h.query_by_label_contains("components…").is_some());
    let depth = h.state().store.undo_depth();
    h.get_by_label("Pipe").click();
    h.run_steps(3);
    assert_eq!(branch_type(&h, id.as_str()), "pipe");
    assert_eq!(h.state().store.undo_depth(), depth + 1, "one undo step");
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch(id.clone()),
        "still selected"
    );
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(branch_type(&h, id.as_str()), "orifice");
}

#[test]
fn change_type_is_only_offered_for_one_connection() {
    use openflume_app::state::selection::Selection;
    let mut h = ready("tank-blowdown");
    let node = h.state().store.config().nodes[0].id.clone();
    h.state_mut().store.set_selection(Selection::Node(node));
    h.run_steps(3);
    h.get_by_label("Duplicate");
    assert!(h.query_by_label_contains("Change type").is_none());
}

// ── 6. Duplicate vs Repeat as chain ─────────────────────────────────────

fn line_app() -> StudioApp {
    let cfg = decode(serde_json::json!({
        "meta": { "name": "Line", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 100, "y": 200, "pressure": 2e5, "temperature": 293, "label": "B1" },
            { "id": "n1", "type": "internal", "x": 300, "y": 200, "pressure": 101325, "temperature": 293, "volume": 0.1, "label": "n1" }
        ],
        "branches": [
            { "id": "p1", "from": "B1", "to": "n1", "label": "p1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }));
    let mut store = Store::in_memory();
    store.new_network_from(cfg);
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn select_unit(h: &mut H) {
    use openflume_app::state::selection::{MultiItem, Selection};
    // as a box selection leaves it: the nodes on the canvas, all items in
    // the selection
    h.state_mut().store.set_canvas_selection(vec!["n1".into()]);
    h.state_mut().store.set_selection(Selection::Multi(vec![
        MultiItem::Node("n1".into()),
        MultiItem::Branch("p1".into()),
    ]));
    h.run_steps(3);
}

#[test]
fn duplicate_and_repeat_as_chain_are_named_apart_on_every_surface() {
    let mut h = harness(line_app());
    h.run_steps(4);
    select_unit(&mut h);
    // the selection bar: Duplicate, and the chain repeat in its overflow
    h.get_by_label("Duplicate");
    h.get_by_label("More selection actions").click();
    h.run_steps(3);
    assert!(h.query_by_label("Repeat…").is_none(), "no bare Repeat");
    h.get_by_label("Repeat as chain…").click();
    h.run_steps(3);
    // the dialog says what it builds, and its button carries the count
    assert!(
        h.query_by_label("Repeat as chain").is_some(),
        "dialog title"
    );
    h.get_by_label("Repeat ×2");
    h.get_by_label("Link parameters to the first instance");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.query_by_label("Repeat ×2").is_none());
}

#[test]
fn the_context_menu_offers_both_actions_and_duplicate_is_one_code_path() {
    let mut h = harness(line_app());
    h.run_steps(4);
    let nodes = |h: &H| h.state().store.config().nodes.len();
    let n0 = nodes(&h);
    // Ctrl/Cmd+D duplicates the selection once
    select_unit(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    h.run_steps(3);
    assert_eq!(nodes(&h), n0 + 1);
    h.state_mut().store.undo();
    h.run_steps(2);
    // the bar's Duplicate: the same one copy
    select_unit(&mut h);
    h.get_by_label("Duplicate").click();
    h.run_steps(3);
    assert_eq!(nodes(&h), n0 + 1);
    h.state_mut().store.undo();
    h.run_steps(2);
    // the right-click menu: Duplicate and the chain repeat
    let at = {
        let st = h.state_mut().canvas_for_tests();
        let rect = st.rect;
        st.view_for(None)
            .to_screen(rect.min, egui::pos2(300.0 + 10.0, 200.0 + 10.0))
    };
    h.hover_at(at);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    h.get_by_label("Repeat as chain…");
    h.get_by_label("Create subnetwork");
    let dups = h.query_all_by_label("Duplicate").count();
    assert!(dups >= 1, "Duplicate in the context menu");
    h.get_all_by_label("Duplicate").last().unwrap().click();
    h.run_steps(3);
    assert_eq!(nodes(&h), n0 + 1, "one copy, whichever surface");
}

/// The 3D controls reach every side of the model in one click, Bottom (the
/// −Z side, looking up) included, and a drag up from the default view goes
/// under the horizon.  From below the ground grid still draws, the same
/// pieces as from above mirrored, not flipped or dropped.
#[test]
fn the_3d_view_shows_every_side_including_minus_z() {
    use openflume_app::state::projection3d::{VIEW_PRESET_ORDER, ViewPreset, view_direction};
    let mut h = harness(app_for("spacecraft-radiator-panel-ammonia-loop-heat-pipe"));
    h.state_mut().store.set_canvas_view(CanvasView::Physical);
    h.run_steps(3);
    for preset in VIEW_PRESET_ORDER {
        h.get_by_label(preset.label()).click();
        h.run_steps(2);
        assert_eq!(h.state().store.view.camera3d, preset.camera(), "{preset:?}");
    }
    h.get_by_label("Bottom").click();
    h.run_steps(2);
    assert!(view_direction(h.state().store.view.camera3d).z > 0.99);
    let below = h
        .state_mut()
        .canvas_for_tests()
        .ground_grid_pieces()
        .to_vec();
    h.get_by_label("Top").click();
    h.run_steps(2);
    let above = h
        .state_mut()
        .canvas_for_tests()
        .ground_grid_pieces()
        .to_vec();
    assert!(!below.is_empty(), "the ground grid draws from below");
    assert_eq!(below.len(), above.len());
    assert!(below.iter().all(|p| p.alpha > 0.0 && p.alpha <= 1.0));

    // A primary drag upwards from the default view orbits under the model.
    h.get_by_label(ViewPreset::Iso.label()).click();
    h.run_steps(2);
    // Clear of the 3D controls, which sit above the view cluster.
    let cluster = h.state_mut().canvas_for_tests().cluster_rect;
    let start = cluster.right_top() + egui::vec2(300.0, -200.0);
    h.hover_at(start);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=30 {
        h.hover_at(start - egui::vec2(0.0, 10.0 * i as f32));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: start - egui::vec2(0.0, 300.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(2);
    let c = h.state().store.view.camera3d;
    assert!(c.pitch < -45.0, "dragged under the horizon: {c:?}");
    assert!(view_direction(c).z > 0.0, "looking up at the −Z side");
}
