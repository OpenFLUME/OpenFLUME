//! Shafts in the editor: the badge and its spokes on the canvas, selection,
//! the property panel, creation from Parts, the selection and the armed tool,
//! membership edits, delete and its cascade, duplicate, copy / paste, undo,
//! search, the summary, sweeps, results and the `.fn` text round trip.
mod common;

use std::sync::Arc;

use common::*;
use egui::{Key, Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::channels::{ChannelEntity, ChannelField, list_channels};
use openflume_app::state::component_registry::default_component;
use openflume_app::state::entity_summary::{GlyphSpec, summarize_entity};
use openflume_app::state::palette::{CommandAction, build_commands};
use openflume_app::state::selection::{EntityKind, MultiItem, Selection};
use openflume_app::state::shaft_ui::{NOT_A_MACHINE, shaft_reading};
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::solver_runner::{RunEvent, SolverRunner};
use openflume_app::state::store::{ClipPayload, Store};
use openflume_app::state::sweep::targets::{
    apply_sweep_value, list_sweep_targets, resolve_sweep_target,
};
use openflume_app::state::sweep::types::{SweepTarget, SweepValue};
use openflume_app::state::validation::{match_field_from_error, match_selection_from_error};
use openflume_app::ui::StudioApp;
use openflume_app::ui::canvas::Hit;
use openflume_core::schema::{
    Branch, BranchComponent, NetworkConfig, Param, ShaftConfig, ShaftMember,
};
use openflume_core::text::{parse_text, serialize_text};
use serde_json::json;

type H = Harness<'static, StudioApp>;

fn branch(id: &str, from: &str, to: &str, ty: &str) -> Branch {
    serde_json::from_value(json!({
        "id": id, "from": from, "to": to, "label": id,
        "component": serde_json::to_value(default_component(ty).unwrap()).unwrap(),
    }))
    .unwrap()
}

/// A pump (`pump`, B1 → B2), a turbine (`turb`, B3 → B4), a compressor
/// (`comp`, B5 → B6) and a pipe (`pipe`, B1 → B3); with `shaft`, the turbine
/// drives the pump on shaft `s1`.
fn machines(shaft: bool) -> NetworkConfig {
    let mut cfg = decode(json!({
        "meta": { "name": "Machines", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1,
                      "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 100, "y": 200, "pressure": 1e5, "temperature": 293 },
            { "id": "B2", "type": "boundary", "x": 500, "y": 200, "pressure": 2e5, "temperature": 293 },
            { "id": "B3", "type": "boundary", "x": 100, "y": 460, "pressure": 3e5, "temperature": 400 },
            { "id": "B4", "type": "boundary", "x": 500, "y": 460, "pressure": 1e5, "temperature": 400 },
            { "id": "B5", "type": "boundary", "x": 100, "y": 640, "pressure": 1e5, "temperature": 293 },
            { "id": "B6", "type": "boundary", "x": 500, "y": 640, "pressure": 2e5, "temperature": 293 }
        ],
        "branches": []
    }));
    cfg.branches = vec![
        branch("pump", "B1", "B2", "pump"),
        branch("turb", "B3", "B4", "turbine"),
        branch("comp", "B5", "B6", "compressor"),
        branch("pipe", "B1", "B3", "pipe"),
    ];
    if let BranchComponent::Pump { rated_speed, .. } = &mut cfg.branches[0].component {
        *rated_speed = Some(Param::Value(30000.0));
    }
    if shaft {
        cfg.shafts = Some(vec![ShaftConfig {
            id: "s1".into(),
            label: Some("Turbopump".into()),
            members: vec![
                ShaftMember {
                    branch: "turb".into(),
                    gear_ratio: None,
                },
                ShaftMember {
                    branch: "pump".into(),
                    gear_ratio: None,
                },
            ],
            speed: Param::Value(30000.0),
            inertia: Some(Param::Value(0.0003)),
            friction_torque: Some(Param::Value(0.02)),
            damping: None,
            motor_torque: None,
            motor_torque_schedule: None,
        }]);
    }
    cfg
}

fn store_with(config: NetworkConfig) -> Store {
    let mut store = Store::in_memory();
    store.new_network_from(config);
    store
}

fn ready(config: NetworkConfig) -> H {
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store_with(config));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|_cc| app);
    h.run_steps(4);
    h
}

