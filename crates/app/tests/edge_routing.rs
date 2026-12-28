//! Overlapping edges fan out (the owner's report: branches and conductors
//! stacked on one line hid each other).  Driven through `egui_kittest` on
//! the drawn canvas: what the painter drew (`CanvasState::drawn_edges`),
//! what a click selects, where labels went, and the frame cost on the
//! largest shipped model.  The router's own rules are unit-tested in
//! `ui/canvas/route.rs`.
mod common;

use common::*;
use egui::{Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use openflume_app::state::selection::{MultiItem, Selection};
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::canvas::LabelOwner;

type H = Harness<'static, StudioApp>;

fn harness(store: Store) -> H {
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|_cc| app);
    h.run_steps(4);
    h
}

fn overlap_app() -> H {
    let mut store = Store::in_memory();
    store.new_network_from(edge_overlap());
    harness(store)
}

/// Every drawn edge: id and screen polyline.
fn paths(h: &mut H) -> Vec<(String, Vec<Pos2>)> {
    h.state_mut()
        .canvas_for_tests()
        .drawn_edges()
        .map(|(id, pts)| (id.to_string(), pts.to_vec()))
        .collect()
}

fn path(h: &mut H, id: &str) -> Vec<Pos2> {
    paths(h)
        .into_iter()
        .find(|(i, _)| i == id)
        .map(|(_, p)| p)
        .unwrap_or_else(|| panic!("{id} drawn"))
}

/// Screen centre and radius of every node glyph.
fn glyphs(h: &mut H) -> Vec<(String, Pos2, f32)> {
    let cfg = h.state().store.config().clone();
    let st = h.state_mut().canvas_for_tests();
    let rect = st.rect;
    let v = *st.view_for(None);
    let mut out = Vec::new();
    let mut add = |id: &str, x: f64, y: f64, size: f64| {
        let c = pos2((x + size / 2.0) as f32, (y + size / 2.0) as f32);
        out.push((
            id.to_string(),
            v.to_screen(rect.min, c),
            size as f32 / 2.0 * v.zoom,
        ));
    };
    for n in &cfg.nodes {
        add(
            n.id.as_str(),
            n.x,
            n.y,
            openflume_app::state::canvas_geometry::fluid_node_size(n.node_type),
        );
    }
    for n in cfg.solid_nodes.iter().flatten() {
        add(
            n.id.as_str(),
            n.x,
            n.y,
            openflume_app::state::canvas_geometry::SOLID_NODE_SIZE,
        );
    }
    out
}

fn endpoints(h: &H, id: &str) -> (String, String) {
    let c = h.state().store.config();
    if let Some(b) = c.branches.iter().find(|b| b.id == id) {
        return (b.from.to_string(), b.to.to_string());
    }
    let k = c
        .conductors
        .iter()
        .flatten()
        .find(|k| k.id == id)
        .expect("edge exists");
    (k.from.to_string(), k.to.to_string())
}

