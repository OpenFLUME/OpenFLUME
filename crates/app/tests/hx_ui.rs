//! Heat exchangers in the editor: the thermal link between an exchanger and
//! the branch of its other stream, the badge on that branch, the hover and
//! selection highlight of both passes, the partner's panel note and jump,
//! picking the other stream on the canvas, the create flow, delete and undo,
//! duplicate and paste, results on the link and the `.fn` text round trip.
mod common;

use std::sync::Arc;

use common::*;
use egui::{Key, Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::channels::{ChannelEntity, ChannelField, ChannelId, list_channels};
use openflume_app::state::component_registry::default_component;
use openflume_app::state::hx_ui::{exchanger_of, hx_card_rows, partner_of};
use openflume_app::state::selection::Selection;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::solver_runner::{RunEvent, SolverRunner};
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::canvas::Hit;
use openflume_core::schema::{Branch, BranchComponent, NetworkConfig};
use openflume_core::text::{parse_text, serialize_text};
use serde_json::json;

type H = Harness<'static, StudioApp>;

const CDU: &str = "coolant-distribution-unit-plate-heat-exchanger";
const PRECOOLER: &str = "ln2-cooled-gas-precooler";

fn example(slug: &str) -> NetworkConfig {
    openflume_app::state::examples::example_by_slug(slug)
        .unwrap()
        .load()
        .unwrap()
}

fn ready(config: NetworkConfig) -> H {
    ready_sized(config, 1360.0)
}

fn ready_sized(config: NetworkConfig, width: f32) -> H {
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store_with(config));
    let mut h = Harness::builder()
        .with_size(egui::vec2(width, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|_cc| app);
    h.run_steps(4);
    h
}

fn branch(id: &str, from: &str, to: &str, ty: &str) -> Branch {
    serde_json::from_value(json!({
        "id": id, "from": from, "to": to,
        "component": serde_json::to_value(default_component(ty).unwrap()).unwrap(),
    }))
    .unwrap()
}

/// Two loops side by side: `A1 → A2` and `B1 → B2`, each from a boundary
/// into an internal node and out to a boundary; no exchanger yet.
fn two_lines() -> NetworkConfig {
    let mut cfg = decode(json!({
        "meta": { "name": "Two lines", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A0", "type": "boundary", "x": 100, "y": 200, "pressure": 2e5, "temperature": 350 },
            { "id": "A1", "type": "internal", "x": 300, "y": 200, "pressure": 1.9e5, "temperature": 350 },
            { "id": "A2", "type": "internal", "x": 500, "y": 200, "pressure": 1.8e5, "temperature": 350 },
            { "id": "A3", "type": "boundary", "x": 700, "y": 200, "pressure": 1e5, "temperature": 350 },
            { "id": "B0", "type": "boundary", "x": 700, "y": 400, "pressure": 2e5, "temperature": 290 },
            { "id": "B1", "type": "internal", "x": 500, "y": 400, "pressure": 1.9e5, "temperature": 290 },
            { "id": "B2", "type": "internal", "x": 300, "y": 400, "pressure": 1.8e5, "temperature": 290 },
            { "id": "B3", "type": "boundary", "x": 100, "y": 400, "pressure": 1e5, "temperature": 290 }
        ],
        "branches": []
    }));
    cfg.branches = vec![
        branch("a0", "A0", "A1", "pipe"),
        branch("a1", "A1", "A2", "resistance"),
        branch("a2", "A2", "A3", "pipe"),
        branch("b0", "B0", "B1", "pipe"),
        branch("b1", "B1", "B2", "resistance"),
        branch("b2", "B2", "B3", "pipe"),
    ];
    cfg
}

fn other(store: &Store, hx: &str) -> String {
    match &store
        .config()
        .branches
        .iter()
        .find(|b| b.id == hx)
        .unwrap()
        .component
    {
        BranchComponent::HeatExchanger { other_branch, .. } => other_branch.to_string(),
        c => panic!("{hx} is a {}", c.type_name()),
    }
}

/// The middle of a drawn branch (screen): where its symbol sits.
fn branch_mid(h: &mut H, id: &str) -> Pos2 {
    let st = h.state_mut().canvas_for_tests();
    let (_, pts) = st
        .drawn_edges()
        .find(|(e, _)| *e == id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    a + (b - a) * 0.5
}

/// A point `t` of the way along a drawn branch (screen).
fn branch_at(h: &mut H, id: &str, t: f32) -> Pos2 {
    let st = h.state_mut().canvas_for_tests();
    let (_, pts) = st
        .drawn_edges()
        .find(|(e, _)| *e == id)
        .unwrap_or_else(|| panic!("{id} is drawn"));
    let (a, b) = (pts[0], pts[pts.len() - 1]);
    a + (b - a) * t
}

fn node_screen(h: &mut H, id: &str) -> Pos2 {
    let n = h
        .state()
        .store
        .config()
        .nodes
        .iter()
        .find(|n| n.id == id)
        .cloned()
        .expect("node exists");
    let size = openflume_app::state::canvas_geometry::fluid_node_size(n.node_type);
    let world = pos2((n.x + size / 2.0) as f32, (n.y + size / 2.0) as f32);
    let st = h.state_mut().canvas_for_tests();
    let rect = st.rect;
    st.view_for(None).to_screen(rect.min, world)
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
    h.run_steps(3);
}

fn click_label(h: &mut H, label: &str) {
    let at = h
        .query_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("nothing labelled {label}"))
        .center();
    click_at(h, at);
}

fn solve(config: &NetworkConfig) -> SolveOutput {
    let mut runner = SolverRunner::inline();
    runner.submit(config.clone(), config.settings.mode).unwrap();
    for ev in runner.poll() {
        if let RunEvent::Done(out) = ev.event {
            return out;
        }
    }
    panic!("the solve did not finish")
}

#[test]
fn the_examples_draw_one_link_between_the_two_passes() {
    for (slug, hx, water) in [
        (CDU, "plateHx", "plateHxWater"),
        (PRECOOLER, "precooler", "precoolerLn2"),
    ] {
        let mut h = ready(example(slug));
        let links = h.state_mut().canvas_for_tests().drawn_hx_links().to_vec();
        assert_eq!(links.len(), 1, "{slug}");
        let (id, a, b) = links[0].clone();
        assert_eq!(id, hx);
        let (ma, mb) = (branch_mid(&mut h, hx), branch_mid(&mut h, water));
        assert!((a - ma).length() < 1.0 && (b - mb).length() < 1.0, "{slug}");
        // Clicking the link selects the exchanger.
        let mid = a + (b - a) * 0.5;
        h.hover_at(mid);
        h.run_steps(2);
        assert_eq!(
            h.state_mut().canvas_for_tests().hovered(),
            Some(&Hit::Branch(hx.into()))
        );
        click_at(&mut h, mid);
        assert_eq!(h.state().store.selection(), &Selection::Branch(hx.into()));
    }
}

#[test]
fn the_two_passes_sit_side_by_side_in_the_cdu_example() {
    let cfg = example(CDU);
    let at = |id: &str| {
        let n = cfg.nodes.iter().find(|n| n.id == id).unwrap();
        (n.x, n.y)
    };
    // The glycol loop is a rectangle: no diagonal run.
    for b in &cfg.branches {
        let (f, t) = (at(b.from.as_str()), at(b.to.as_str()));
        assert!(f.0 == t.0 || f.1 == t.1, "{} runs diagonally", b.id);
    }
    // The two passes are parallel runs beside each other, with nothing in
    // between, and in counterflow on the canvas.
    let (hx_in, hx_out) = (at("rackOut"), at("hxOut"));
    let (w_in, w_out) = (at("fwIn"), at("fwOut"));
    assert_eq!(hx_in.0, hx_out.0);
    assert_eq!(w_in.0, w_out.0);
    assert!(w_in.0 > hx_in.0);
    assert!(
        cfg.nodes.iter().all(|n| !(n.x > hx_in.0 && n.x < w_in.0)),
        "nothing sits between the passes"
    );
    assert!(
        (hx_out.1 - hx_in.1) * (w_out.1 - w_in.1) < 0.0,
        "counterflow"
    );
}

#[test]
fn hovering_or_selecting_either_pass_highlights_both_and_the_card_names_them() {
    let mut h = ready(example(CDU));
    let water = branch_mid(&mut h, "plateHxWater");
    h.hover_at(water);
    h.run_steps(40);
    assert_eq!(
        h.state_mut().canvas_for_tests().hovered(),
        Some(&Hit::Branch("plateHxWater".into()))
    );
    assert_eq!(
        h.state_mut().canvas_for_tests().highlighted_hx_links(),
        ["plateHx"].map(String::from).to_vec()
    );
    assert!(
        h.query_by_label_contains("Heat exchanger · Plate exchanger, glycol side")
            .is_some(),
        "the hover card"
    );
    assert!(
        h.query_by_label("plateHx ↔ plateHxWater").is_some(),
        "the card names both passes"
    );
    h.hover_at(pos2(5.0, 5.0));
    h.run_steps(2);
    assert!(
        h.state_mut()
            .canvas_for_tests()
            .highlighted_hx_links()
            .is_empty()
    );
    h.state_mut()
        .store
        .set_selection(Selection::Branch("plateHx".into()));
    h.run_steps(2);
    assert_eq!(
        h.state_mut().canvas_for_tests().highlighted_hx_links(),
        ["plateHx"].map(String::from).to_vec(),
        "selecting the exchanger highlights its link and both passes"
    );
}

#[test]
fn the_partner_panel_names_its_exchanger_and_jumps_to_it() {
    let mut h = ready(example(CDU));
    let water = branch_mid(&mut h, "plateHxWater");
    click_at(&mut h, water);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch("plateHxWater".into())
    );
    assert!(h.query_by_label("Heat exchanger").is_some());
    assert!(h.query_by_label("Other stream of").is_some());
    click_label(&mut h, "plateHx — Plate exchanger, glycol side");
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch("plateHx".into())
    );
    assert!(h.query_by_label("Go to plateHxWater").is_some());
    click_label(&mut h, "Go to plateHxWater");
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch("plateHxWater".into())
    );
}

