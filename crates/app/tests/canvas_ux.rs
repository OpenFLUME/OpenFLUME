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
        .build_eframe(|_cc| app)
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
    h.event(egui::Event::ModifiersChanged(modifiers));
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
    h.run_steps(4);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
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
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    click_at(&mut h, n1);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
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
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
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
    h.event(egui::Event::ModifiersChanged(Modifiers::COMMAND));
    h.event(egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 40.0),
        modifiers: Modifiers::COMMAND,
    });
    h.run_steps(30);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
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
    assert!(h.query_by_label("Component type").is_some());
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
    for label in ["Valve", "Check valve", "Relief valve"] {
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

// ── phase 6: connection gestures, the type chip, shortcuts ─────────────

/// The screen position of a node's right-hand port.
fn right_port(h: &mut H, id: &str) -> Pos2 {
    let c = node_screen(h, id);
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    let size = {
        let cfg = h.state().store.config();
        cfg.nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| openflume_app::state::canvas_geometry::fluid_node_size(n.node_type))
            .unwrap_or(openflume_app::state::canvas_geometry::SOLID_NODE_SIZE)
    };
    c + vec2(size as f32 * zoom / 2.0 + 9.0, 0.0)
}

fn branch_between(h: &H, from: &str, to: &str) -> Option<openflume_core::schema::Branch> {
    h.state()
        .store
        .config()
        .branches
        .iter()
        .find(|b| b.from == from && b.to == to)
        .cloned()
}

#[test]
fn a_port_dragged_to_another_node_joins_them_with_a_pipe() {
    let mut h = ready(app_with(line()));
    let depth = h.state().store.undo_depth();
    let from = right_port(&mut h, "N1");
    let to = node_screen(&mut h, "B2");
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    let b = branch_between(&h, "N1", "B2").expect("a branch N1 → B2");
    assert_eq!(b.component.type_name(), "pipe", "Pipe the first time");
    assert_eq!(h.state().store.config().nodes.len(), 3, "no new node");
    assert!(h.query_by_label("Connect with").is_none(), "no chooser");
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch(b.id.clone())
    );
    assert!(
        h.query_by_label("Change type: Pipe").is_some(),
        "the new branch carries the type chip"
    );
    assert_eq!(h.state().store.undo_depth(), depth + 1, "one undo step");
    h.state_mut().store.undo();
    assert!(branch_between(&h, "N1", "B2").is_none());
}

#[test]
fn a_near_miss_drop_joins_the_node_instead_of_creating_one() {
    let mut h = ready(app_with(line()));
    let from = right_port(&mut h, "N1");
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    // just outside B2's outline, inside the 24 px snap radius
    let to = node_screen(&mut h, "B2") + vec2(0.0, -(20.0 * zoom / 2.0 + 14.0));
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    assert!(branch_between(&h, "N1", "B2").is_some());
    assert_eq!(h.state().store.config().nodes.len(), 3);
}

#[test]
fn a_port_dragged_into_empty_space_adds_a_node_and_a_branch_in_one_step() {
    let mut h = ready(app_with(line()));
    let depth = h.state().store.undo_depth();
    let from = right_port(&mut h, "B1");
    let to = node_screen(&mut h, "B1") + vec2(0.0, 160.0);
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    let cfg = h.state().store.config().clone();
    assert_eq!(cfg.nodes.len(), 4, "a new node");
    let new = cfg.nodes.last().unwrap();
    assert_eq!(new.node_type, openflume_core::schema::NodeKind::Internal);
    let w = screen_to_world(&mut h, to);
    let c = pos2(new.x as f32 + 11.0, new.y as f32 + 11.0);
    assert!((c - w).length() < 25.0, "the node lands at the drop point");
    let b = branch_between(&h, "B1", new.id.as_str()).expect("joined to the new node");
    assert_eq!(b.component.type_name(), "pipe");
    assert_eq!(
        h.state().store.undo_depth(),
        depth + 1,
        "node + branch: one step"
    );
    h.state_mut().store.undo();
    assert_eq!(h.state().store.config().nodes.len(), 3);
    assert_eq!(h.state().store.config().branches.len(), 1);
    h.state_mut().store.redo();
    assert_eq!(h.state().store.config().nodes.len(), 4);
    assert_eq!(h.state().store.config().branches.len(), 2);
}