fn shaft<'a>(cfg: &'a NetworkConfig, id: &str) -> Option<&'a ShaftConfig> {
    cfg.shafts.iter().flatten().find(|s| s.id == id)
}

fn shafts(h: &H) -> Vec<ShaftConfig> {
    h.state().store.config().shafts.clone().unwrap_or_default()
}

fn members(s: &ShaftConfig) -> Vec<&str> {
    s.members.iter().map(|m| m.branch.as_str()).collect()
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

/// The shaft badge of `members` (screen): their centroid, lifted 44 world
/// px when that is near one of them.
fn badge(h: &mut H, members: &[&str]) -> Pos2 {
    let mids: Vec<Pos2> = members.iter().map(|m| branch_mid(h, m)).collect();
    let n = mids.len() as f32;
    let c = (mids.iter().fold(egui::Vec2::ZERO, |a, p| a + p.to_vec2()) / n).to_pos2();
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    if mids.iter().any(|m| (*m - c).length() < 44.0 * zoom) {
        pos2(c.x, c.y - 44.0 * zoom)
    } else {
        c
    }
}

fn click_at(h: &mut H, pos: Pos2) {
    click_with(h, pos, Modifiers::NONE);
}

fn click_with(h: &mut H, pos: Pos2, modifiers: Modifiers) {
    if modifiers != Modifiers::NONE {
        h.event(egui::Event::ModifiersChanged(modifiers));
    }
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        });
        h.step();
    }
    if modifiers != Modifiers::NONE {
        h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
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

/// Type `text` into the inspector field of the row labelled `label` and
/// commit (an optional field's placeholder hides its row label from the
/// accessibility tree, so the field is found beside the label).
fn type_into(h: &mut H, label: &str, text: &str) {
    let row = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no row {label}"));
    let at = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::TextInput)
        .map(|n| n.rect())
        .find(|r| r.left() > row.right() - 1.0 && (r.center().y - row.center().y).abs() < 4.0)
        .unwrap_or_else(|| panic!("no field beside {label}"));
    click_at(h, at.center());
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.to_string()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// Type a formula into the field of the row labelled `label` and commit by
/// clicking away (Enter would take the completion list's first entry).
fn type_formula(h: &mut H, label: &str, text: &str) {
    let row = h.get_by_label(label).rect();
    let at = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::TextInput)
        .map(|n| n.rect())
        .find(|r| r.left() > row.right() - 1.0 && (r.center().y - row.center().y).abs() < 4.0)
        .unwrap_or_else(|| panic!("no field beside {label}"));
    click_at(h, at.center());
    h.event(egui::Event::Text(text.to_string()));
    h.run_steps(2);
    let away = h.get_by_label("Rotor").rect().center();
    click_at(h, away);
}

