//! Moving-boundary interfaces on the canvas: hover, selection, the property
//! panel, creation from the Parts panel, delete, duplicate, copy / paste,
//! undo, search, sweeps and the `.fn` text round trip.
mod common;

use common::*;
use egui::{Key, Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::entity_summary::{GlyphSpec, summarize_entity};
use openflume_app::state::palette::{CommandAction, build_commands};
use openflume_app::state::selection::{EntityKind, MultiItem, Selection};
use openflume_app::state::store::Store;
use openflume_app::state::sweep::targets::{
    apply_sweep_value, list_sweep_targets, resolve_sweep_target,
};
use openflume_app::state::sweep::types::{SweepTarget, SweepValue};
use openflume_app::state::validation::match_selection_from_error;
use openflume_app::ui::StudioApp;
use openflume_app::ui::canvas::Hit;
use openflume_core::schema::{Interface, InterfaceKind, NetworkConfig};
use openflume_core::text::{parse_text, serialize_text};
use serde_json::json;

type H = Harness<'static, StudioApp>;

/// A supply feeding chamber N1, and N1 coupled to the sealed chamber N2 by
/// the piston `i1` (when `with_piston`).
fn chambers(with_piston: bool) -> NetworkConfig {
    let mut v = json!({
        "meta": { "name": "Chambers", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1,
                      "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 100, "y": 200, "pressure": 2e5, "temperature": 293, "label": "B1" },
            { "id": "N1", "type": "internal", "x": 300, "y": 200, "pressure": 1e5, "temperature": 293, "volume": 0.01, "label": "N1" },
            { "id": "N2", "type": "internal", "x": 600, "y": 200, "pressure": 1e5, "temperature": 293, "volume": 0.01, "label": "N2" }
        ],
        "branches": [
            { "id": "P1", "from": "B1", "to": "N1", "label": "P1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    });
    if with_piston {
        v["interfaces"] = json!([
            { "id": "i1", "type": "piston", "from": "N1", "to": "N2", "label": "Piston A",
              "area": 0.005, "mass": 0.3, "frictionForce": 20,
              "minPosition": 0, "maxPosition": 0.1 }
        ]);
    }
    decode(v)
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

fn interface<'a>(cfg: &'a NetworkConfig, id: &str) -> Option<&'a Interface> {
    cfg.interfaces.iter().flatten().find(|i| i.id == id)
}

fn interfaces(h: &H) -> Vec<Interface> {
    h.state()
        .store
        .config()
        .interfaces
        .clone()
        .unwrap_or_default()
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

/// The middle of the interface's run between N1 and N2.
fn interface_mid(h: &mut H) -> Pos2 {
    let a = node_screen(h, "N1");
    let b = node_screen(h, "N2");
    a + (b - a) * 0.5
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

/// The Parts panel row labelled `label` (the leftmost match).
fn click_part(h: &mut H, label: &str) {
    let at = h
        .query_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("no part {label}"))
        .center();
    click_at(h, at);
}

/// Type `text` into the inspector field of the row labelled `label` and
/// commit.  (An optional field's placeholder takes the place of its row
/// label in the accessibility tree, so the field is found beside the label.)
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

fn show_parts(h: &mut H) {
    h.state_mut()
        .set_left_tab(openflume_app::ui::app::LeftTab::Parts);
    h.run_steps(3);
}

#[test]
fn hovering_an_interface_highlights_it_and_a_click_selects_it() {
    let mut h = ready(chambers(true));
    let mid = interface_mid(&mut h);
    h.hover_at(mid);
    h.run_steps(2);
    assert_eq!(
        h.state_mut().canvas_for_tests().hovered(),
        Some(&Hit::Interface("i1".into()))
    );
    click_at(&mut h, mid);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Interface("i1".into())
    );
    assert!(
        h.query_by_label_contains("Interface · Piston A").is_some(),
        "the property panel is titled for the interface"
    );
    for field in ["Area", "Mass", "Seal friction", "Lower stop", "Upper stop"] {
        assert!(h.query_by_label(field).is_some(), "the panel shows {field}");
    }
    assert!(
        h.query_by_label("Pressure difference held").is_none(),
        "a piston has no diaphragm ΔP"
    );
}

#[test]
fn shift_click_adds_an_interface_to_a_multi_selection() {
    let mut h = ready(chambers(true));
    let n1 = node_screen(&mut h, "N1");
    click_at(&mut h, n1);
    let mid = interface_mid(&mut h);
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    h.hover_at(mid);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: mid,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::SHIFT,
        });
        h.step();
    }
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
    assert_eq!(
        h.state().store.selection(),
        &Selection::Multi(vec![
            MultiItem::Node("N1".into()),
            MultiItem::Interface("i1".into())
        ])
    );
    assert!(h.query_by_label_contains("1 interface(s)").is_some());
}

#[test]
fn editing_a_field_in_the_panel_is_one_undo_step() {
    let mut h = ready(chambers(true));
    h.state_mut()
        .store
        .set_selection(Selection::Interface("i1".into()));
    h.run_steps(3);
    let depth = h.state().store.undo_depth();
    type_into(&mut h, "Mass", "2.5");
    let cfg = h.state().store.config().clone();
    assert_eq!(interface(&cfg, "i1").unwrap().mass, Some(2.5));
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    h.state_mut().store.undo();
    h.run_steps(2);
    let cfg = h.state().store.config().clone();
    assert_eq!(interface(&cfg, "i1").unwrap().mass, Some(0.3));
}

#[test]
fn the_panel_reports_the_interfaces_validation_messages() {
    let mut cfg = chambers(true);
    let itf = &mut cfg.interfaces.as_mut().unwrap()[0];
    itf.max_position = 10.0; // sweeps 0.05 m³ out of a 0.01 m³ chamber
    let mut h = ready(cfg);
    h.state_mut()
        .store
        .set_selection(Selection::Interface("i1".into()));
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("Interface i1: node N2 volume must stay positive")
            .is_some()
    );
}

