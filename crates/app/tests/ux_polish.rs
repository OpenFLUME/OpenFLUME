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
        .map(|n| n.id.clone())
        .chain(c.solid_nodes.iter().flatten().map(|n| n.id.clone()))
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