fn show_parts(h: &mut H) {
    h.state_mut()
        .set_left_tab(openflume_app::ui::app::LeftTab::Parts);
    h.run_steps(3);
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

fn example(slug: &str) -> NetworkConfig {
    openflume_app::state::examples::example_by_slug(slug)
        .unwrap()
        .load()
        .unwrap()
}

#[test]
fn the_badge_hovers_and_selects_the_shaft_and_its_panel_opens() {
    let mut h = ready(machines(true));
    let at = badge(&mut h, &["turb", "pump"]);
    h.hover_at(at);
    h.run_steps(2);
    assert_eq!(
        h.state_mut().canvas_for_tests().hovered(),
        Some(&Hit::Shaft("s1".into()))
    );
    click_at(&mut h, at);
    assert_eq!(h.state().store.selection(), &Selection::Shaft("s1".into()));
    assert!(
        h.query_by_label_contains("Shaft · Turbopump").is_some(),
        "the property panel is titled for the shaft"
    );
    for field in [
        "Speed",
        "Inertia",
        "Bearing friction",
        "Damping",
        "Motor torque",
        "Gear ratio turb",
        "Gear ratio pump",
    ] {
        assert!(h.query_by_label(field).is_some(), "the panel shows {field}");
    }
    assert!(
        h.query_by_label_contains("Motor torque schedule").is_some(),
        "a transient model offers the torque schedule"
    );
}

#[test]
fn a_spoke_selects_the_shaft_and_a_branch_click_still_selects_the_branch() {
    let mut h = ready(machines(true));
    let b = badge(&mut h, &["turb", "pump"]);
    let pump = branch_mid(&mut h, "pump");
    // A third of the way down the spoke to the pump.
    click_at(&mut h, b + (pump - b) * 0.35);
    assert_eq!(h.state().store.selection(), &Selection::Shaft("s1".into()));
    click_at(&mut h, pump);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Branch("pump".into())
    );
    assert!(
        h.query_by_label("Turbopump").is_some(),
        "the pump's panel names its shaft"
    );
    click_label(&mut h, "Turbopump");
    assert_eq!(h.state().store.selection(), &Selection::Shaft("s1".into()));
}

#[test]
fn parts_shaft_links_the_selected_machines_in_one_undo_step() {
    let mut h = ready(machines(false));
    show_parts(&mut h);
    let (turb, comp) = (branch_mid(&mut h, "turb"), branch_mid(&mut h, "comp"));
    click_at(&mut h, turb);
    click_with(&mut h, comp, Modifiers::SHIFT);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Multi(vec![
            MultiItem::Branch("turb".into()),
            MultiItem::Branch("comp".into())
        ])
    );
    let depth = h.state().store.undo_depth();
    click_label(&mut h, "Shaft");
    let made = shafts(&h);
    assert_eq!(made.len(), 1);
    assert_eq!(members(&made[0]), ["turb", "comp"]);
    assert_eq!(made[0].id, "shaft1");
    assert_eq!(
        made[0].speed,
        Param::Value(30000.0),
        "it starts at the turbine's speed"
    );
    assert_eq!(
        h.state().store.selection(),
        &Selection::Shaft("shaft1".into())
    );
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    assert!(!h.state().store.view.shaft_tool, "nothing left armed");
    h.state_mut().store.undo();
    h.run_steps(2);
    assert!(shafts(&h).is_empty());
    h.state_mut().store.redo();
    h.run_steps(2);
    assert_eq!(shafts(&h).len(), 1);
}

#[test]
fn the_selection_bar_and_the_multi_panel_link_machines_too() {
    let mut store = store_with(machines(false));
    store.set_selection(Selection::Multi(vec![
        MultiItem::Branch("pump".into()),
        MultiItem::Branch("pipe".into()),
        MultiItem::Branch("comp".into()),
    ]));
    assert_eq!(
        store.selected_free_machines(),
        ["pump", "comp"]
            .map(openflume_core::schema::BranchId::from)
            .to_vec(),
        "the pipe cannot sit on a shaft"
    );
    let mut h = ready(machines(false));
    h.state_mut().store.set_selection(Selection::Multi(vec![
        MultiItem::Branch("pump".into()),
        MultiItem::Branch("comp".into()),
    ]));
    h.run_steps(3);
    let buttons = h.query_all_by_label("Link on a new shaft").count();
    assert!(
        buttons >= 2,
        "the multi panel and the selection bar offer it ({buttons})"
    );
    click_label(&mut h, "Link on a new shaft");
    assert_eq!(members(&shafts(&h)[0]), ["pump", "comp"]);
}