#[test]
fn validation_messages_show_on_both_passes() {
    let mut cfg = example(CDU);
    // The water pass leaves into a boundary: the duty has no energy row.
    let fw = cfg
        .branches
        .iter_mut()
        .find(|b| b.id == "plateHxWater")
        .unwrap();
    fw.to = "fwReturn".into();
    let message = "Heat exchanger plateHx outlet node fwReturn of branch plateHxWater is a boundary node; the duty needs an internal outlet node";
    for sel in ["plateHx", "plateHxWater"] {
        let mut h = ready(cfg.clone());
        h.state_mut()
            .store
            .set_selection(Selection::Branch(sel.into()));
        h.run_steps(3);
        assert!(h.query_by_label(message).is_some(), "on {sel}");
    }
}

#[test]
fn the_exchanger_panel_picks_its_other_stream_on_the_canvas() {
    let mut cfg = example(CDU);
    // Pair the exchanger with the glycol return line instead (any ordinary
    // branch is accepted; the solver then judges the network).
    // Wide enough that the exchanger stays in view beside the property panel.
    let mut h = ready_sized(cfg.clone(), 2000.0);
    h.state_mut()
        .store
        .set_selection(Selection::Branch("plateHx".into()));
    h.run_steps(3);
    click_label(&mut h, "Pick on canvas");
    assert_eq!(h.state().store.view.hx_pick.as_deref(), Some("plateHx"));
    assert!(
        h.query_by_label_contains("Heat exchanger plateHx: click the branch")
            .is_some(),
        "the canvas prompts for the branch"
    );
    // The exchanger cannot be its own other stream.
    // Low on the run: the selection bar floats over its upper part.
    let own = branch_at(&mut h, "plateHx", 0.8);
    click_at(&mut h, own);
    assert!(
        h.query_by_label_contains("The other stream must be a different branch")
            .is_some()
    );
    assert_eq!(h.state().store.view.hx_pick.as_deref(), Some("plateHx"));
    let depth = h.state().store.undo_depth();
    let line = branch_at(&mut h, "return", 0.4);
    click_at(&mut h, line);
    assert_eq!(other(&h.state().store, "plateHx"), "return");
    assert_eq!(h.state().store.view.hx_pick, None);
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch("plateHx".into())
    );
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(other(&h.state().store, "plateHx"), "plateHxWater");

    // Escape stops waiting and changes nothing.
    h.state_mut().store.set_hx_pick(Some("plateHx".into()));
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().store.view.hx_pick, None);
    assert_eq!(other(&h.state().store, "plateHx"), "plateHxWater");

    // The chooser offers only branches that may be the other stream.
    cfg.branches.retain(|b| b.id != "fwValve");
    let store = store_with(cfg);
    let eligible: Vec<String> =
        openflume_app::state::hx_ui::eligible_partners(store.config(), "plateHx")
            .into_iter()
            .map(|b| b.to_string())
            .collect();
    assert!(eligible.iter().any(|b| b == "plateHxWater"));
    assert!(!eligible.iter().any(|b| b == "plateHx"));
}