#[test]
fn a_short_port_drag_or_escape_creates_nothing() {
    let mut h = ready(app_with(line()));
    let depth = h.state().store.undo_depth();
    let from = right_port(&mut h, "B2");
    drag(
        &mut h,
        from,
        from + vec2(4.0, 0.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    assert_eq!(h.state().store.undo_depth(), depth, "a click on a port");
    // Escape mid-drag cancels
    h.hover_at(from);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=6 {
        h.hover_at(from + vec2(20.0 * i as f32, 30.0));
        h.step();
    }
    h.key_press(Key::Escape);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from + vec2(120.0, 30.0),
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(2);
    assert_eq!(
        h.state().store.undo_depth(),
        depth,
        "Escape cancelled the drag"
    );
    assert_eq!(h.state().store.config().nodes.len(), 3);
}

#[test]
fn an_illegal_drop_explains_itself() {
    let mut cfg = line();
    cfg.solid_nodes = Some(vec![openflume_app::state::store::blank_solid_node(
        "S1",
        openflume_core::schema::SolidKind::Solid,
        300.0,
        400.0,
    )]);
    let mut h = ready(app_with(cfg));
    // a solid node and a boundary can only be joined by convection: allowed
    let from = right_port(&mut h, "B2");
    let to = node_screen(&mut h, "S1");
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    let c = h
        .state()
        .store
        .config()
        .conductors
        .clone()
        .unwrap_or_default();
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].spec.kind(), "convection");
    assert!(h.query_by_label("Change type: Convection").is_some());
}

fn pick_in_chip(h: &mut H, label: &str) {
    // the list entry is the rightmost / lowest match (Parts and the inspector
    // may show the same word)
    let at = h
        .query_all_by_label(label)
        .map(|n| n.rect())
        .filter(|r| r.top() > 0.0)
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap_or_else(|| panic!("no {label} in the type list"))
        .center();
    click_at(h, at);
}

#[test]
fn the_type_chip_changes_the_type_in_place_and_is_remembered() {
    let mut h = ready(app_with(line()));
    let from = right_port(&mut h, "N1");
    let to = node_screen(&mut h, "B2");
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    let id = branch_between(&h, "N1", "B2").unwrap().id;
    let depth = h.state().store.undo_depth();
    h.get_by_label("Change type: Pipe").click();
    h.run_steps(3);
    for common in ["Pipe", "Orifice", "Pump", "Check valve"] {
        assert!(
            h.query_all_by_label(common).next().is_some(),
            "{common} listed"
        );
    }
    assert!(h.query_by_label_contains(" components…").is_some());
    pick_in_chip(&mut h, "Valve");
    let b = branch_between(&h, "N1", "B2").expect("endpoints intact");
    assert_eq!(b.id, id, "the same branch");
    assert_eq!(b.component.type_name(), "valve");
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    assert_eq!(h.state().store.last_component(), "valve");
    assert!(h.query_by_label("Change type: Valve").is_some());
    // the next port drag makes a valve
    let from = right_port(&mut h, "N1");
    let to = node_screen(&mut h, "N1") + vec2(0.0, 160.0);
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    let new = h.state().store.config().nodes.last().unwrap().id.clone();
    assert_eq!(
        branch_between(&h, "N1", new.as_str())
            .unwrap()
            .component
            .type_name(),
        "valve",
        "the last-used type"
    );
    // the choice is persisted with the preferences
    let prefs = openflume_app::state::persistence::Prefs::load(h.state().store.storage());
    assert_eq!(prefs.last_component.as_deref(), Some("valve"));
    // undo the retype: back to a pipe, same endpoints
    h.state_mut().store.undo();
    h.state_mut().store.undo();
    assert_eq!(
        branch_between(&h, "N1", "B2")
            .unwrap()
            .component
            .type_name(),
        "pipe"
    );
}