#[test]
fn the_armed_tool_builds_a_shaft_click_by_click() {
    let mut h = ready(machines(false));
    show_parts(&mut h);
    click_label(&mut h, "Shaft");
    assert!(
        h.state().store.view.shaft_tool,
        "no machine selected: armed"
    );
    let (turb, pump, pipe) = (
        branch_mid(&mut h, "turb"),
        branch_mid(&mut h, "pump"),
        branch_mid(&mut h, "pipe"),
    );
    let depth = h.state().store.undo_depth();
    click_at(&mut h, turb);
    click_at(&mut h, pump);
    let made = shafts(&h);
    assert_eq!(made.len(), 1, "the second machine joins the first's shaft");
    assert_eq!(members(&made[0]), ["turb", "pump"]);
    assert_eq!(h.state().store.undo_depth(), depth + 2);
    // A pipe is refused, and changes nothing.
    click_at(&mut h, pipe);
    assert_eq!(shafts(&h), made);
    assert!(h.query_by_label_contains(NOT_A_MACHINE).is_some());
    // A machine already on the shaft is refused too.
    click_at(&mut h, turb);
    assert!(
        h.query_by_label_contains("Branch turb is already on shaft shaft1")
            .is_some()
    );
    h.key_press(Key::Escape);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(!h.state().store.view.shaft_tool);
}

#[test]
fn a_pump_gets_a_rated_speed_but_its_locked_rotor_fields_stay_empty() {
    let mut cfg = machines(false);
    if let BranchComponent::Pump { rated_speed, .. } = &mut cfg.branches[0].component {
        *rated_speed = None;
    }
    let mut store = store_with(cfg);
    let id = store.create_shaft(&["turb".into(), "pump".into()]).unwrap();
    let BranchComponent::Pump {
        rated_speed,
        locked_rotor_k,
        locked_rotor_area,
        ..
    } = &store.config().branches[0].component
    else {
        unreachable!()
    };
    assert_eq!(rated_speed, &Some(Param::Value(30000.0)));
    assert_eq!(
        (locked_rotor_k, locked_rotor_area),
        (&None, &None),
        "no invented numbers"
    );
    let issues = openflume_core::validate::validate_network(store.config());
    let message = issues
        .iter()
        .find(|m| {
            m.starts_with(&format!(
                "Pump pump on shaft {id} can stop. Set lockedRotorK"
            ))
        })
        .unwrap_or_else(|| panic!("{issues:?}"));
    assert!(
        message.contains("stopped rotor's loss coefficient"),
        "{message}"
    );
    assert!(
        message.contains("vendor data or a four-quadrant test"),
        "{message}"
    );
    assert_eq!(
        match_selection_from_error(message, store.config()),
        Some(Selection::Branch("pump".into())),
        "the issue is on the pump"
    );
    assert_eq!(
        match_field_from_error(message, store.config(), &Selection::Branch("pump".into())),
        Some("branch 'pump'.lockedRotorK".into())
    );
    assert!(store.jump_to_issue(message));
    assert_eq!(store.selection(), &Selection::Branch("pump".into()));
    assert_eq!(
        store.view.field_focus_request.as_deref(),
        Some("branch 'pump'.lockedRotorK")
    );
    assert!(
        openflume_app::state::shaft_ui::message_is_about(message, &id),
        "the shaft panel lists it too"
    );
    store.undo();
    let BranchComponent::Pump { rated_speed, .. } = &store.config().branches[0].component else {
        unreachable!()
    };
    assert_eq!(rated_speed, &None, "the same undo step");
}