#[test]
fn changing_the_type_keeps_the_shared_fields_and_drops_the_rest() {
    let mut store = store_with(chambers(true));
    assert!(store.set_interface_type("i1", InterfaceKind::Bellows));
    let itf = interface(store.config(), "i1").unwrap().clone();
    assert_eq!(itf.kind, InterfaceKind::Bellows);
    assert_eq!((itf.area, itf.mass), (0.005, Some(0.3)));
    assert_eq!(itf.friction_force, None, "a bellows has no seal friction");
    assert!(
        itf.spring_rate.is_some_and(|k| k > 0.0),
        "a bellows needs a positive spring rate"
    );
    assert_eq!(itf.label.as_deref(), Some("Piston A"));
    assert!(store.set_interface_type("i1", InterfaceKind::Diaphragm));
    let itf = interface(store.config(), "i1").unwrap();
    assert_eq!((itf.mass, itf.spring_rate), (None, None));
    assert!(
        openflume_core::validate::interfaces::validate_interfaces(store.config()).is_empty(),
        "every retyped interface stays valid"
    );
}

#[test]
fn a_piston_from_parts_connects_two_fluid_nodes_click_then_click() {
    let mut h = ready(chambers(false));
    show_parts(&mut h);
    click_part(&mut h, "Piston");
    assert_eq!(
        h.state().store.view.interface_tool,
        Some(InterfaceKind::Piston)
    );
    let depth = h.state().store.undo_depth();
    let n1 = node_screen(&mut h, "N1");
    let n2 = node_screen(&mut h, "N2");
    click_at(&mut h, n1);
    click_at(&mut h, n2);
    let made = interfaces(&h);
    assert_eq!(made.len(), 1);
    let itf = &made[0];
    assert_eq!(
        (itf.kind, itf.from.as_str(), itf.to.as_str()),
        (InterfaceKind::Piston, "N1", "N2")
    );
    assert_eq!(
        h.state().store.selection(),
        &Selection::Interface(itf.id.clone())
    );
    assert_eq!(h.state().store.undo_depth(), depth + 1);
    assert!(
        openflume_core::validate::interfaces::validate_interfaces(h.state().store.config())
            .is_empty(),
        "the defaults are a valid interface"
    );
    // The tool stays armed; Escape releases it.
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert_eq!(h.state().store.view.interface_tool, None);
    // Undo removes it, redo brings it back.
    h.state_mut().store.undo();
    h.run_steps(2);
    assert!(interfaces(&h).is_empty());
    h.state_mut().store.redo();
    h.run_steps(2);
    assert_eq!(interfaces(&h).len(), 1);
}