#[test]
fn the_type_chip_searches_every_type_and_fades_when_the_user_moves_on() {
    let mut h = ready(app_with(line()));
    let from = right_port(&mut h, "N1");
    let to = node_screen(&mut h, "B2");
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    h.get_by_label("Change type: Pipe").click();
    h.run_steps(3);
    assert!(h.ctx.egui_wants_keyboard_input(), "the search has focus");
    h.event(egui::Event::Text("venturi".into()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(
        branch_between(&h, "N1", "B2")
            .unwrap()
            .component
            .type_name(),
        "cavitatingVenturi"
    );
    // selecting something else fades the chip out
    let spot = empty_spot(&mut h);
    click_at(&mut h, spot);
    h.run_steps(30);
    assert!(h.query_by_label_contains("Change type").is_none());
    assert!(h.state_mut().canvas_for_tests().type_chip.is_none());
    let frames = idle_frames(&mut h).expect("idle after the fade");
    assert!(frames <= 10, "{frames}");
    // the context menu brings it back
    let b1 = node_screen(&mut h, "N1");
    let b2 = node_screen(&mut h, "B2");
    let mid = b1 + (b2 - b1) * 0.5 + vec2(0.0, 1.0);
    h.hover_at(mid);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: mid,
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerButton {
        pos: mid,
        button: PointerButton::Secondary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    h.get_by_label("Change type…").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Change type:").is_some());
    assert!(
        h.query_all_by_label("Orifice").next().is_some(),
        "the list is open"
    );
}

#[test]
fn dropping_a_flow_part_on_a_branch_retypes_it() {
    let mut h = parts_open(app_with(line()));
    let from = part(&h, "Orifice");
    let b1 = node_screen(&mut h, "B1");
    let n1 = node_screen(&mut h, "N1");
    let depth = h.state().store.undo_depth();
    drag(
        &mut h,
        from,
        b1 + (n1 - b1) * 0.5 + vec2(0.0, 1.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    h.run_steps(2);
    assert_eq!(
        branch_between(&h, "B1", "N1")
            .unwrap()
            .component
            .type_name(),
        "orifice"
    );
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    h.state_mut().store.undo();
    assert_eq!(
        branch_between(&h, "B1", "N1")
            .unwrap()
            .component
            .type_name(),
        "pipe"
    );
}

#[test]
fn bare_key_shortcuts_place_and_arm_on_the_canvas() {
    let mut h = ready(app_with(line()));
    let spot = empty_spot(&mut h);
    h.hover_at(spot);
    h.run_steps(2);
    let nodes = h.state().store.config().nodes.len();
    h.key_press(Key::B);
    h.run_steps(2);
    let cfg = h.state().store.config().clone();
    assert_eq!(cfg.nodes.len(), nodes + 1, "B places a boundary");
    let n = cfg.nodes.last().unwrap();
    assert_eq!(n.node_type, openflume_core::schema::NodeKind::Boundary);
    let w = screen_to_world(&mut h, spot);
    assert!(
        (pos2(n.x as f32 + 10.0, n.y as f32 + 10.0) - w).length() < 25.0,
        "at the pointer"
    );
    h.state_mut().store.undo();
    assert_eq!(h.state().store.config().nodes.len(), nodes, "one undo step");
    h.key_press(Key::V);
    h.run_steps(2);
    assert_eq!(h.state().store.view.branch_tool.as_deref(), Some("valve"));
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(
        h.state().store.view.branch_tool.is_none(),
        "Escape releases"
    );
    // `/` opens the Parts panel with its search focused
    h.key_press(Key::Slash);
    h.run_steps(3);
    assert_eq!(h.state().left_tab(), Some(LeftTab::Parts));
    assert!(
        h.ctx.egui_wants_keyboard_input(),
        "the parts search has focus"
    );
    // F refits after a pan
    h.key_press(Key::Escape);
    h.run_steps(2);
    let fitted = pan(&mut h);
    h.hover_at(spot);
    h.event(egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -80.0),
        modifiers: Modifiers::NONE,
    });
    h.run_steps(30);
    assert!((pan(&mut h) - fitted).length() > 10.0);
    h.key_press(Key::F);
    h.run_steps(3);
    assert!((pan(&mut h) - fitted).length() < 1.0, "F fits again");
    // Ctrl/Cmd+Enter runs
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(4);
    assert!(
        h.state().store.results().result.is_some(),
        "Ctrl/Cmd+Enter ran"
    );
}

#[test]
fn shortcuts_do_not_fire_while_typing() {
    let mut h = ready(app_with(line()));
    let spot = empty_spot(&mut h);
    h.hover_at(spot);
    h.run_steps(2);
    h.ctx
        .memory_mut(|m| m.request_focus(egui::Id::unique("network-name")));
    h.run_steps(2);
    assert!(h.ctx.egui_wants_keyboard_input());
    let before = h.state().store.config().clone();
    for key in [
        Key::B,
        Key::N,
        Key::S,
        Key::A,
        Key::T,
        Key::P,
        Key::V,
        Key::O,
        Key::F,
        Key::Slash,
    ] {
        h.key_press(key);
        h.run_steps(1);
    }
    h.run_steps(2);
    let after = h.state().store.config();
    assert_eq!(after.nodes.len(), before.nodes.len(), "nothing placed");
    assert_eq!(after.notes, before.notes);
    assert!(h.state().store.view.branch_tool.is_none(), "nothing armed");
    assert_eq!(
        h.state().left_tab(),
        Some(LeftTab::Outline),
        "no jump to Parts"
    );
    // the parts search is a field too
    h.state_mut().set_left_tab(LeftTab::Parts);
    h.run_steps(2);
    h.get_by_label("Search parts (/)").click();
    h.run_steps(2);
    h.key_press(Key::B);
    h.run_steps(2);
    assert_eq!(h.state().store.config().nodes.len(), before.nodes.len());
}

#[test]
fn every_new_gesture_is_one_undo_step() {
    let mut h = parts_open(app_with(line()));
    let mut steps = vec![h.state().store.undo_depth()];
    let mut expect_step = |h: &mut H, what: &str| {
        let d = h.state().store.undo_depth();
        assert_eq!(d, steps.last().unwrap() + 1, "{what}: one step");
        steps.push(d);
    };
    // drag-place, click-place, key-place
    let target = empty_spot(&mut h);
    let from = part(&h, "Boundary");
    drag(
        &mut h,
        from,
        target,
        PointerButton::Primary,
        Modifiers::NONE,
    );
    expect_step(&mut h, "drag a part in");
    click_part(&mut h, "Text note");
    click_at(&mut h, target + vec2(-200.0, 60.0));
    expect_step(&mut h, "click a part, click the canvas");
    // the empty note's editor has focus: a click elsewhere leaves it
    click_at(&mut h, target + vec2(150.0, -40.0));
    h.run_steps(2);
    assert!(!h.ctx.egui_wants_keyboard_input());
    h.key_press(Key::N);
    h.run_steps(2);
    expect_step(&mut h, "N at the pointer");
    // connect, extend, retype
    let from = right_port(&mut h, "N1");
    let to = node_screen(&mut h, "B2");
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    expect_step(&mut h, "port to node");
    let from = right_port(&mut h, "B1");
    let to = node_screen(&mut h, "B1") + vec2(0.0, 160.0);
    drag(&mut h, from, to, PointerButton::Primary, Modifiers::NONE);
    expect_step(&mut h, "port into space");
    let chip = h
        .query_all_by_label_contains("Change type:")
        .next()
        .expect("chip")
        .rect()
        .center();
    click_at(&mut h, chip);
    h.run_steps(2);
    pick_in_chip(&mut h, "Orifice");
    expect_step(&mut h, "type chip");
    // and back, one step at a time
    let n = steps.len() - 1;
    for _ in 0..n {
        h.state_mut().store.undo();
    }
    let cfg = h.state().store.config();
    assert_eq!(cfg.nodes.len(), 3);
    assert_eq!(cfg.branches.len(), 1);
    assert!(cfg.notes.as_ref().is_none_or(|n| n.is_empty()));
    for _ in 0..n {
        h.state_mut().store.redo();
    }
    assert_eq!(h.state().store.undo_depth(), *steps.last().unwrap());
}

// ── phase 7: the start card, the canvas header, the next-step pill ─────

/// Let the live validation debounce (300 ms wall clock) expire.
fn validated(h: &mut H) {
    std::thread::sleep(std::time::Duration::from_millis(400));
    h.run_steps(3);
}

#[test]
fn an_empty_canvas_offers_examples_templates_and_three_steps() {
    let mut h = ready(empty_app());
    assert!(h.query_by_label_contains("Open an example").is_some());
    assert!(h.query_by_label_contains("Start from a template").is_some());
    assert!(
        h.query_by_label_contains("Drag a Boundary from Parts")
            .is_some()
    );
    h.get_by_label_contains("Open an example").click();
    h.run_steps(3);
    h.get_by_label("Sanity: orifice hand-calc").click();
    h.run_steps(4);
    assert!(
        !h.state().store.config().nodes.is_empty(),
        "the example loaded"
    );
    assert!(
        h.query_by_label_contains("Open an example").is_none(),
        "the card is gone once the canvas has elements"
    );
    // a template
    let mut h = ready(empty_app());
    h.get_by_label_contains("Start from a template").click();
    h.run_steps(3);
    let first = openflume_app::state::problem_templates::problem_templates()[0]
        .label
        .clone();
    h.get_by_label(&first).click();
    h.run_steps(4);
    assert!(
        !h.state().store.config().nodes.is_empty(),
        "the template loaded"
    );
}

#[test]
fn placing_the_first_part_removes_the_start_card() {
    let mut h = parts_open(empty_app());
    h.key_press(Key::B);
    h.run_steps(3);
    assert_eq!(h.state().store.config().nodes.len(), 1);
    assert!(h.query_by_label_contains("Open an example").is_none());
}

#[test]
fn the_status_pill_says_what_is_missing_then_ready() {
    let mut h = ready(empty_app());
    validated(&mut h);
    assert!(h.query_by_label("Add a part to start").is_some());
    // one boundary: nothing to connect yet
    h.key_press(Key::B);
    h.run_steps(2);
    validated(&mut h);
    assert!(
        h.query_by_label("Connect the nodes: drag from a port")
            .is_some(),
        "incomplete model"
    );
    // a boundary without pressure is named, and a click selects it
    let mut c = line();
    c.nodes[0].pressure = None;
    let mut h = ready(app_with(c));
    validated(&mut h);
    h.get_by_label("Set the pressure and temperature of B1")
        .click();
    h.run_steps(2);
    assert_eq!(h.state().store.selection(), &Selection::Node("B1".into()));
    // a complete model is ready, and the pill runs it
    let mut h = ready(app_with(cfg("Ready")));
    validated(&mut h);
    h.get_by_label("Ready — Run").click();
    h.run_steps(4);
    assert!(
        h.state().store.results().result.is_some(),
        "the pill ran the model"
    );
}

#[test]
fn the_fluid_and_mode_chips_edit_the_model_in_one_step() {
    let mut h = ready(app_with(line()));
    let depth = h.state().store.undo_depth();
    h.get_by_label("Fluid: Water").click();
    h.run_steps(3);
    h.get_by_label("Air (ideal gas)").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.config().fluid.model,
        openflume_core::schema::FluidModelKind::IdealGas
    );
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    assert!(h.query_by_label("Fluid: Air").is_some());
    h.get_by_label("Mode: Steady").click();
    h.run_steps(3);
    h.get_by_label("Transient").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.config().settings.mode,
        openflume_core::schema::SolveMode::Transient
    );
    assert_eq!(h.state().store.undo_depth(), depth + 2);
    h.state_mut().store.undo();
    h.state_mut().store.undo();
    assert_eq!(
        h.state().store.config().fluid.model,
        openflume_core::schema::FluidModelKind::Incompressible
    );
    assert_eq!(
        h.state().store.config().settings.mode,
        openflume_core::schema::SolveMode::Steady
    );
}

#[test]
fn the_header_fits_at_the_minimum_window_size() {
    for selected in [false, true] {
        let mut h = harness_sized(app_with(line()), 760.0, 520.0);
        h.run_steps(4);
        if selected {
            h.state_mut()
                .store
                .set_selection(Selection::Node("N1".into()));
            h.run_steps(4);
        }
        validated(&mut h);
        let canvas = h.state_mut().canvas_for_tests().rect;
        let tabs: Vec<Rect> = ["Model", "Setup", "Sweep"]
            .iter()
            .map(|l| rect_of(&h, l))
            .collect();
        let header: Vec<Rect> = ["Fluid: Water", "Mode: Steady", "Ready — Run"]
            .iter()
            .map(|l| rect_of(&h, l))
            .collect();
        for r in &header {
            assert!(
                r.bottom() <= canvas.top() + 1.0,
                "{r:?} above the canvas {canvas:?}"
            );
            assert!(r.left() >= canvas.left() - 1.0);
            for t in &tabs {
                assert!(!r.intersects(*t), "header {r:?} overlaps tab {t:?}");
            }
        }
        for (i, a) in header.iter().enumerate() {
            for b in &header[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} overlaps {b:?}");
            }
        }
    }
}