#[test]
fn the_pumps_shaft_section_focuses_its_locked_rotor_field() {
    let mut h = ready(machines(true));
    h.state_mut()
        .store
        .set_selection(Selection::Branch("pump".into()));
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("Pump pump on shaft s1 can stop. Set lockedRotorK")
            .is_some()
    );
    click_label(&mut h, "Enter locked-rotor values");
    h.run_steps(3);
    let row = h.get_by_label("Locked-rotor K").rect();
    let field = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::TextInput)
        .find(|n| {
            n.rect().left() > row.right() - 1.0
                && (n.rect().center().y - row.center().y).abs() < 4.0
        })
        .expect("the Locked-rotor K field");
    assert!(field.is_focused(), "the field has focus");
    h.event(egui::Event::Text("12".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let BranchComponent::Pump { locked_rotor_k, .. } =
        &h.state().store.config().branches[0].component
    else {
        unreachable!()
    };
    assert_eq!(locked_rotor_k, &Some(Param::Value(12.0)));
}

#[test]
fn panel_edits_are_one_undo_step_each() {
    let mut h = ready(machines(true));
    h.state_mut()
        .store
        .set_selection(Selection::Shaft("s1".into()));
    h.run_steps(3);
    let depth = h.state().store.undo_depth();
    type_into(&mut h, "Inertia", "0.002");
    assert_eq!(
        shaft(h.state().store.config(), "s1").unwrap().inertia,
        Some(Param::Value(0.002))
    );
    type_into(&mut h, "Gear ratio pump", "2");
    assert_eq!(
        shaft(h.state().store.config(), "s1").unwrap().members[1].gear_ratio,
        Some(2.0)
    );
    type_formula(&mut h, "Motor torque", "(0.5 * 2)");
    assert_eq!(
        shaft(h.state().store.config(), "s1").unwrap().motor_torque,
        Some(Param::expr("(0.5 * 2)")),
        "rotor fields take formulas"
    );
    assert_eq!(h.state().store.undo_depth(), depth + 3);
    h.state_mut().store.undo();
    h.state_mut().store.undo();
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(
        shaft(h.state().store.config(), "s1"),
        machines(true).shafts.as_ref().unwrap().first()
    );
}

#[test]
fn members_are_added_and_removed_in_the_panel() {
    let mut h = ready(machines(true));
    h.state_mut()
        .store
        .set_selection(Selection::Shaft("s1".into()));
    h.run_steps(3);
    click_label(&mut h, "Take pump off the shaft");
    assert_eq!(members(&shafts(&h)[0]), ["turb"]);
    let mut store = store_with(machines(true));
    store.add_shaft_member("s1", "comp").unwrap();
    assert_eq!(
        members(shaft(store.config(), "s1").unwrap()),
        ["turb", "pump", "comp"]
    );
    assert_eq!(
        store.add_shaft_member("s1", "pipe"),
        Err(NOT_A_MACHINE.to_string())
    );
    assert_eq!(
        store.add_shaft_member("s1", "pump"),
        Err("Branch pump is already on shaft s1".to_string())
    );
}

#[test]
fn the_panel_reports_the_shafts_validation_messages() {
    let mut cfg = machines(true);
    cfg.shafts.as_mut().unwrap()[0].inertia = None;
    let mut h = ready(cfg);
    h.state_mut()
        .store
        .set_selection(Selection::Shaft("s1".into()));
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("Shaft s1 needs an inertia in a transient solve")
            .is_some()
    );
}

#[test]
fn delete_removes_the_selected_shaft_and_leaves_its_machines() {
    let mut h = ready(machines(true));
    let at = badge(&mut h, &["turb", "pump"]);
    click_at(&mut h, at);
    h.key_press(Key::Delete);
    h.run_steps(2);
    assert!(shafts(&h).is_empty());
    assert_eq!(h.state().store.config().branches.len(), 4);
    assert_eq!(h.state().store.selection(), &Selection::None);
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(shafts(&h).len(), 1);
}

#[test]
fn deleting_members_cascades_to_the_shaft() {
    let mut store = store_with(machines(true));
    store.set_selection(Selection::Branch("pump".into()));
    assert!(store.delete_selection());
    assert_eq!(members(shaft(store.config(), "s1").unwrap()), ["turb"]);
    // Removing the last member removes the shaft, in the same step.
    store.set_selection(Selection::Node("B3".into()));
    let depth = store.undo_depth();
    assert!(store.delete_selection());
    assert!(store.config().shafts.is_none());
    assert_eq!(store.undo_depth(), depth + 1);
    store.undo();
    assert_eq!(members(shaft(store.config(), "s1").unwrap()), ["turb"]);
    store.remove_branch("turb");
    assert!(store.config().shafts.is_none());
}