#[test]
fn an_armed_interface_refuses_a_thermal_endpoint() {
    let mut cfg = chambers(false);
    cfg.solid_nodes = Some(vec![openflume_app::state::store::blank_solid_node(
        "S1",
        openflume_core::schema::SolidKind::Solid,
        300.0,
        400.0,
    )]);
    let mut store = store_with(cfg);
    assert_eq!(
        store.connect_interface("N1", "S1", InterfaceKind::Bellows),
        Err("Interfaces can connect only fluid nodes".to_string())
    );
    assert_eq!(
        store.connect_interface("N1", "N1", InterfaceKind::Bellows),
        Err("An interface requires two different fluid nodes".to_string())
    );
    assert!(store.config().interfaces.is_none());
}

#[test]
fn a_port_drag_with_a_diaphragm_armed_creates_a_diaphragm() {
    let mut h = ready(chambers(false));
    h.state_mut()
        .store
        .set_interface_tool(Some(InterfaceKind::Diaphragm));
    h.run_steps(2);
    // N1's right port: half the node plus the port offset.
    let n1 = node_screen(&mut h, "N1");
    let n2 = node_screen(&mut h, "N2");
    let zoom = h.state_mut().canvas_for_tests().view_for(None).zoom;
    let half = openflume_app::state::canvas_geometry::fluid_node_size(
        openflume_core::schema::NodeKind::Internal,
    ) as f32
        * zoom
        / 2.0;
    let port = n1 + egui::vec2(half + 9.0, 0.0);
    h.hover_at(port);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: port,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=8 {
        h.hover_at(port + (n2 - port) * (i as f32 / 8.0));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: n2,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(4);
    let made = interfaces(&h);
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0].kind, InterfaceKind::Diaphragm);
    assert_eq!(
        h.state().store.config().branches.len(),
        1,
        "no extra branch"
    );
}

#[test]
fn delete_removes_the_selected_interface_and_undo_restores_it() {
    let mut h = ready(chambers(true));
    let mid = interface_mid(&mut h);
    click_at(&mut h, mid);
    h.key_press(Key::Delete);
    h.run_steps(2);
    assert!(interfaces(&h).is_empty());
    assert_eq!(h.state().store.config().nodes.len(), 3, "the chambers stay");
    assert_eq!(h.state().store.selection(), &Selection::None);
    h.state_mut().store.undo();
    h.run_steps(2);
    assert_eq!(interfaces(&h).len(), 1);
}

#[test]
fn deleting_a_chamber_deletes_its_interface() {
    let mut store = store_with(chambers(true));
    store.set_selection(Selection::Node("N2".into()));
    assert!(store.delete_selection());
    assert!(store.config().interfaces.iter().flatten().next().is_none());
}

#[test]
fn duplicate_copy_and_paste_carry_interfaces() {
    let mut store = store_with(chambers(true));
    // One selected interface duplicates in parallel.
    store.set_selection(Selection::Interface("i1".into()));
    let counts = store.duplicate_selection().unwrap();
    assert_eq!(counts.interfaces, 1);
    let dup = store.config().interfaces.as_ref().unwrap()[1].clone();
    assert_eq!(
        (dup.from.as_str(), dup.to.as_str(), dup.label.as_deref()),
        ("N1", "N2", Some("Piston A copy"))
    );
    store.undo();

    // Duplicating both chambers duplicates the interface between them.
    store.set_canvas_selection(vec!["N1".into(), "N2".into()]);
    let counts = store.duplicate_selection().unwrap();
    assert_eq!((counts.nodes, counts.interfaces), (2, 1));
    let cfg = store.config().clone();
    let copy = &cfg.interfaces.as_ref().unwrap()[1];
    let copies: Vec<&str> = store
        .canvas_selection()
        .iter()
        .map(|n| n.as_str())
        .collect();
    assert!(copies.contains(&copy.from.as_str()) && copies.contains(&copy.to.as_str()));
    store.undo();

    // Copy / paste through the clipboard text.
    store.set_canvas_selection(vec!["N1".into(), "N2".into()]);
    store.set_selection(Selection::Multi(vec![
        MultiItem::Node("N1".into()),
        MultiItem::Node("N2".into()),
    ]));
    let clip = store.copy_selection().unwrap();
    assert_eq!(clip.interfaces.len(), 1);
    let clip = openflume_app::state::store::ClipPayload::from_text(&clip.to_text()).unwrap();
    let depth = store.undo_depth();
    store.paste_clip(&clip).unwrap();
    assert_eq!(store.undo_depth(), depth + 1, "one undo step");
    let cfg = store.config().clone();
    let pasted = &cfg.interfaces.as_ref().unwrap()[1];
    assert_ne!(pasted.id, "i1");
    let new_nodes: Vec<&str> = store
        .canvas_selection()
        .iter()
        .map(|n| n.as_str())
        .collect();
    assert!(new_nodes.contains(&pasted.from.as_str()) && new_nodes.contains(&pasted.to.as_str()));
    assert_eq!(store.notice(), "Pasted 2 nodes, 1 interface");
    // A copy of one chamber alone leaves the interface behind.
    store.set_selection(Selection::Node("N1".into()));
    assert!(store.copy_selection().unwrap().interfaces.is_empty());
}