fn dist(p: Pos2, pts: &[Pos2]) -> f32 {
    pts.windows(2)
        .map(|w| {
            let ab = w[1] - w[0];
            let t = ((p - w[0]).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
            (w[0] + ab * t - p).length()
        })
        .fold(f32::INFINITY, f32::min)
}

fn resample(pts: &[Pos2]) -> Vec<Pos2> {
    let mut out = vec![pts[0]];
    for w in pts.windows(2) {
        let n = (w[1] - w[0]).length().ceil().max(1.0) as usize;
        for i in 1..=n {
            out.push(w[0] + (w[1] - w[0]) * (i as f32 / n as f32));
        }
    }
    out
}

fn arc_middle(pts: &[Pos2]) -> Pos2 {
    let len: f32 = pts.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let mut acc = 0.0;
    for w in pts.windows(2) {
        let l = (w[1] - w[0]).length();
        if acc + l >= len / 2.0 {
            return w[0] + (w[1] - w[0]) * ((len / 2.0 - acc) / l);
        }
        acc += l;
    }
    pts[pts.len() - 1]
}

fn click_at(h: &mut H, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.step();
}

fn drag(h: &mut H, a: Pos2, b: Pos2) {
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=8 {
        h.hover_at(a + (b - a) * (i as f32 / 8.0));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(4);
}

/// The owner's model: no two drawn edges run within 3 px of each other for
/// 10 px or more (away from the nodes they share), and no edge passes over
/// a node it does not connect.
#[test]
fn the_owners_stacked_column_draws_every_edge_apart() {
    let mut h = overlap_app();
    let drawn = paths(&mut h);
    assert_eq!(drawn.len(), 7, "every edge drawn");
    let nodes = glyphs(&mut h);
    let ends: Vec<(String, (String, String))> = drawn
        .iter()
        .map(|(id, _)| (id.clone(), endpoints(&h, id)))
        .collect();
    let at = |name: &str| nodes.iter().find(|n| n.0 == name).unwrap();
    for (i, (pid, pp)) in drawn.iter().enumerate() {
        let (pa, pb) = &ends[i].1;
        for (j, (qid, qq)) in drawn.iter().enumerate() {
            if i == j {
                continue;
            }
            let (qa, qb) = &ends[j].1;
            let shared: Vec<&(String, Pos2, f32)> = [pa, pb]
                .into_iter()
                .filter(|n| *n == qa || *n == qb)
                .map(|n| at(n))
                .collect();
            let (mut run, mut best) = (0.0_f32, 0.0_f32);
            let samples = resample(pp);
            for w in samples.windows(2) {
                let excused = shared
                    .iter()
                    .any(|(_, c, r)| (w[1] - *c).length() < r + 10.0);
                if !excused && dist(w[1], qq) < 3.0 {
                    run += (w[1] - w[0]).length();
                    best = best.max(run);
                } else {
                    run = 0.0;
                }
            }
            assert!(best < 10.0, "{pid} runs along {qid} for {best:.1} px");
        }
        for (nid, c, r) in &nodes {
            if nid == pa || nid == pb {
                continue;
            }
            let clear = dist(*c, pp) - r;
            assert!(clear > 0.0, "{pid} crosses {nid} ({clear:.1} px)");
        }
    }
}

#[test]
fn a_lone_edge_is_drawn_straight() {
    let h_store = store_with(cfg("Single"));
    let mut h = harness(h_store);
    assert_eq!(path(&mut h, "b1").len(), 2, "one straight segment");
}

/// A click on a bowed conductor's curve selects it, and a click where its
/// straight chord would be does not.
#[test]
fn clicking_a_bowed_edge_selects_it() {
    let mut h = overlap_app();
    let h3 = path(&mut h, "h3");
    assert!(h3.len() > 2, "h3 is bowed");
    let on_curve = arc_middle(&h3);
    click_at(&mut h, on_curve);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Conductor("h3".into())
    );
    // The chord's middle is on the column of nodes: never h3.
    let chord = h3[0] + (h3[h3.len() - 1] - h3[0]) * 0.5;
    assert!((chord - on_curve).length() > 20.0, "the bow is visible");
    click_at(&mut h, chord);
    assert_ne!(
        h.state().store.selection(),
        &Selection::Conductor("h3".into())
    );
}

/// Names sit beside the curve's middle, on its outside.
#[test]
fn labels_follow_their_curves() {
    let mut h = overlap_app();
    // Zoom in until conductor names show.
    {
        let st = h.state_mut().canvas_for_tests();
        let size = st.rect.size();
        let v = st.view_for(None);
        v.zoom = 2.0;
        v.center_on(pos2(315.0, 300.0), size);
    }
    h.run_steps(3);
    let edges: Vec<String> = paths(&mut h).into_iter().map(|(id, _)| id).collect();
    let labels = h.state_mut().canvas_for_tests().drawn_labels().to_vec();
    let mut checked = 0;
    for l in labels.iter().filter(|l| !l.value) {
        let LabelOwner::Edge(i) = l.owner else {
            continue;
        };
        let id = edges[i].clone();
        let pts = path(&mut h, &id);
        if pts.len() == 2 {
            continue;
        }
        let mid = arc_middle(&pts);
        let chord = pts[0] + (pts[pts.len() - 1] - pts[0]) * 0.5;
        let out = (mid - chord).normalized();
        let to_label = l.rect.center() - mid;
        assert!(
            to_label.length() < 60.0,
            "{id}'s label is by its curve's middle ({to_label:?})"
        );
        assert!(
            to_label.dot(out) > 0.0,
            "{id}'s label is on the outside of its curve"
        );
        checked += 1;
    }
    assert!(checked >= 2, "bowed edges carry labels ({checked})");
}

/// A box selection still selects the nodes it covers (edges are not
/// box-selected, as before), and a box over a curve's bulge alone selects
/// nothing.
#[test]
fn box_selection_works_with_curves() {
    let mut h = overlap_app();
    let nodes = glyphs(&mut h);
    let (lo, hi) = nodes.iter().fold(
        (pos2(f32::MAX, f32::MAX), pos2(f32::MIN, f32::MIN)),
        |(lo, hi), (_, c, _)| (lo.min(*c), hi.max(*c)),
    );
    // Over the bulge of h3 only, clear of every node.
    let h3 = path(&mut h, "h3");
    let bulge = arc_middle(&h3);
    drag(&mut h, bulge + vec2(-30.0, -6.0), bulge + vec2(6.0, 6.0));
    assert_eq!(h.state().store.selection(), &Selection::None);
    drag(&mut h, lo + vec2(-80.0, -40.0), hi + vec2(80.0, 40.0));
    match h.state().store.selection() {
        Selection::Multi(items) => {
            assert_eq!(items.len(), 5, "{items:?}");
            assert!(items.contains(&MultiItem::SolidNode("s2".into())));
        }
        other => panic!("box selected {other:?}"),
    }
}

/// CPU time of the calling thread.  The harness lays out, routes and
/// tessellates on this thread, so this is the frame's own cost; wall time
/// also counts the time the scheduler gives other processes, and a parallel
/// test run stretched it past the budget.  Windows has no safe binding for
/// the thread clock: there the test measures wall time.
fn frame_clock() -> std::time::Duration {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        std::time::Duration::new(
            u64::try_from(t.tv_sec).expect("thread CPU time is non-negative"),
            u32::try_from(t.tv_nsec).expect("tv_nsec is below 10⁹"),
        )
    }
    #[cfg(not(unix))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed()
    }
}