#[test]
fn duplicate_copy_and_paste_carry_shafts() {
    let mut store = store_with(machines(true));
    // A selected shaft duplicates with parallel copies of its machines.
    store.set_selection(Selection::Shaft("s1".into()));
    let counts = store.duplicate_selection().unwrap();
    assert_eq!((counts.shafts, counts.branches), (1, 2));
    let copy = store.config().shafts.as_ref().unwrap()[1].clone();
    assert_eq!(copy.label.as_deref(), Some("Turbopump copy"));
    assert_eq!(members(&copy), ["b1", "b2"]);
    let b1 = store
        .config()
        .branches
        .iter()
        .find(|b| b.id == "b1")
        .unwrap();
    assert_eq!((b1.from.as_str(), b1.to.as_str()), ("B3", "B4"));
    assert!(
        openflume_core::validate::validate_network(store.config())
            .iter()
            .all(|m| !m.contains("a machine sits on one shaft")),
        "no machine ends up on two shafts"
    );
    store.undo();

    // Duplicating nodes that carry every member duplicates the shaft.
    let all: Vec<_> = ["B1", "B2", "B3", "B4"].map(Into::into).to_vec();
    store.set_canvas_selection(all.clone());
    let counts = store.duplicate_selection().unwrap();
    assert_eq!(counts.shafts, 1);
    let copy = store.config().shafts.as_ref().unwrap()[1].clone();
    assert!(members(&copy).iter().all(|m| *m != "turb" && *m != "pump"));
    store.undo();
    // Half of a shaft's machines leave it behind.
    store.set_canvas_selection(["B1", "B2"].map(Into::into).to_vec());
    assert_eq!(store.duplicate_selection().unwrap().shafts, 0);
    store.undo();

    // Copy / paste through the clipboard text.
    store.set_canvas_selection(all);
    let clip = store.copy_selection().unwrap();
    assert_eq!(clip.shafts.len(), 1);
    let clip = ClipPayload::from_text(&clip.to_text()).unwrap();
    let depth = store.undo_depth();
    store.paste_clip(&clip).unwrap();
    assert_eq!(store.undo_depth(), depth + 1, "one undo step");
    let pasted = store.config().shafts.as_ref().unwrap()[1].clone();
    assert_eq!(pasted.id, "shaft1");
    let new_branches: Vec<String> = store
        .config()
        .branches
        .iter()
        .skip(4)
        .map(|b| b.id.to_string())
        .collect();
    assert!(
        members(&pasted)
            .iter()
            .all(|m| new_branches.iter().any(|b| b == m))
    );
    assert!(store.notice().ends_with(", 1 shaft"), "{}", store.notice());
}

#[test]
fn search_summary_outline_and_validation_find_shafts() {
    let cfg = machines(true);
    let jump = build_commands(&cfg, false)
        .into_iter()
        .find(|c| c.label.contains("Go to shaft s1"))
        .expect("the palette lists the shaft");
    assert_eq!(
        jump.action,
        CommandAction::Jump(Selection::Shaft("s1".into()))
    );
    let summary = summarize_entity(&cfg, EntityKind::Shaft, "s1", None).unwrap();
    assert_eq!(summary.subtitle, "Shaft");
    assert_eq!(summary.glyph, GlyphSpec::Shaft);
    assert!(
        summary
            .rows
            .iter()
            .any(|r| r.label == "Members" && r.value == "turb, pump")
    );
    assert!(
        summary
            .rows
            .iter()
            .any(|r| r.label == "Speed" && r.value.ends_with(" rpm"))
    );
    let pump = summarize_entity(&cfg, EntityKind::Branch, "pump", None).unwrap();
    assert!(
        pump.rows
            .iter()
            .any(|r| r.label == "Shaft" && r.value == "Turbopump")
    );
    assert_eq!(
        match_selection_from_error("Shaft s1 needs an inertia in a transient solve", &cfg),
        Some(Selection::Shaft("s1".into()))
    );
    let mut h = ready(cfg);
    h.state_mut()
        .set_left_tab(openflume_app::ui::app::LeftTab::Outline);
    h.run_steps(3);
    assert!(h.query_by_label_contains("Shafts").is_some());
    let row = h.get_by_label("Turbopump  ·  s1").rect().center();
    click_at(&mut h, row);
    assert_eq!(h.state().store.selection(), &Selection::Shaft("s1".into()));
}