#[test]
fn a_new_exchanger_from_parts_asks_for_its_other_stream() {
    let mut h = ready(two_lines());
    h.state_mut()
        .store
        .set_branch_tool(Some("heatExchanger".into()));
    h.run_steps(2);
    let (a1, a2) = (node_screen(&mut h, "A1"), node_screen(&mut h, "A2"));
    // Retype the middle of line A: draw a parallel exchanger A1 → A2.
    let depth = h.state().store.undo_depth();
    click_at(&mut h, a1);
    click_at(&mut h, a2);
    let hx = h
        .state()
        .store
        .config()
        .branches
        .last()
        .unwrap()
        .id
        .to_string();
    assert_eq!(other(&h.state().store, &hx), "");
    assert_eq!(h.state().store.view.hx_pick.as_deref(), Some(hx.as_str()));
    assert!(
        h.query_by_label_contains(&format!(
            "Heat exchanger {hx}: click the branch that carries the other stream"
        ))
        .is_some()
    );
    assert!(
        openflume_core::validate::validate_network(h.state().store.config())
            .iter()
            .any(|m| m == &format!(
                "Heat exchanger {hx} otherBranch is empty; name the branch that carries the other stream"
            )),
        "until then validation asks for it"
    );
    let b1 = branch_mid(&mut h, "b1");
    click_at(&mut h, b1);
    assert_eq!(other(&h.state().store, &hx), "b1");
    assert_eq!(h.state().store.undo_depth(), depth + 2, "create, then pair");
    assert_eq!(
        h.state_mut().canvas_for_tests().drawn_hx_links().len(),
        1,
        "the link appears"
    );
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(other(&h.state().store, &hx), "", "undo unpairs");
    h.state_mut().store.undo();
    h.run_steps(2);
    assert!(
        h.state()
            .store
            .config()
            .branches
            .iter()
            .all(|b| b.id != hx.as_str()),
        "and removes the exchanger"
    );

    // Dropping the exchanger part on an existing branch retypes it and asks
    // the same way.
    let mut store = store_with(two_lines());
    store.set_branch_type("a1", "heatExchanger").unwrap();
    assert_eq!(store.view.hx_pick.as_deref(), Some("a1"));
    store.hx_pick_click("b1").unwrap();
    assert_eq!(other(&store, "a1"), "b1");
}