/// The whole frame on the LOX thruster (338 edges), with the view moving a
/// little every frame so the router re-runs: it stays well inside a 60 Hz
/// frame.  Measured on an M-series Mac: 1.6 ms of thread CPU time idle, and
/// 1.8 to 2.1 ms with three busy processes per core, when the wall time per
/// frame was 12 to 14 ms.
#[test]
fn the_lox_thruster_frame_stays_in_budget() {
    let mut store = Store::in_memory();
    store.load_example(
        openflume_app::state::examples::example_by_slug("lox-rp-1-thruster-transient-startup")
            .unwrap()
            .load()
            .unwrap(),
    );
    let mut h = harness(store);
    h.run_steps(6);
    let n = 60;
    let t = frame_clock();
    for i in 0..n {
        h.state_mut().canvas_for_tests().view_for(None).pan.x +=
            if i % 2 == 0 { 0.5 } else { -0.5 };
        h.step();
    }
    let per_frame = (frame_clock() - t).as_secs_f64() * 1e3 / f64::from(n);
    assert!(
        h.state_mut().canvas_for_tests().bowed_bundles() > 100,
        "the jacket columns fan out"
    );
    assert!(per_frame < 16.0, "{per_frame:.2} ms per frame");
}

/// A node's name moves off the edges fanning out of it: in the overlap
/// fixture the orifice, h1, h2 and h3 all leave "Top" downwards, through
/// the default spot under it, so the name goes elsewhere, clear of every
/// drawn edge.  A node whose own edges leave its name alone keeps the
/// spot under it.
#[test]
fn a_node_name_avoids_its_own_edges() {
    let mut h = overlap_app();
    assert_eq!(h.state().store.config().nodes[0].id, "top");
    let nodes = glyphs(&mut h);
    let (_, top, top_r) = nodes.iter().find(|n| n.0 == "top").cloned().unwrap();
    let (_, bot, bot_r) = nodes.iter().find(|n| n.0 == "bot").cloned().unwrap();
    let labels = h.state_mut().canvas_for_tests().drawn_labels().to_vec();
    // Scene order: the fluid nodes in config order, then the solids.
    let name = |i: usize| {
        labels
            .iter()
            .find(|l| l.owner == LabelOwner::Node(i) && !l.value)
            .map(|l| l.rect)
            .unwrap_or_else(|| panic!("node {i}'s name is drawn"))
    };
    let top_name = name(0);
    assert!(
        (top_name.center() - top).length() < top_r + 40.0,
        "Top's name stays by Top ({top_name:?})"
    );
    for (id, pts) in paths(&mut h) {
        let hit = resample(&pts).iter().any(|p| top_name.contains(*p));
        assert!(!hit, "{id} crosses Top's name {top_name:?}");
    }
    // Bottom's edges arrive from above: its name stays under it.
    let bot_name = name(1);
    assert!(bot_name.top() > bot.y + bot_r - 0.5, "{bot_name:?}");
    assert!((bot_name.center().x - bot.x).abs() < 1.0);
}
