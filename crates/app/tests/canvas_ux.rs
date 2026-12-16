//! The modeless canvas, the Parts panel, connection gestures, shortcuts and
//! the canvas header, driven through `egui_kittest` frame by frame (the
//! redesign's phases 5–7).
mod common;

use common::*;
use egui::{Key, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::selection::{MultiItem, Selection};
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::app::LeftTab;
use serde_json::json;

type H = Harness<'static, StudioApp>;

fn harness_sized(app: StudioApp, w: f32, h: f32) -> H {
    Harness::builder()
        .with_size(egui::vec2(w, h))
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

fn harness(app: StudioApp) -> H {
    harness_sized(app, 1360.0, 860.0)
}

/// Three fluid nodes in a row (B1 → N1 piped, B2 loose), far enough apart to
/// box two of them.
fn line() -> openflume_core::schema::NetworkConfig {
    decode(json!({
        "meta": { "name": "Line", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 100, "y": 200, "pressure": 2e5, "temperature": 293, "label": "B1" },
            { "id": "N1", "type": "internal", "x": 300, "y": 200, "pressure": 101325, "temperature": 293, "volume": 0.1, "label": "N1" },
            { "id": "B2", "type": "boundary", "x": 500, "y": 200, "pressure": 1e5, "temperature": 293, "label": "B2" }
        ],
        "branches": [
            { "id": "P1", "from": "B1", "to": "N1", "label": "P1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }))
}

fn app_with(config: openflume_core::schema::NetworkConfig) -> StudioApp {
    let mut store = Store::in_memory();
    store.new_network_from(config);
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn empty_app() -> StudioApp {
    let mut store = Store::in_memory();
    store.new_network();
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn ready(app: StudioApp) -> H {
    let mut h = harness(app);
    h.run_steps(4);
    h
}

/// The screen centre of a node (from the canvas camera).
fn node_screen(h: &mut H, id: &str) -> Pos2 {
    let cfg = h.state().store.config().clone();
    let (x, y, size) = if let Some(n) = cfg.nodes.iter().find(|n| n.id == id) {
        let size = openflume_app::state::canvas_geometry::fluid_node_size(n.node_type);
        (n.x, n.y, size)
    } else {
        let n = cfg
            .solid_nodes
            .iter()
            .flatten()
            .find(|n| n.id == id)
            .expect("node exists");
        (
            n.x,
            n.y,
            openflume_app::state::canvas_geometry::SOLID_NODE_SIZE,
        )
    };
    world_to_screen(h, pos2((x + size / 2.0) as f32, (y + size / 2.0) as f32))
}

fn world_to_screen(h: &mut H, world: Pos2) -> Pos2 {
    let st = h.state_mut().canvas_for_tests();
    let rect = st.rect;
    st.view_for(None).to_screen(rect.min, world)
}

fn screen_to_world(h: &mut H, screen: Pos2) -> Pos2 {
    let st = h.state_mut().canvas_for_tests();
    let rect = st.rect;
    st.view_for(None).to_world(rect.min, screen)
}

fn pan(h: &mut H) -> egui::Vec2 {
    h.state_mut().canvas_for_tests().view_for(None).pan
}

/// A pointer drag from `a` to `b` with `button`, moving in steps (as a real
/// pointer does), with `modifiers` held throughout.
fn drag(h: &mut H, a: Pos2, b: Pos2, button: PointerButton, modifiers: Modifiers) {
    h.input_mut().modifiers = modifiers;
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: a,
        button,
        pressed: true,
        modifiers,
    });
    h.step();
    for i in 1..=8 {
        let t = i as f32 / 8.0;
        h.hover_at(a + (b - a) * t);
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: b,
        button,
        pressed: false,
        modifiers,
    });
    h.step();
    h.step();
    h.input_mut().modifiers = Modifiers::NONE;
}

fn click_at(h: &mut H, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    h.event(egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.step();
}

/// An empty spot of the canvas (above the pipe, clear of the inspector).
fn empty_spot(h: &mut H) -> Pos2 {
    let b1 = node_screen(h, "B1");
    let n1 = node_screen(h, "N1");
    b1 + (n1 - b1) * 0.5 + vec2(0.0, -140.0)
}

/// The Parts panel row labelled `label` (the leftmost match: the inspector
/// may show the same word).
fn part(h: &H, label: &str) -> Pos2 {
    h.query_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no part {label}"))
        .center()
}

fn click_part(h: &mut H, label: &str) {
    let at = part(h, label);
    click_at(h, at);
}

fn idle_frames(h: &mut H) -> Result<u64, String> {
    std::thread::sleep(std::time::Duration::from_millis(400));
    h.try_run().map_err(|e| format!("{e:?}"))
}

// ── phase 5: a canvas without modes ────────────────────────────────────

#[test]
fn there_are_no_pan_select_or_inspect_modes() {
    let h = ready(app_with(line()));
    for label in ["Pan", "Select", "Inspect", "CANVAS TOOLS"] {
        assert!(h.query_by_label(label).is_none(), "{label} is gone");
    }
}

#[test]
fn a_plain_drag_on_empty_canvas_draws_a_selection_box() {
    let mut h = ready(app_with(line()));
    let b1 = node_screen(&mut h, "B1");
    let n1 = node_screen(&mut h, "N1");
    let before = pan(&mut h);
    let depth = h.state().store.undo_depth();
    drag(
        &mut h,
        b1 + vec2(-40.0, -40.0),
        n1 + vec2(40.0, 40.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    assert_eq!(pan(&mut h), before, "a plain drag does not pan");
    match h.state().store.selection() {
        Selection::Multi(items) => {
            assert_eq!(items.len(), 2);
            assert!(items.contains(&MultiItem::Node("B1".into())));
            assert!(items.contains(&MultiItem::Node("N1".into())));
        }
        other => panic!("box selected {other:?}"),
    }
    assert_eq!(
        h.state().store.undo_depth(),
        depth,
        "selecting is not an edit"
    );
}

#[test]
fn shift_box_and_shift_click_add_to_the_selection() {
    let mut h = ready(app_with(line()));
    let b1 = node_screen(&mut h, "B1");
    let b2 = node_screen(&mut h, "B2");
    click_at(&mut h, b1);
    assert_eq!(h.state().store.selection(), &Selection::Node("B1".into()));
    drag(
        &mut h,
        b2 + vec2(-30.0, -30.0),
        b2 + vec2(30.0, 30.0),
        PointerButton::Primary,
        Modifiers::SHIFT,
    );
    let Selection::Multi(items) = h.state().store.selection().clone() else {
        panic!("Shift-box adds");
    };
    assert_eq!(items.len(), 2);
    // Shift-click toggles N1 in as well
    let n1 = node_screen(&mut h, "N1");
    h.input_mut().modifiers = Modifiers::SHIFT;
    click_at(&mut h, n1);
    h.input_mut().modifiers = Modifiers::NONE;
    let Selection::Multi(items) = h.state().store.selection().clone() else {
        panic!("still a multi-selection");
    };
    assert_eq!(items.len(), 3);
}

#[test]
fn space_drag_and_middle_drag_pan_the_canvas() {
    let mut h = ready(app_with(line()));
    let spot = empty_spot(&mut h);
    let before = pan(&mut h);
    h.key_down(Key::Space);
    h.step();
    drag(
        &mut h,
        spot,
        spot + vec2(80.0, 50.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    h.key_up(Key::Space);
    h.step();
    let after_space = pan(&mut h);
    assert!(
        (after_space - before - vec2(80.0, 50.0)).length() < 12.0,
        "Space-drag pans with the pointer: {before:?} → {after_space:?}"
    );
    assert!(h.state().store.selection().is_none(), "no box was drawn");
    drag(
        &mut h,
        spot,
        spot + vec2(-60.0, 0.0),
        PointerButton::Middle,
        Modifiers::NONE,
    );
    let after_middle = pan(&mut h);
    assert!(
        (after_middle - after_space - vec2(-60.0, 0.0)).length() < 12.0,
        "middle-drag pans: {after_space:?} → {after_middle:?}"
    );
}

#[test]
fn scrolling_pans_and_ctrl_scroll_zooms() {
    let mut h = ready(app_with(line()));
    let spot = empty_spot(&mut h);
    h.hover_at(spot);
    h.step();
    let before = pan(&mut h);
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -40.0),
        modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
    assert!(pan(&mut h).y < before.y - 10.0, "scroll pans");
    assert_eq!(
        h.state_mut().canvas_for_tests().view_for(None).zoom,
        zoom,
        "a plain scroll does not zoom"
    );
    h.input_mut().modifiers = Modifiers::COMMAND;
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 40.0),
        modifiers: Modifiers::COMMAND,
    });
    h.run_steps(30);
    h.input_mut().modifiers = Modifiers::NONE;
    assert!(
        h.state_mut().canvas_for_tests().view_for(None).zoom > zoom,
        "Ctrl/Cmd + scroll zooms in"
    );
}

#[test]
fn clicking_an_element_selects_it_and_shows_it_in_the_inspector() {
    let mut h = ready(app_with(line()));
    let n1 = node_screen(&mut h, "N1");
    click_at(&mut h, n1);
    assert_eq!(h.state().store.selection(), &Selection::Node("N1".into()));
    h.run_steps(2);
    assert!(h.query_by_label("Volume").is_some(), "the node's inspector");
    // the pipe's midpoint selects the branch
    let b1 = node_screen(&mut h, "B1");
    click_at(&mut h, b1 + (n1 - b1) * 0.5 + vec2(0.0, 1.0));
    assert_eq!(h.state().store.selection(), &Selection::Branch("P1".into()));
    h.run_steps(2);
    assert!(h.query_by_label("Component Type").is_some());
    // an empty click clears it
    let spot = empty_spot(&mut h);
    click_at(&mut h, spot);
    assert!(h.state().store.selection().is_none());
}

#[test]
fn after_a_run_the_inspector_lists_the_selection_results() {
    let mut store = Store::in_memory();
    store.load_example(
        openflume_app::state::examples::example_by_slug("three-pipe-junction")
            .unwrap()
            .load()
            .unwrap(),
    );
    let mut h = ready(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        store,
    ));
    h.get_by_label("Run").click();
    h.run_steps(4);
    let id = h.state().store.config().branches[0].id.clone();
    h.state_mut().store.set_selection(Selection::Branch(id));
    h.run_steps(3);
    assert!(
        h.query_all_by_label_contains("Results (").next().is_some(),
        "the inspector's results section replaces Inspect mode"
    );
}

// ── the Parts panel ────────────────────────────────────────────────────

fn parts_open(app: StudioApp) -> H {
    let mut app = app;
    app.set_left_tab(LeftTab::Parts);
    ready(app)
}

#[test]
fn the_parts_panel_opens_for_an_empty_model_and_the_outline_for_a_built_one() {
    let h = ready(empty_app());
    assert_eq!(h.state().left_tab(), Some(LeftTab::Parts));
    assert!(h.query_by_label("Boundary").is_some());
    let h = ready(app_with(line()));
    assert_eq!(h.state().left_tab(), Some(LeftTab::Outline));
}

#[test]
fn searching_parts_filters_the_list() {
    let mut h = parts_open(app_with(line()));
    assert!(h.query_by_label("Pipe").is_some());
    h.state_mut().canvas_for_tests().parts.query = "valve".into();
    h.run_steps(3);
    for label in ["Valve", "Check Valve", "Relief Valve"] {
        assert!(h.query_by_label(label).is_some(), "{label} matches");
    }
    for label in ["Pipe", "Boundary", "Pump", "Conduction"] {
        assert!(h.query_by_label(label).is_none(), "{label} is filtered out");
    }
    // typing into the field filters the same way
    h.state_mut().canvas_for_tests().parts.query.clear();
    h.run_steps(2);
    h.get_by_label("Search parts (/)").click();
    h.run_steps(2);
    h.event(egui::Event::Text("pump".into()));
    h.run_steps(3);
    assert!(h.query_by_label("Pump").is_some());
    assert!(h.query_by_label("Valve").is_none());
}

#[test]
fn dragging_a_part_onto_the_canvas_places_it_at_the_drop_point() {
    let mut h = parts_open(app_with(line()));
    let from = part(&h, "Boundary");
    let target = empty_spot(&mut h);
    let nodes = h.state().store.config().nodes.len();
    drag(
        &mut h,
        from,
        target,
        PointerButton::Primary,
        Modifiers::NONE,
    );
    h.run_steps(2);
    let cfg = h.state().store.config().clone();
    assert_eq!(cfg.nodes.len(), nodes + 1, "one node placed");
    let n = cfg.nodes.last().unwrap();
    assert_eq!(n.node_type, openflume_core::schema::NodeKind::Boundary);
    let w = screen_to_world(&mut h, target);
    let size = openflume_app::state::canvas_geometry::fluid_node_size(n.node_type);
    let c = pos2((n.x + size / 2.0) as f32, (n.y + size / 2.0) as f32);
    // the centre snaps to the 20 px grid
    assert!((c - w).length() < 25.0, "placed at {c:?}, dropped at {w:?}");
    // one undo step removes it
    h.state_mut().store.undo();
    assert_eq!(h.state().store.config().nodes.len(), nodes);
    h.state_mut().store.redo();
    assert_eq!(h.state().store.config().nodes.len(), nodes + 1);
}

#[test]
fn clicking_a_part_then_the_canvas_places_it_there() {
    let mut h = parts_open(app_with(line()));
    click_part(&mut h, "Volume node");
    assert!(h.state_mut().canvas_for_tests().place_armed.is_some());
    let nodes = h.state().store.config().nodes.len();
    let target = empty_spot(&mut h);
    click_at(&mut h, target);
    let cfg = h.state().store.config().clone();
    assert_eq!(cfg.nodes.len(), nodes + 1);
    assert_eq!(
        cfg.nodes.last().unwrap().node_type,
        openflume_core::schema::NodeKind::Internal
    );
    assert!(
        h.state_mut().canvas_for_tests().place_armed.is_none(),
        "one placement per click"
    );
    // a second canvas click does not place another
    click_at(&mut h, target + vec2(60.0, 60.0));
    assert_eq!(h.state().store.config().nodes.len(), nodes + 1);
    // Escape releases an armed part without placing
    click_part(&mut h, "Solid node");
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(h.state_mut().canvas_for_tests().place_armed.is_none());
    h.state_mut().store.undo();
    assert_eq!(
        h.state().store.config().nodes.len(),
        nodes,
        "undo removes it"
    );
}

#[test]
fn clicking_a_flow_part_arms_it_for_click_click_connecting() {
    let mut h = parts_open(app_with(line()));
    click_part(&mut h, "Valve");
    assert_eq!(h.state().store.view.branch_tool.as_deref(), Some("valve"));
    let n1 = node_screen(&mut h, "N1");
    let b2 = node_screen(&mut h, "B2");
    click_at(&mut h, n1);
    click_at(&mut h, b2);
    let b = h.state().store.config().branches.last().unwrap().clone();
    assert_eq!((b.from.as_str(), b.to.as_str()), ("N1", "B2"));
    assert_eq!(b.component.type_name(), "valve");
    // a second click on the armed part releases it
    click_part(&mut h, "Valve");
    assert!(h.state().store.view.branch_tool.is_none());
}

// ── layout ─────────────────────────────────────────────────────────────

fn rect_of(h: &H, label: &str) -> Rect {
    h.get_by_label(label).rect()
}

#[test]
fn at_the_minimum_window_size_nothing_overlaps() {
    for selected in [false, true] {
        let mut app = app_with(line());
        app.set_left_tab(LeftTab::Parts);
        let mut h = harness_sized(app, 760.0, 520.0);
        h.run_steps(4);
        if selected {
            h.state_mut()
                .store
                .set_selection(Selection::Node("N1".into()));
            h.run_steps(4);
        }
        let tabs: Vec<Rect> = ["Model", "Setup", "Sweep"]
            .iter()
            .map(|l| rect_of(&h, l))
            .collect();
        let parts: Vec<Rect> = ["Parts", "Outline", "Search parts (/)", "Boundary", "Pipe"]
            .iter()
            .map(|l| rect_of(&h, l))
            .collect();
        let canvas = h.state_mut().canvas_for_tests().rect;
        let cluster = h.state_mut().canvas_for_tests().cluster_rect;
        let tools: Vec<Rect> = ["Fit to view", "Labels", "Global map", "More canvas tools"]
            .iter()
            .map(|l| rect_of(&h, l))
            .collect();
        for p in &parts {
            for t in tabs.iter().chain(&tools) {
                assert!(
                    !p.intersects(*t),
                    "parts {p:?} overlaps {t:?} (selected {selected})"
                );
            }
            assert!(
                p.right() <= canvas.left() + 1.0,
                "the dock is left of the canvas"
            );
        }
        for t in &tools {
            for tab in &tabs {
                assert!(!t.intersects(*tab));
            }
        }
        assert!(
            canvas.contains_rect(cluster),
            "the view cluster {cluster:?} sits inside the canvas {canvas:?}"
        );
        assert!(
            tabs.iter().all(|t| t.bottom() <= canvas.top() + 1.0),
            "the tab strip sits above the canvas"
        );
        let run = rect_of(&h, "Run");
        for t in &tabs {
            assert!(!run.intersects(*t), "toolbar and tab strip");
        }
    }
}

// ── idle ───────────────────────────────────────────────────────────────

#[test]
fn the_canvas_does_not_repaint_while_idle() {
    for app in [empty_app(), app_with(line())] {
        let mut app = app;
        app.set_left_tab(LeftTab::Parts);
        let mut h = harness(app);
        h.run_steps(4);
        let spot = pos2(900.0, 500.0);
        h.hover_at(spot);
        h.run_steps(3);
        let frames = idle_frames(&mut h).expect("the canvas goes idle");
        assert!(frames <= 10, "{frames} frames");
    }
}