#[test]
fn deleting_a_pass_clears_the_pairing_and_undo_restores_it() {
    let mut store = store_with(example(CDU));
    let depth = store.undo_depth();
    store.set_selection(Selection::Branch("plateHxWater".into()));
    assert!(store.delete_selection());
    assert_eq!(other(&store, "plateHx"), "");
    assert_eq!(store.undo_depth(), depth + 1, "one step");
    assert!(
        openflume_core::validate::validate_network(store.config())
            .iter()
            .any(|m| m.contains("plateHx otherBranch is empty")),
    );
    store.undo();
    assert_eq!(other(&store, "plateHx"), "plateHxWater");
    // A node that takes the pass with it.
    store.remove_node("fwIn");
    assert_eq!(other(&store, "plateHx"), "");
    store.undo();
    // Deleting the exchanger leaves the other pass an ordinary branch.
    store.remove_branch("plateHx");
    assert_eq!(exchanger_of(store.config(), "plateHxWater"), None);
}

#[test]
fn copies_pair_with_copied_passes_only() {
    let mut store = store_with(example(CDU));
    // A lone exchanger copy would share the water pass: it asks for its own.
    store.set_selection(Selection::Branch("plateHx".into()));
    store.duplicate_selection().unwrap();
    let copy = store.config().branches.last().unwrap().id.to_string();
    assert_eq!(other(&store, &copy), "");
    assert_eq!(other(&store, "plateHx"), "plateHxWater");
    store.undo();
    // Both passes' nodes: the copy pairs with the copied water pass.
    let nodes = ["rackOut", "hxOut", "fwIn", "fwOut"]
        .map(Into::into)
        .to_vec();
    store.set_canvas_selection(nodes.clone());
    store.duplicate_selection().unwrap();
    let hx_copy = store
        .config()
        .branches
        .iter()
        .filter(|b| matches!(b.component, BranchComponent::HeatExchanger { .. }))
        .nth(1)
        .unwrap()
        .id
        .to_string();
    let partner = other(&store, &hx_copy);
    assert!(
        partner != "plateHxWater" && !partner.is_empty(),
        "{partner}"
    );
    assert_eq!(
        exchanger_of(store.config(), &partner),
        Some(hx_copy.as_str())
    );
    store.undo();
    // Copy and paste the same way.
    store.set_canvas_selection(nodes);
    let clip = store.copy_selection().unwrap();
    store.paste_clip(&clip).unwrap();
    let hx_paste = store
        .config()
        .branches
        .iter()
        .filter(|b| matches!(b.component, BranchComponent::HeatExchanger { .. }))
        .nth(1)
        .unwrap()
        .id
        .to_string();
    let partner = other(&store, &hx_paste);
    assert!(partner != "plateHxWater" && !partner.is_empty());
    // Half of the exchanger: the pasted one asks for its own.
    store.set_canvas_selection(["rackOut", "hxOut"].map(Into::into).to_vec());
    let clip = store.copy_selection().unwrap();
    store.paste_clip(&clip).unwrap();
    let last_hx = store
        .config()
        .branches
        .iter()
        .rfind(|b| matches!(b.component, BranchComponent::HeatExchanger { .. }))
        .unwrap()
        .id
        .to_string();
    assert_eq!(other(&store, &last_hx), "");
}

