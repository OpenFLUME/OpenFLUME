//! Regressions of the UX polish pass on the redesigned editor, driven through
//! `egui_kittest`.
mod common;

use common::*;
use egui::{Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::canvas::{LabelOwner, PlacedLabel};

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

fn app_for(slug: &str) -> StudioApp {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn empty_app() -> StudioApp {
    let mut store = Store::in_memory();
    store.new_network();
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

/// `slug` solved, at `w × h`, the canvas at its fitted zoom.
fn solved(slug: &str, w: f32, h: f32) -> H {
    let mut app = app_for(slug);
    app.set_run_for_tests(true);
    let mut h = harness_sized(app, w, h);
    h.run_steps(6);
    assert!(h.state().store.results().result.is_some(), "{slug} solved");
    h
}

/// The scene's node order: fluid nodes, then solid nodes (no subnetworks).
fn scene_node_ids(h: &H) -> Vec<String> {
    let c = h.state().store.config();
    c.nodes
        .iter()
        .map(|n| n.id.to_string())
        .chain(c.solid_nodes.iter().flatten().map(|n| n.id.to_string()))
        .collect()
}

fn node_screen(h: &mut H, id: &str) -> Pos2 {
    let cfg = h.state().store.config().clone();
    let (x, y, size) = match cfg.nodes.iter().find(|n| n.id == id) {
        Some(n) => (
            n.x,
            n.y,
            openflume_app::state::canvas_geometry::fluid_node_size(n.node_type),
        ),
        None => {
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
        }
    };
    let st = h.state_mut().canvas_for_tests();
    let rect = st.rect;
    st.view_for(None).to_screen(
        rect.min,
        pos2((x + size / 2.0) as f32, (y + size / 2.0) as f32),
    )
}

fn labels(h: &mut H) -> Vec<PlacedLabel> {
    h.state_mut().canvas_for_tests().drawn_labels().to_vec()
}

#[track_caller]
fn assert_no_overlap(placed: &[PlacedLabel]) {
    for (i, a) in placed.iter().enumerate() {
        for b in &placed[i + 1..] {
            assert!(
                !a.rect.shrink(0.25).intersects(b.rect.shrink(0.25)),
                "labels {a:?} and {b:?} overlap"
            );
        }
    }
}

// ── 1. canvas labels declutter ──────────────────────────────────────────

#[test]
fn dense_canvas_labels_never_overlap_and_the_hovered_label_is_drawn() {
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    let placed = labels(&mut h);
    assert!(placed.len() > 10, "most labels are still drawn: {placed:?}");
    assert!(placed.iter().any(|p| p.value), "readouts are drawn");
    assert_no_overlap(&placed);
    let ids = scene_node_ids(&h);
    // a segment whose name lost to a neighbour
    let hidden = (0..ids.len())
        .find(|i| {
            ids[*i].starts_with('n')
                && !placed
                    .iter()
                    .any(|p| p.owner == LabelOwner::Node(*i) && !p.value)
        })
        .expect("the 20-segment line hides some names at fit zoom");
    let at = node_screen(&mut h, &ids[hidden]);
    h.hover_at(at);
    h.run_steps(3);
    let placed = labels(&mut h);
    for value in [false, true] {
        assert!(
            placed
                .iter()
                .any(|p| p.owner == LabelOwner::Node(hidden) && p.value == value),
            "the hovered node's {} is drawn",
            if value { "readout" } else { "name" }
        );
    }
    assert_no_overlap(&placed);
}

// ── 2. the inspector's Results rows ─────────────────────────────────────

#[test]
fn inspector_result_rows_name_the_quantity_not_the_element() {
    let mut h = solved("three-pipe-junction", 1440.0, 900.0);
    h.state_mut()
        .store
        .set_selection(openflume_app::state::selection::Selection::Branch(
            "b1".into(),
        ));
    h.run_steps(4);
    let value = h.get_by_label("3.6 kg/s").rect();
    let row: Vec<_> = h
        .query_all_by_label("Mass flow")
        .map(|n| n.rect())
        .filter(|r| (r.center().y - value.center().y).abs() < 4.0 && r.right() <= value.left())
        .collect();
    assert_eq!(row.len(), 1, "the 3.6 kg/s row is labelled Mass flow");
    for q in ["Pressure drop", "Velocity", "Reynolds"] {
        assert!(
            h.query_all_by_label(q).any(|n| n.rect().left() > 1000.0),
            "{q} is listed in the inspector"
        );
    }
    assert!(
        h.query_all_by_label_contains("Pipe 1 ·").next().is_none(),
        "rows no longer repeat the element name"
    );
}

// ── 3. one status rule for the toolbar and the canvas header ───────────

#[test]
fn the_toolbar_status_agrees_with_the_header_and_an_empty_run_explains_itself() {
    let mut h = harness_sized(empty_app(), 1440.0, 900.0);
    h.run_steps(4);
    h.get_by_label("Add a part to start");
    h.get_by_label("Status: Add a part to start");
    assert!(h.query_by_label("Status: Ready to solve").is_none());
    h.state_mut()
        .set_left_tab(openflume_app::ui::app::LeftTab::Outline);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.get_by_label("Status: Nothing to solve yet — add a part to start");
    let r = h.state().store.results();
    assert_eq!(
        r.run_status,
        openflume_app::state::store::RunStatus::Idle,
        "no failed run is filed for an empty model"
    );
    assert!(
        h.query_by_label("Collapse results").is_none(),
        "no results dock opens"
    );
    assert_eq!(
        h.state().left_tab(),
        Some(openflume_app::ui::app::LeftTab::Parts),
        "Run on an empty model shows the parts"
    );
}

#[test]
fn run_on_an_invalid_model_says_what_blocks_it() {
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
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = harness_sized(app, 1440.0, 900.0);
    std::thread::sleep(std::time::Duration::from_millis(400));
    h.run_steps(4);
    h.get_by_label("Status: Connect the nodes: drag from a port");
    h.get_by_label("Run").click();
    h.run_steps(4);
    assert_eq!(
        h.state().store.results().run_status,
        openflume_app::state::store::RunStatus::Error
    );
    h.get_by_label_contains("Run failed —");
    h.get_by_label("Status: Connect the nodes: drag from a port");
}

// ── 4. the default-series rule stays off the curves ────────────────────

fn chart_of(h: &H) -> openflume_app::ui::results::ChartState {
    let r = h.state().store.results();
    let id = r.active_plot_id.clone().expect("an active view");
    h.state()
        .results_ui_for_tests()
        .chart_state(&id)
        .expect("the chart was drawn")
        .clone()
}

#[test]
fn the_rule_note_sits_outside_the_plot_area() {
    for (w, hgt) in [(1440.0, 900.0), (1024.0, 700.0)] {
        let h = solved("cryogenic-line-cooldown", w, hgt);
        let note = h.get_by_label_contains("Auto: 5 stations").rect();
        let plots = chart_of(&h).plot_rects().to_vec();
        assert!(!plots.is_empty());
        for p in plots {
            assert!(
                !p.intersects(note),
                "the rule note {note:?} is clear of the data area {p:?} at {w}×{hgt}"
            );
        }
    }
}

// ── 5. the selection bar clears its own element's label ────────────────

#[test]
fn the_selection_bar_never_covers_the_selected_elements_label() {
    use openflume_app::state::selection::Selection;
    use openflume_app::ui::canvas::TypeChip;
    let config = decode(serde_json::json!({
        "meta": { "name": "My line", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 90, "y": 195, "pressure": 250000, "temperature": 293, "label": "Supply" },
            { "id": "N1", "type": "internal", "x": 330, "y": 195, "pressure": 101325, "temperature": 293, "volume": 0.1, "label": "N1" },
            { "id": "N2", "type": "internal", "x": 500, "y": 195, "pressure": 101325, "temperature": 293, "volume": 0.1, "label": "N2" }
        ],
        "branches": [
            { "id": "P1", "from": "B1", "to": "N1", "label": "P1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "b1", "from": "N1", "to": "N2", "label": "b1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }));
    for chip in [true, false] {
        let mut store = Store::in_memory();
        store.new_network_from(config.clone());
        let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
        let mut h = harness_sized(app, 1440.0, 900.0);
        h.run_steps(4);
        h.state_mut()
            .store
            .set_selection(Selection::Branch("b1".into()));
        if chip {
            h.state_mut().canvas_for_tests().type_chip = Some(TypeChip::new("b1", false, false));
        }
        h.run_steps(4);
        let canvas = h.state_mut().canvas_for_tests().rect;
        let own: Vec<_> = labels(&mut h)
            .into_iter()
            .filter(|l| l.owner == LabelOwner::Edge(1))
            .collect();
        assert!(!own.is_empty(), "b1's name is drawn");
        for button in ["Duplicate", "Delete", "More selection actions"] {
            let r = h.get_by_label(button).rect();
            assert!(canvas.contains_rect(r), "{button} stays inside the canvas");
            for l in &own {
                assert!(
                    !r.intersects(l.rect),
                    "{button} {r:?} covers b1's label {:?} (chip {chip})",
                    l.rect
                );
            }
        }
    }
}

// ── 6. the colour legend always sits in the canvas header ──────────────

#[test]
fn the_colour_legend_stays_in_the_header_at_every_width() {
    use openflume_app::state::selection::Selection;
    for (slug, sel, w, hgt) in [
        ("three-pipe-junction", None, 1440.0, 900.0),
        (
            "three-pipe-junction",
            Some(Selection::Branch("b1".into())),
            1440.0,
            900.0,
        ),
        ("cryogenic-line-cooldown", None, 1024.0, 700.0),
        (
            "cryogenic-line-cooldown",
            Some(Selection::Node("n7".into())),
            1024.0,
            700.0,
        ),
        (
            "tank-blowdown",
            Some(Selection::Node("tank".into())),
            760.0,
            520.0,
        ),
    ] {
        let mut h = solved(slug, w, hgt);
        if let Some(s) = sel.clone() {
            h.state_mut().store.set_selection(s);
        }
        h.run_steps(6);
        let canvas = h.state_mut().canvas_for_tests().rect;
        let toggle = h.get_by_label("Colour range").rect();
        let case = format!("{slug} {w}×{hgt} {sel:?}");
        assert!(
            toggle.bottom() <= canvas.top() + 0.5,
            "{case}: the legend {toggle:?} sits in the header, above the canvas {canvas:?}"
        );
        assert!(
            toggle.left() >= canvas.left() && toggle.right() <= canvas.right() + 0.5,
            "{case}: the legend {toggle:?} stays within the canvas column {canvas:?}"
        );
    }
}

// ── the toolbar stays on one row at 1024 px ─────────────────────────────

#[test]
fn the_toolbar_never_wraps_at_1024() {
    let h = solved("three-pipe-junction", 1024.0, 700.0);
    let row = h.get_by_label("New").rect().center().y;
    for label in ["Save", "Load", "Examples", "Run"] {
        let y = h.get_by_label(label).rect().center().y;
        assert!((y - row).abs() < 3.0, "{label} sits on the toolbar row");
    }
    // The run state moved from the toolbar's pill to the status bar (the
    // design system's IDE frame): one 24 px row along the window's bottom.
    let pill = h.get_by_label_contains("Status: Converged").rect();
    assert!(
        pill.bottom() >= 700.0 - 0.5 && pill.height() <= 24.5,
        "the run state {pill:?} sits in the status bar"
    );
    assert!(pill.right() <= 1024.0);
}

// ── 8. the dock's chart has room at 1024×700 ───────────────────────────

#[test]
fn the_dock_chart_has_a_usable_data_area_at_1024_by_700() {
    for slug in ["tank-blowdown", "cryogenic-line-cooldown"] {
        let mut h = solved(slug, 1024.0, 700.0);
        h.run_steps(4);
        let canvas = h.state_mut().canvas_for_tests().rect;
        let plots = chart_of(&h).plot_rects().to_vec();
        let data_h: f32 = plots.iter().map(|r| r.height()).sum();
        println!("{slug}: canvas {canvas:?} plots {plots:?}");
        assert!(
            data_h >= 180.0,
            "{slug}: the chart's data area is {data_h} px tall"
        );
        assert!(
            canvas.height() >= 200.0,
            "{slug}: the canvas keeps {} px",
            canvas.height()
        );
    }
}

// ── 9. dragging the plot's time cursor scrubs ───────────────────────────

#[test]
fn dragging_the_plot_cursor_scrubs_the_time_index() {
    use egui::{Modifiers, PointerButton};
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.run_steps(4);
    let chart = chart_of(&h);
    let plot = chart.plot_rects()[0];
    let x = chart.cursor_screen_x()[0];
    assert!(
        plot.x_range().contains(x) && x > plot.center().x,
        "the cursor opens on the last step"
    );
    let n = match h.state().store.results().result.as_deref() {
        Some(openflume_app::state::solve::SolveOutput::Transient(t)) => t.times.len(),
        _ => panic!("a transient result"),
    };
    let from = pos2(x - 1.0, plot.center().y);
    let to = pos2(plot.left() + plot.width() * 0.3, plot.center().y);
    h.hover_at(from);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    let mut seen = Vec::new();
    for i in 1..=10 {
        h.hover_at(from + (to - from) * (i as f32 / 10.0));
        h.step();
        seen.push(h.state().store.results().time_index);
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    let ti = h
        .state()
        .store
        .results()
        .time_index
        .expect("the drag set a time index");
    assert!(
        ti > 0 && ti < n / 2,
        "the cursor follows the pointer back to about 30 % of the run: index {ti} of {n}"
    );
    assert!(
        seen.windows(2).any(|w| w[0] != w[1]),
        "the time index moves while dragging, not only on release: {seen:?}"
    );
    assert!(!chart_of(&h).zoomed, "a cursor drag does not zoom the plot");
    let x = chart_of(&h).cursor_screen_x()[0];
    assert!(
        (x - to.x).abs() < 4.0,
        "the cursor is drawn where it was dropped"
    );
}

// ── extra: the dock header's time control leaves room for its buttons ──

#[test]
fn the_dock_time_label_clears_the_header_buttons_beside_the_inspector() {
    let mut h = solved("cryogenic-line-cooldown", 1024.0, 700.0);
    h.state_mut()
        .store
        .set_selection(openflume_app::state::selection::Selection::Node(
            "n7".into(),
        ));
    h.run_steps(4);
    let time = h.get_by_label_contains("t = 80 /").rect();
    for b in ["Collapse results", "Open in the Results tab"] {
        let r = h.get_by_label(b).rect();
        assert!(
            !r.intersects(time),
            "{b} {r:?} covers the time label {time:?}"
        );
    }
}

// ── extra: a selected node's name clears its bottom port ───────────────

#[test]
fn a_selected_nodes_name_sits_below_its_ports() {
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.state_mut()
        .store
        .set_selection(openflume_app::state::selection::Selection::Node(
            "tank".into(),
        ));
    h.run_steps(4);
    let ids = scene_node_ids(&h);
    let i = ids.iter().position(|id| id == "tank").unwrap();
    let ctr = node_screen(&mut h, "tank");
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    let half = openflume_app::state::canvas_geometry::FLUID_INTERNAL_SIZE as f32 * zoom / 2.0;
    // the bottom port: 9 px out from the outline, 5 px radius when active
    let port =
        egui::Rect::from_center_size(ctr + egui::vec2(0.0, half + 9.0), egui::vec2(10.0, 10.0));
    let name = labels(&mut h)
        .into_iter()
        .find(|l| l.owner == LabelOwner::Node(i) && !l.value)
        .expect("the selected node's name is drawn");
    assert!(
        !name.rect.intersects(port),
        "the name {:?} clears the bottom port {port:?}",
        name.rect
    );
}

// ── extra: narrow compact tables drop columns instead of overlapping ───

#[test]
fn narrow_dock_tables_never_overlap_each_other() {
    use egui_kittest::kittest::NodeT;
    let mut h = solved("three-pipe-junction", 1024.0, 700.0);
    h.state_mut()
        .store
        .set_selection(openflume_app::state::selection::Selection::Branch(
            "b1".into(),
        ));
    h.run_steps(4);
    // the Nodes table's rows end before the Branches table's rows begin
    let node_row = h.get_by_label_contains("Junction: P (kPa)").rect();
    let branch_row = h.get_by_label_contains("Pipe 2: Flow (kg/s)").rect();
    assert!(
        node_row.right() <= branch_row.left(),
        "{node_row:?} runs into {branch_row:?}"
    );
    let value_cols = h
        .get_by_label_contains("Junction: P (kPa)")
        .accesskit_node()
        .label()
        .unwrap_or_default()
        .matches(", ")
        .count()
        + 1;
    let fit = ((node_row.width() - 80.0) / 76.0).floor() as usize;
    assert!(
        value_cols <= fit,
        "{value_cols} value columns in {} px",
        node_row.width()
    );
}

// ── extra: the dock opening keeps the fitted network in view ───────────

#[test]
fn opening_the_dock_refits_an_untouched_view() {
    // fitted to the full-height canvas first, then Run opens the dock
    let mut h = harness_sized(
        app_for("spacecraft-radiator-panel-ammonia-loop-heat-pipe"),
        1400.0,
        920.0,
    );
    h.run_steps(3);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    assert!(
        h.query_by_label("Collapse results").is_some(),
        "the dock is open"
    );
    let canvas = h.state_mut().canvas_for_tests().rect;
    for id in scene_node_ids(&h) {
        let p = node_screen(&mut h, &id);
        assert!(
            canvas.contains(p),
            "{id} at {p:?} is outside the canvas {canvas:?}"
        );
    }
    // a view the user moved stays where they put it
    let before = {
        let st = h.state_mut().canvas_for_tests();
        let v = st.view_for(None);
        v.pan += egui::vec2(40.0, 0.0);
        *v
    };
    h.state_mut().store.set_dock_collapsed(true);
    h.run_steps(4);
    assert_eq!(*h.state_mut().canvas_for_tests().view_for(None), before);
}

// ── extra: a long selected label does not cost the boundaries their names ─

#[test]
fn boundary_names_move_above_a_long_selected_label() {
    let mut h = solved("sanity-orifice-hand-calc", 1400.0, 920.0);
    let b = h.state().store.config().branches[0].id.clone();
    h.state_mut()
        .store
        .set_selection(openflume_app::state::selection::Selection::Branch(b));
    h.run_steps(4);
    let placed = labels(&mut h);
    let ids = scene_node_ids(&h);
    for (i, id) in ids.iter().enumerate() {
        assert!(
            placed
                .iter()
                .any(|p| p.owner == LabelOwner::Node(i) && !p.value),
            "boundary {id} keeps its name beside the selected orifice's long label"
        );
    }
    assert_no_overlap(&placed);
}