#[test]
fn shaft_fields_are_sweep_targets() {
    let mut cfg = machines(true);
    let targets: Vec<SweepTarget> = list_sweep_targets(&cfg)
        .into_iter()
        .map(|d| d.target().clone())
        .filter(|t| matches!(t, SweepTarget::Shaft { .. }))
        .collect();
    assert_eq!(
        targets,
        ["speed", "inertia", "frictionTorque"]
            .map(|f| SweepTarget::shaft("s1", f))
            .to_vec(),
        "the fields the shaft sets"
    );
    let target = SweepTarget::shaft("s1", "inertia");
    let next = apply_sweep_value(&cfg, &target, &SweepValue::Number(0.001)).unwrap();
    assert_eq!(
        shaft(&next, "s1").unwrap().inertia,
        Some(Param::Value(0.001))
    );
    cfg.shafts.as_mut().unwrap()[0].inertia = Some(Param::expr("2 * 0.0001"));
    let err = resolve_sweep_target(&cfg, &target).unwrap_err();
    assert!(err.contains("bound to a formula"), "{err}");
}

#[test]
fn a_steady_spool_reports_its_balance_in_the_panel_channels_and_canvas() {
    let cfg = example("single-spool-gas-turbine-nasa-t-mats-maps");
    let out = solve(&cfg);
    let reading = shaft_reading(&out, "spool", None).expect("a steady shaft result");
    assert_eq!(reading.members.len(), 2);
    let net = reading.members.iter().map(|m| m.torque).sum::<f64>() + reading.motor_torque
        - reading.loss_torque;
    assert!((net - reading.net_torque).abs() < 1e-6 * reading.loss_torque.abs().max(1.0));
    let power: f64 = reading.members.iter().map(|m| m.power).sum();
    assert!(
        power.abs() <= 1e-6 * reading.members[0].power.abs() + 1.0,
        "turbine power drives the compressor: {power}"
    );
    let inventory = list_channels(&cfg, Some(&out));
    for (entity, id, field) in [
        (ChannelEntity::Shaft, "spool", ChannelField::ShaftSpeed),
        (ChannelEntity::Shaft, "spool", ChannelField::NetTorque),
        (ChannelEntity::Branch, "hpt", ChannelField::ShaftPower),
        (ChannelEntity::Branch, "hpc", ChannelField::ShaftPower),
    ] {
        assert!(
            inventory.iter().any(|d| d.channel.entity == entity
                && d.channel.id == id
                && d.channel.field == field),
            "{id} {field:?}"
        );
    }

    let mut h = ready(cfg);
    h.state_mut().store.set_result(Some(Arc::new(out)));
    h.state_mut()
        .store
        .set_selection(Selection::Shaft("spool".into()));
    h.run_steps(4);
    assert!(h.query_by_label("TORQUE BALANCE").is_some());
    for row in ["hpt power", "hpc power", "Net torque", "Losses"] {
        assert!(h.query_by_label(row).is_some(), "{row}");
    }
    assert!(
        h.query_by_label_contains("Speed (rpm)").is_some(),
        "the results section lists the shaft's channels"
    );
}