#[test]
fn a_run_puts_the_duty_on_the_link_its_channels_and_the_card() {
    let cfg = example(CDU);
    let out = solve(&cfg);
    let inventory = list_channels(&cfg, Some(&out));
    for field in [
        ChannelField::HxDuty,
        ChannelField::HxEffectiveness,
        ChannelField::HxNtu,
        ChannelField::HxApproach,
    ] {
        assert!(
            inventory
                .iter()
                .any(|d| d.channel == ChannelId::new(ChannelEntity::Branch, "plateHx", field)),
            "{field:?}"
        );
        assert!(
            !inventory
                .iter()
                .any(|d| d.channel == ChannelId::new(ChannelEntity::Branch, "plateHxWater", field)),
            "on the exchanger only"
        );
    }
    let SolveOutput::Steady(r) = &out else {
        panic!("steady")
    };
    let duty = r.heat_exchangers.as_ref().unwrap()["plateHx"].duty;
    // The example's note: duty 20.08 kW, ε 0.43, NTU 0.72, approach 4.9 K.
    let rows = hx_card_rows(&cfg, Some(&out), &Default::default(), "plateHx");
    let row = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.clone());
    assert_eq!(row("Passes").as_deref(), Some("plateHx ↔ plateHxWater"));
    assert_eq!(row("Duty").as_deref(), Some("20.08 kW"));
    assert_eq!(row("Effectiveness").as_deref(), Some("0.425"));
    assert_eq!(row("NTU").as_deref(), Some("0.721"));
    assert_eq!(row("Approach").as_deref(), Some("4.9 K"));
    assert!((duty - 20_080.0).abs() < 10.0, "{duty}");

    let mut h = ready(cfg);
    h.state_mut().store.set_result(Some(Arc::new(out)));
    h.run_steps(3);
    let readout = h
        .state_mut()
        .canvas_for_tests()
        .hx_link_readout("plateHx")
        .map(str::to_string);
    assert!(
        readout
            .as_deref()
            .is_some_and(|r| r.starts_with("Q = 20.0")),
        "{readout:?}"
    );
    // Colored by duty, the link takes the ramp color.
    h.state_mut()
        .store
        .set_color_by(Some(ChannelField::HxDuty.into()));
    h.run_steps(3);
    assert!(
        h.state_mut().canvas_for_tests().hx_link_tinted("plateHx"),
        "the link is colored by duty"
    );
    let water = branch_mid(&mut h, "plateHxWater");
    h.hover_at(water);
    h.run_steps(40);
    assert!(
        h.query_by_label("Effectiveness").is_some(),
        "the hover card"
    );
    assert!(h.query_by_label("4.9 K").is_some());
}