/// Branch and conductor ids are separate namespaces: the type chip of
/// branch "x" is not the selected conductor "x"'s, so it fades away.
#[test]
fn a_branch_type_chip_does_not_follow_a_conductor_with_the_same_id() {
    let mut store = Store::in_memory();
    store.new_network_from(decode(json!({
        "meta": { "name": "Shared", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "internal", "x": 100, "y": 100, "volume": 0.01 },
            { "id": "B", "type": "internal", "x": 400, "y": 100, "volume": 0.01 }
        ],
        "branches": [ { "id": "x", "from": "A", "to": "B",
            "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } } ],
        "solidNodes": [ { "id": "S", "type": "solid", "x": 250, "y": 300, "temperature": 300, "mass": 1, "cp": 500 } ],
        "conductors": [ { "id": "x", "from": "A", "to": "S",
            "type": { "kind": "convection", "h": 100, "area": 0.01 } } ]
    })));
    let mut h = ready(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        store,
    ));
    h.state_mut()
        .store
        .set_selection(Selection::Conductor("x".into()));
    h.state_mut().canvas_for_tests().type_chip =
        Some(openflume_app::ui::canvas::TypeChip::new("x", false, false));
    h.run_steps(40);
    assert_eq!(h.state_mut().canvas_for_tests().type_chip, None);

    // The conductor's own chip stays while it is selected.
    h.state_mut().canvas_for_tests().type_chip =
        Some(openflume_app::ui::canvas::TypeChip::new("x", true, false));
    h.run_steps(40);
    assert!(h.state_mut().canvas_for_tests().type_chip.is_some());
}