#[test]
fn a_transient_turbopump_records_member_torques() {
    let cfg = example("cold-gas-turbopump-startup");
    let out = solve(&cfg);
    let SolveOutput::Transient(t) = &out else {
        panic!("transient")
    };
    let h = &t.shafts.as_ref().unwrap()["turbopump"];
    assert_eq!(h.member_torques.len(), 2);
    assert!(h.member_torques.values().all(|v| v.len() == h.speed.len()));
    let first = shaft_reading(&out, "turbopump", Some(0)).unwrap();
    let last = shaft_reading(&out, "turbopump", None).unwrap();
    assert_eq!(first.step_label, " @ step 0");
    assert!(last.speed > first.speed, "the turbine spins the pump up");
    assert!(
        last.members.iter().any(|m| m.power > 0.0) && last.members.iter().any(|m| m.power < 0.0),
        "the turbine drives, the pump absorbs: {:?}",
        last.members
    );
    // The results JSON round-trips the new histories.
    let text = serde_json::to_string(t.as_ref()).unwrap();
    let back: openflume_core::schema::TransientResult = serde_json::from_str(&text).unwrap();
    assert_eq!(back.shafts.unwrap()["turbopump"].member_torques.len(), 2);
}

#[test]
fn shafts_round_trip_through_the_fn_text() {
    for slug in [
        "cold-gas-turbopump-startup",
        "single-spool-gas-turbine-nasa-t-mats-maps",
    ] {
        let text = openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .text;
        let cfg = parse_text(text).document.expect("the example parses");
        assert!(cfg.shafts.as_ref().is_some_and(|s| !s.is_empty()));
        let again = serialize_text(&cfg);
        assert_eq!(parse_text(&again).document.as_ref(), Some(&cfg), "{slug}");
    }
    // A shaft made and edited in the editor survives the text view, and an
    // edit of its text line comes back into the editor.
    let mut store = store_with(machines(false));
    let id = store.create_shaft(&["turb".into(), "comp".into()]).unwrap();
    store.set_shaft_gear_ratio(&id, "comp", Some(1.5));
    store.update_shaft(&id, |s| {
        s.label = Some("Spool \"A\"".into());
        s.motor_torque = Some(Param::expr("0.5 * 2"));
    });
    let text = store.model_text().to_string();
    assert!(text.contains("shafts: [{\"id\":\"shaft1\""), "{text}");
    assert_eq!(parse_text(&text).document.as_ref(), Some(store.config()));

    let mut store = store_with(example("cold-gas-turbopump-startup"));
    store.set_shaft_gear_ratio("turbopump", "pump", Some(1.5));
    let text = store
        .model_text()
        .replace("\"gearRatio\":1.5", "\"gearRatio\":2.5");
    assert!(store.set_model_text(&text));
    assert_eq!(
        shaft(store.config(), "turbopump").unwrap().members[1].gear_ratio,
        Some(2.5)
    );
}

#[test]
fn the_examples_open_with_their_shaft_selected() {
    for (slug, id) in [
        ("cold-gas-turbopump-startup", "turbopump"),
        ("single-spool-gas-turbine-nasa-t-mats-maps", "spool"),
    ] {
        let mut h = ready(example(slug));
        h.state_mut()
            .store
            .set_selection(Selection::Shaft(id.into()));
        h.run_steps(4);
        assert!(h.query_by_label("Inertia").is_some(), "{slug}");
        let drawn = h.state_mut().canvas_for_tests().drawn_edges().count();
        assert!(drawn > 0);
    }
}

/// Developer aid: `OPENFLUME_RENDER_DIR=… cargo test -p openflume-app --test
/// shafts_ui render` writes the turbopump with its shaft selected.
#[test]
fn render_the_turbopump_shaft() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let app = StudioApp::with_store(
        Box::new(TestPlatform::default()),
        store_with(example("cold-gas-turbopump-startup")),
    );
    let mut h = Harness::builder()
        .with_render_cursor(false)
        .with_size(egui::vec2(1360.0, 860.0))
        .build_eframe(|_cc| app);
    h.run_steps(4);
    h.render()
        .unwrap()
        .save(dir.join("shaft-idle.png"))
        .unwrap();
    h.state_mut()
        .store
        .set_selection(Selection::Shaft("turbopump".into()));
    h.run_steps(4);
    h.render()
        .unwrap()
        .save(dir.join("shaft-selected.png"))
        .unwrap();
}