#[test]
fn search_summary_and_validation_find_interfaces() {
    let cfg = chambers(true);
    let jump = build_commands(&cfg, false)
        .into_iter()
        .find(|c| c.label.contains("Go to interface i1"))
        .expect("the palette lists the interface");
    assert_eq!(
        jump.action,
        CommandAction::Jump(Selection::Interface("i1".into()))
    );
    let summary = summarize_entity(&cfg, EntityKind::Interface, "i1", None).unwrap();
    assert_eq!(summary.subtitle, "Piston");
    assert_eq!(
        summary.glyph,
        GlyphSpec::Interface {
            kind: "piston".into()
        }
    );
    assert!(
        summary
            .rows
            .iter()
            .any(|r| r.label == "From → to" && r.value == "N1 → N2")
    );
    assert!(
        summary
            .rows
            .iter()
            .any(|r| r.label == "Mass" && r.value == "0.3 kg")
    );
    assert_eq!(
        match_selection_from_error(
            "Interface i1 needs minPosition < maxPosition with initialPosition between them",
            &cfg
        ),
        Some(Selection::Interface("i1".into()))
    );
}

#[test]
fn interface_fields_are_sweep_targets() {
    let cfg = chambers(true);
    let targets: Vec<SweepTarget> = list_sweep_targets(&cfg)
        .into_iter()
        .map(|d| d.target().clone())
        .filter(|t| matches!(t, SweepTarget::Interface { .. }))
        .collect();
    assert_eq!(
        targets,
        ["area", "mass", "frictionForce"]
            .map(|f| SweepTarget::interface("i1", f))
            .to_vec(),
        "only the fields the interface sets"
    );
    let target = SweepTarget::interface("i1", "mass");
    assert!(resolve_sweep_target(&cfg, &target).is_ok());
    let next = apply_sweep_value(&cfg, &target, &SweepValue::Number(1.5)).unwrap();
    assert_eq!(interface(&next, "i1").unwrap().mass, Some(1.5));
    assert!(resolve_sweep_target(&cfg, &SweepTarget::interface("i1", "minPosition")).is_err());
}

#[test]
fn interfaces_round_trip_through_the_fn_text() {
    for slug in ["piston-tank-blowdown", "water-hammer-accumulator"] {
        let example = openflume_app::state::examples::example_by_slug(slug).unwrap();
        let cfg = parse_text(example.text)
            .document
            .expect("the example parses");
        assert!(cfg.interfaces.as_ref().is_some_and(|i| !i.is_empty()));
        let text = serialize_text(&cfg);
        assert_eq!(parse_text(&text).document.as_ref(), Some(&cfg), "{slug}");
        assert_eq!(serialize_text(&parse_text(&text).document.unwrap()), text);
    }
    // An interface made and edited in the editor survives the text view.
    let mut store = store_with(chambers(false));
    let id = store
        .connect_interface("N1", "N2", InterfaceKind::Bellows)
        .unwrap();
    store.update_interface(id.as_str(), |i| {
        i.damping = Some(12.5);
        i.label = Some("Bellows \"B\"".into());
    });
    let text = store.model_text().to_string();
    assert!(text.contains("interface \"i1\": \"N1\" -> \"N2\" bellows data:"));
    assert_eq!(parse_text(&text).document.as_ref(), Some(store.config()));
    assert!(store.set_model_text(&text));
    assert_eq!(interface(store.config(), "i1").unwrap().damping, Some(12.5));
}

#[test]
fn the_examples_open_with_their_interface_selected_without_a_panic() {
    for slug in ["piston-tank-blowdown", "water-hammer-accumulator"] {
        let example = openflume_app::state::examples::example_by_slug(slug).unwrap();
        let cfg = parse_text(example.text).document.unwrap();
        let id = cfg.interfaces.as_ref().unwrap()[0].id.clone();
        let mut h = ready(cfg);
        h.state_mut().store.set_selection(Selection::Interface(id));
        h.run_steps(4);
        assert!(h.query_by_label("Upper stop").is_some(), "{slug}");
    }
}