#[test]
fn exchangers_round_trip_through_the_fn_text() {
    for slug in [CDU, PRECOOLER] {
        let text = openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .text;
        let cfg = parse_text(text).document.expect("the example parses");
        let again = serialize_text(&cfg);
        assert_eq!(parse_text(&again).document.as_ref(), Some(&cfg), "{slug}");
    }
    // A pairing made in the editor survives the text view, and an edit of
    // the text re-pairs the canvas.
    let mut store = store_with(two_lines());
    store.set_branch_type("a1", "heatExchanger").unwrap();
    store.hx_pick_click("b1").unwrap();
    let text = store.model_text().to_string();
    assert!(text.contains("\"otherBranch\":\"b1\""), "{text}");
    assert_eq!(parse_text(&text).document.as_ref(), Some(store.config()));
    let edited = text.replace("\"otherBranch\":\"b1\"", "\"otherBranch\":\"b0\"");
    assert!(
        store.set_model_text(&edited),
        "{:?}",
        store.text_diagnostics()
    );
    assert_eq!(partner_of(store.config(), "a1"), Some("b0"));
    assert_eq!(exchanger_of(store.config(), "b0"), Some("a1"));
}

/// Developer aid: `OPENFLUME_RENDER_DIR=… cargo test -p openflume-app --test
/// hx_ui render` writes both examples, idle and with the water pass hovered.
#[test]
fn render_the_exchangers() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (slug, other) in [(CDU, "plateHxWater"), (PRECOOLER, "precoolerLn2")] {
        let cfg = example(slug);
        let out = solve(&cfg);
        let app = StudioApp::with_store(Box::new(TestPlatform::default()), store_with(cfg));
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 860.0))
            .build_eframe(|_cc| app);
        h.run_steps(4);
        h.render()
            .unwrap()
            .save(dir.join(format!("{slug}-idle.png")))
            .unwrap();
        h.state_mut().store.set_result(Some(Arc::new(out)));
        h.run_steps(3);
        let at = branch_mid(&mut h, other);
        h.hover_at(at);
        h.run_steps(4);
        h.render()
            .unwrap()
            .save(dir.join(format!("{slug}-hover.png")))
            .unwrap();
    }
}
