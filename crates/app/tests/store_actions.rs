//! Model-editing store actions (graph removal, duplicate, metadata/history,
//! selection sync, notes, simulation variants, reorder).  Run-history cases
//! belong to the results phase.  Every action is followed by the
//! store-invariant check.

mod common;

use common::*;
use openflume_app::state::selection::{MultiItem, Selection};
use openflume_app::state::store::{DuplicateCounts, Reorderable};
use openflume_core::schema::{Group, NodeId, Note, Param, SolveMode};
use openflume_core::variants::apply_variant;
use serde_json::json;

fn graph_store() -> openflume_app::state::store::Store {
    let mut config = cfg("Graph");
    let extra = decode(json!({
        "meta": { "name": "g", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [],
        "solidNodes": [{ "id": "S", "type": "solid", "x": 200, "y": 0, "temperature": 300, "mass": 1, "cp": 500 }],
        "conductors": [{ "id": "c1", "from": "A", "to": "S", "type": { "kind": "convection", "h": 10, "area": 1 } }],
        "groups": [{ "id": "g1", "label": "Group", "x": 0, "y": 0 }],
        "branches": []
    }));
    config.solid_nodes = extra.solid_nodes;
    config.conductors = extra.conductors;
    config.groups = extra.groups;
    store_with(config)
}

// ── graph removal invariants ────────────────────────────────────────────

#[test]
fn removing_a_fluid_node_also_removes_attached_conductors_and_their_selection() {
    let mut s = graph_store();
    s.set_selection(Selection::Conductor("c1".into()));
    s.remove_node("A");
    ok(&s);
    assert_eq!(s.config().conductors, Some(vec![]));
    assert_eq!(s.selection(), &Selection::None);
    assert!(
        s.config().branches.is_empty(),
        "branch b1 touched A and goes with it"
    );
}

#[test]
fn removing_a_solid_node_clears_an_attached_conductor_selection() {
    let mut s = graph_store();
    s.set_selection(Selection::Conductor("c1".into()));
    s.remove_solid_node("S");
    ok(&s);
    assert_eq!(s.config().conductors, Some(vec![]));
    assert_eq!(s.selection(), &Selection::None);
}

#[test]
fn removing_a_selected_group_clears_the_selection() {
    let mut s = graph_store();
    s.set_selection(Selection::Group("g1".into()));
    s.remove_group("g1");
    ok(&s);
    assert_eq!(s.selection(), &Selection::None);
}

// ── duplicate ───────────────────────────────────────────────────────────

#[test]
fn duplicates_selected_nodes_with_internal_edges_reminted_ids_offset_and_copy_labels() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    let res = s.duplicate_selection();
    ok(&s);
    assert_eq!(
        res,
        Some(DuplicateCounts {
            nodes: 2,
            branches: 1,
            conductors: 0,
            interfaces: 0,
            shafts: 0,
            tanks: 0
        })
    );
    let c = s.config();
    assert_eq!(c.nodes.len(), 4);
    assert_eq!(c.branches.len(), 2);
    let copy_a = c
        .nodes
        .iter()
        .find(|n| n.label.as_deref() == Some("In copy"))
        .expect("copy of A");
    let copy_b = c
        .nodes
        .iter()
        .find(|n| n.label.as_deref() == Some("Out copy"))
        .expect("copy of B");
    assert_eq!((copy_a.x, copy_a.y), (130.0, 130.0));
    assert_ne!(copy_a.id, "A");
    let copied = c.branches.iter().find(|b| b.id != "b1").unwrap();
    assert_eq!(copied.from, copy_a.id);
    assert_eq!(copied.to, copy_b.id);
    assert_eq!(copied.label.as_deref(), Some("Pipe copy"));
    let sel: std::collections::HashSet<&str> =
        s.canvas_selection().iter().map(NodeId::as_str).collect();
    assert_eq!(
        sel,
        [copy_a.id.as_str(), copy_b.id.as_str()]
            .into_iter()
            .collect()
    );
    assert_eq!(s.notice(), "Duplicated 2 nodes, 1 branch");
}

#[test]
fn partial_selections_do_not_duplicate_dangling_edges() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into()]);
    let res = s.duplicate_selection();
    ok(&s);
    assert_eq!(
        res,
        Some(DuplicateCounts {
            nodes: 1,
            branches: 0,
            conductors: 0,
            interfaces: 0,
            shafts: 0,
            tanks: 0
        })
    );
    assert_eq!(s.config().branches.len(), 1);
    // Exactly one created node also selects it in the inspector.
    assert!(matches!(s.selection(), Selection::Node(id) if id != "A"));
}

#[test]
fn a_single_selected_branch_duplicates_as_a_parallel_branch() {
    let mut s = store();
    s.set_selection(Selection::Branch("b1".into()));
    let res = s.duplicate_selection();
    ok(&s);
    assert_eq!(
        res,
        Some(DuplicateCounts {
            nodes: 0,
            branches: 1,
            conductors: 0,
            interfaces: 0,
            shafts: 0,
            tanks: 0
        })
    );
    let c = s.config();
    assert_eq!(c.branches.len(), 2);
    let dup = c.branches.iter().find(|b| b.id != "b1").unwrap();
    assert_eq!((dup.from.as_str(), dup.to.as_str()), ("A", "B"));
    assert_eq!(dup.component, c.branches[0].component);
    assert_eq!(s.selection(), &Selection::Branch(dup.id.clone()));
}

#[test]
fn duplicate_returns_none_when_nothing_is_selected() {
    let mut s = store();
    assert_eq!(s.duplicate_selection(), None);
    assert_eq!(s.config().nodes.len(), 2);
    assert_eq!(s.undo_depth(), 0);
}

#[test]
fn duplication_is_undoable() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    s.duplicate_selection();
    assert_eq!(s.config().nodes.len(), 4);
    s.undo();
    ok(&s);
    assert_eq!(s.config().nodes.len(), 2);
    assert_eq!(s.config().branches.len(), 1);
}

// ── maintainability regressions ─────────────────────────────────────────

#[test]
fn records_metadata_edits_in_history_and_invalidates_redo() {
    let mut s = store();
    s.update_meta_name("Renamed");
    assert_eq!(s.undo_depth(), 1);
    s.undo();
    ok(&s);
    assert_eq!(s.config().meta.name, "Test");
    assert_eq!(s.redo_depth(), 1);
    s.update_meta_name("Other");
    assert_eq!(s.redo_depth(), 0);
    s.undo();
    assert_eq!(s.config().meta.name, "Test");
}

#[test]
fn only_marks_the_exact_saved_config_clean() {
    let mut s = store();
    s.update_meta_name("Save me");
    let saving = s.save_snapshot();
    s.update_meta_name("Edited during save");
    s.mark_saved(saving);
    assert!(s.dirty());
    let snap = s.save_snapshot();
    s.mark_saved(snap);
    assert!(!s.dirty());
}

#[test]
fn an_identical_edit_burns_no_undo_slot_and_does_not_dirty_the_file() {
    let mut s = store();
    assert!(!s.update_meta_name("Test"));
    assert!(!s.update_node("A", |n| n.pressure = Some(Param::Value(2e5))));
    assert_eq!(s.undo_depth(), 0);
    assert!(!s.dirty());
}

#[test]
fn undo_history_is_capped_at_one_hundred_entries() {
    let mut s = store();
    for i in 0..105 {
        s.update_meta_name(&format!("name {i}"));
    }
    assert_eq!(s.undo_depth(), 100);
}

#[test]
fn applies_an_advanced_section_as_one_undoable_config_edit() {
    let mut s = store();
    let epoch = s.config_epoch();
    s.edit(|c| c.registers = Some([("gain".to_string(), 2.0)].into_iter().collect()));
    ok(&s);
    assert_eq!(s.config().registers.as_ref().unwrap()["gain"], 2.0);
    assert_eq!(s.config_epoch(), epoch);
    s.undo();
    assert!(s.config().registers.is_none());
}

#[test]
fn settings_edits_drop_cleared_keys_like_a_config_that_never_had_them() {
    let mut s = store();
    s.update_settings(|st| st.relaxation = Some(0.5));
    assert_eq!(s.config().settings.relaxation, Some(0.5));
    s.update_settings(|st| st.relaxation = None);
    assert!(!s.model_text().contains("relaxation"));
    s.update_settings(|st| st.mode = SolveMode::Transient);
    assert_eq!(s.config().settings.mode, SolveMode::Transient);
}

// ── selection synchronisation ───────────────────────────────────────────

#[test]
fn clears_stale_canvas_multi_selection_when_selecting_one_entity() {
    let mut s = store();
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    s.set_selection(Selection::Multi(vec![
        MultiItem::Node("A".into()),
        MultiItem::Node("B".into()),
    ]));
    assert_eq!(
        s.canvas_selection(),
        ["A", "B"],
        "a multi keeps the canvas selection"
    );

    s.set_selection(Selection::Node("A".into()));
    assert_eq!(s.selection(), &Selection::Node("A".into()));
    assert_eq!(s.canvas_selection(), ["A"]);

    s.set_selection(Selection::Branch("b1".into()));
    assert!(s.canvas_selection().is_empty());
}

#[test]
fn a_multi_selection_survives_while_any_member_survives_an_edit() {
    let mut s = store();
    s.set_selection(Selection::Multi(vec![
        MultiItem::Node("A".into()),
        MultiItem::Branch("b1".into()),
    ]));
    s.remove_node("A");
    // A and its branch b1 are both gone.
    assert_eq!(s.selection(), &Selection::None);
}

// ── notes ───────────────────────────────────────────────────────────────

fn note(id: &str, text: &str, x: f64, y: f64) -> Note {
    Note {
        id: id.into(),
        text: text.into(),
        x,
        y,
        width: None,
        height: None,
        group: None,
    }
}

#[test]
fn adds_edits_moves_and_removes_a_note_through_undoable_steps() {
    let mut s = store();
    s.add_note(note("NOTE1", "", 0.0, 0.0));
    assert_eq!(s.config().notes, Some(vec![note("NOTE1", "", 0.0, 0.0)]));

    s.update_note("NOTE1", |n| n.text = "Cd from Idelchik".into());
    s.update_note("NOTE1", |n| {
        n.x = 45.0;
        n.y = 90.0;
    });
    let n = &s.config().notes.as_ref().unwrap()[0];
    assert_eq!(
        (n.text.as_str(), n.x, n.y),
        ("Cd from Idelchik", 45.0, 90.0)
    );

    s.undo();
    let n = &s.config().notes.as_ref().unwrap()[0];
    assert_eq!((n.text.as_str(), n.x, n.y), ("Cd from Idelchik", 0.0, 0.0));

    s.remove_note("NOTE1");
    ok(&s);
    assert_eq!(s.config().notes, Some(vec![]));
}

#[test]
fn ignores_a_no_op_text_patch_so_a_keystroke_cannot_burn_an_undo_slot() {
    let mut s = store();
    s.add_note(note("NOTE1", "same", 0.0, 0.0));
    let depth = s.undo_depth();
    s.update_note("NOTE1", |n| n.text = "same".into());
    assert_eq!(s.undo_depth(), depth);
    s.update_note("missing", |n| n.text = "anything".into());
    assert_eq!(s.undo_depth(), depth);
}

#[test]
fn stores_an_explicit_size_on_resize_and_drops_it_again_when_cleared() {
    let mut s = store();
    s.add_note(note("NOTE1", "sized", 0.0, 0.0));
    let json = serde_json::to_value(&s.config().notes.as_ref().unwrap()[0]).unwrap();
    assert_eq!(
        json,
        json!({ "id": "NOTE1", "text": "sized", "x": 0.0, "y": 0.0 })
    );

    s.update_note("NOTE1", |n| {
        n.width = Some(240.0);
        n.height = Some(120.0);
    });
    assert_eq!(s.config().notes.as_ref().unwrap()[0].width, Some(240.0));

    s.update_note("NOTE1", |n| n.height = None);
    let json = serde_json::to_value(&s.config().notes.as_ref().unwrap()[0]).unwrap();
    assert!(
        json.get("height").is_none(),
        "cleared means absent, not null"
    );
    assert_eq!(json["width"], 240.0);

    s.undo();
    assert_eq!(s.config().notes.as_ref().unwrap()[0].height, Some(120.0));
}

#[test]
fn clears_the_selection_when_the_selected_note_is_removed() {
    let mut s = store();
    s.add_note(note("NOTE1", "note", 0.0, 0.0));
    s.set_selection(Selection::Note("NOTE1".into()));
    s.remove_note("NOTE1");
    assert_eq!(s.selection(), &Selection::None);
}

#[test]
fn notes_dirty_the_file_but_never_stale_a_displayed_result() {
    let mut s = store();
    assert!(!s.result_stale());
    s.add_note(note("NOTE1", "Reviewed 2026-08-17", 0.0, 0.0));
    s.update_note("NOTE1", |n| n.text = "Reviewed and signed off".into());
    assert!(!s.result_stale());
    assert!(s.dirty());
    // A real model edit must behave the opposite way.
    s.update_node("A", |n| n.pressure = Some(Param::Value(3e5)));
    assert!(s.result_stale());
}

#[test]
fn unpins_notes_from_a_dissolved_subnetwork_instead_of_leaving_a_dangling_reference() {
    let mut s = store();
    s.add_group(
        Group {
            id: "G1".into(),
            label: "Core".into(),
            x: 0.0,
            y: 0.0,
        },
        &[],
    );
    let mut pinned = note("NOTE1", "inside", 15.0, 15.0);
    pinned.group = Some("G1".into());
    s.add_note(pinned);
    s.remove_group("G1");
    ok(&s);
    assert_eq!(s.config().notes.as_ref().unwrap()[0].group, None);
    assert!(openflume_core::validate::references::validate_references(s.config()).is_empty());
}

// ── simulation variants ─────────────────────────────────────────────────

fn temp_of(s: &openflume_app::state::store::Store, node: usize) -> Option<Param> {
    s.config().nodes[node].temperature.clone()
}

#[test]
fn creates_a_variant_seeded_from_what_is_on_screen_and_activates_it() {
    let mut s = store();
    let id = s.create_variant("Cold day");
    ok(&s);
    assert_eq!(s.active_variant(), Some(id.as_str()));
    let variants = s.base().variants.as_ref().unwrap();
    assert_eq!(variants.len(), 1);
    assert_eq!(variants[0].name, "Cold day");
    // Seeded from an unmodified Base, so it starts with no patch at all.
    assert!(variants[0].patch.is_none());
}

#[test]
fn routes_edits_into_the_active_variant_leaving_the_base_untouched() {
    let mut s = store();
    let id = s.create_variant("Cold day");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    ok(&s);

    assert_eq!(
        temp_of(&s, 0),
        Some(Param::Value(250.0)),
        "what you see is the variant"
    );
    assert_eq!(
        s.base().nodes[0].temperature,
        Some(Param::Value(300.0)),
        "the base still says 300"
    );
    let patch = s.base().variants.as_ref().unwrap()[0]
        .patch
        .clone()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&patch).unwrap(),
        json!({ "nodes": { "A": { "temperature": 250.0 } } })
    );

    s.set_active_variant(None);
    ok(&s);
    assert_eq!(temp_of(&s, 0), Some(Param::Value(300.0)));
    s.set_active_variant(Some(&id));
    assert_eq!(temp_of(&s, 0), Some(Param::Value(250.0)));
}

#[test]
fn records_non_entity_document_edits_made_while_a_variant_is_active() {
    // These edits must reach the patch, or they vanish on the next variant
    // switch or reload.
    let mut s = store();
    let id = s.create_variant("V");
    s.add_note(note("n1", "assumption", 0.0, 0.0));
    s.set_named_fluid(
        "coolant",
        serde_json::from_value(json!({ "model": "idealGas", "preset": "air" })).unwrap(),
    );
    s.update_species(Some(
        serde_json::from_value(json!({ "names": ["N2"], "molecularWeights": [0.028] })).unwrap(),
    ));
    ok(&s);

    let patch = s.base().variants.as_ref().unwrap()[0]
        .patch
        .clone()
        .unwrap();
    let fields = serde_json::to_value(&patch).unwrap()["fields"].clone();
    assert_eq!(fields["notes"][0]["id"], "n1");
    assert_eq!(fields["fluids"]["coolant"]["model"], "idealGas");
    assert_eq!(fields["species"]["names"][0], "N2");
    assert!(s.base().notes.is_none());
    assert!(s.base().fluids.is_none());

    s.set_active_variant(None);
    assert!(s.config().notes.is_none());
    s.set_active_variant(Some(&id));
    assert_eq!(s.config().notes.as_ref().unwrap().len(), 1);
    assert!(s.config().fluids.as_ref().unwrap().contains_key("coolant"));
    assert_eq!(s.config().species.as_ref().unwrap().names, ["N2"]);
}

#[test]
fn routes_a_rename_to_the_file_even_while_a_variant_is_active() {
    let mut s = store();
    s.create_variant("V");
    s.update_meta_name("Renamed");
    ok(&s);
    assert_eq!(s.base().meta.name, "Renamed");
    assert_eq!(s.config().meta.name, "Renamed");
    assert!(s.base().variants.as_ref().unwrap()[0].patch.is_none());
}

#[test]
fn keeps_the_displayed_config_equal_to_the_resolved_file() {
    let mut s = store();
    let id = s.create_variant("V");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    s.add_note(note("n1", "x", 0.0, 0.0));
    let spec = s
        .base()
        .variants
        .as_ref()
        .unwrap()
        .iter()
        .find(|v| v.id == id)
        .unwrap();
    assert_eq!(s.config(), &apply_variant(s.base(), Some(spec)).unwrap());
}

#[test]
fn propagates_base_edits_into_variants_that_do_not_override_them() {
    let mut s = store();
    let id = s.create_variant("V");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    s.set_active_variant(None);
    s.update_node("B", |n| n.pressure = Some(Param::Value(5e4)));
    ok(&s);
    s.set_active_variant(Some(&id));
    assert_eq!(s.config().nodes[1].pressure, Some(Param::Value(5e4)));
    assert_eq!(temp_of(&s, 0), Some(Param::Value(250.0)));
}

#[test]
fn writes_variants_into_the_fn_text_so_they_travel_with_the_model() {
    let mut s = store();
    s.create_variant("Cold day");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    assert!(s.model_text().contains("variants: "));
    assert!(s.model_text().contains("\"Cold day\""));
    let node_line = s
        .model_text()
        .lines()
        .find(|l| l.starts_with("node \"A\""))
        .unwrap();
    assert!(node_line.contains("\"temperature\":300"), "{node_line}");
}

#[test]
fn undo_restores_both_the_file_and_the_active_variant() {
    let mut s = store();
    let id = s.create_variant("V");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    s.undo();
    ok(&s);
    assert_eq!(temp_of(&s, 0), Some(Param::Value(300.0)));
    assert_eq!(s.active_variant(), Some(id.as_str()));
    s.undo();
    ok(&s);
    assert!(s.base().variants.is_none());
    assert_eq!(s.active_variant(), None);
}

#[test]
fn switching_variants_is_not_an_edit_but_refits_the_canvas() {
    let mut s = store();
    let id = s.create_variant("V");
    let (depth, epoch, token) = (
        s.undo_depth(),
        s.config_epoch(),
        s.document_token().to_string(),
    );
    s.set_active_variant(None);
    s.set_active_variant(Some(&id));
    s.set_active_variant(Some(&id)); // same id: no-op
    s.set_active_variant(Some("ghost")); // unknown: no-op
    assert_eq!(s.undo_depth(), depth);
    assert_eq!(s.config_epoch(), epoch + 2);
    assert_eq!(s.document_token(), token);
}

#[test]
fn mints_a_new_document_token_on_wholesale_replacement_but_not_on_edits_or_variant_switches() {
    let mut s = store();
    let before = s.document_token().to_string();
    let id = s.create_variant("V");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    s.set_active_variant(None);
    s.set_active_variant(Some(&id));
    assert_eq!(s.document_token(), before);
    s.new_network();
    assert_ne!(s.document_token(), before);
}

#[test]
fn deleting_a_variant_falls_back_to_base_and_drops_the_empty_list() {
    let mut s = store();
    let id = s.create_variant("V");
    s.delete_variant(&id);
    ok(&s);
    assert_eq!(s.active_variant(), None);
    assert!(s.base().variants.is_none());
    assert!(!s.delete_variant("ghost"));
}

#[test]
fn renames_and_duplicates_variants() {
    let mut s = store();
    let id = s.create_variant("V");
    assert!(s.rename_variant(&id, "  Renamed  "));
    assert!(
        !s.rename_variant(&id, "Renamed"),
        "unchanged names are ignored"
    );
    assert!(!s.rename_variant(&id, "   "), "empty names are ignored");
    assert_eq!(s.base().variants.as_ref().unwrap()[0].name, "Renamed");

    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    let copy = s.duplicate_variant(Some(&id));
    ok(&s);
    assert_eq!(s.base().variants.as_ref().unwrap().len(), 2);
    assert_eq!(s.active_variant(), Some(copy.as_str()));
    assert_eq!(s.variant(&copy).unwrap().name, "Renamed copy");
    assert_eq!(temp_of(&s, 0), Some(Param::Value(250.0)));
    // The copy is independent: editing it leaves the original alone.
    s.update_node("A", |n| n.temperature = Some(Param::Value(200.0)));
    s.set_active_variant(Some(&id));
    assert_eq!(temp_of(&s, 0), Some(Param::Value(250.0)));
}

#[test]
fn creating_a_variant_while_another_is_active_branches_from_that_variant() {
    let mut s = store();
    s.create_variant("First");
    s.update_node("A", |n| n.temperature = Some(Param::Value(250.0)));
    let second = s.create_variant("Second");
    ok(&s);
    assert_eq!(s.active_variant(), Some(second.as_str()));
    assert_eq!(temp_of(&s, 0), Some(Param::Value(250.0)));
    assert_eq!(s.base().nodes[0].temperature, Some(Param::Value(300.0)));
}

#[test]
fn loading_a_different_model_clears_variants_and_session_state() {
    let mut s = store();
    s.create_variant("V");
    s.set_selection(Selection::Node("A".into()));
    s.load_file(cfg("Other model"));
    ok(&s);
    assert_eq!(s.active_variant(), None);
    assert!(s.base().variants.is_none());
    assert_eq!(s.config().meta.name, "Other model");
    assert_eq!(s.selection(), &Selection::None);
    assert!(!s.dirty());
    assert!(
        s.can_undo(),
        "loading is an undo step (decision: kept, see README)"
    );
}

// ── reorder ─────────────────────────────────────────────────────────────

fn ids(s: &openflume_app::state::store::Store) -> Vec<String> {
    s.config().nodes.iter().map(|n| n.id.to_string()).collect()
}

#[test]
fn moves_an_element_within_its_array_and_is_undoable() {
    let mut s = store();
    assert_eq!(ids(&s), ["A", "B"]);
    s.reorder_entity(Reorderable::Node, 0, 1);
    ok(&s);
    assert_eq!(ids(&s), ["B", "A"]);
    s.undo();
    assert_eq!(ids(&s), ["A", "B"]);
}

#[test]
fn reorder_marks_the_file_dirty_but_never_stales_results() {
    let mut s = store();
    assert!(!s.result_stale());
    s.reorder_entity(Reorderable::Node, 0, 1);
    assert!(s.dirty());
    assert!(!s.result_stale());
}

#[test]
fn reorder_round_trips_through_the_fn_text_in_the_new_order() {
    let mut s = store();
    s.reorder_entity(Reorderable::Node, 0, 1);
    let lines: Vec<&str> = s
        .model_text()
        .lines()
        .filter(|l| l.starts_with("node "))
        .collect();
    assert!(lines[0].contains("\"B\""));
    assert!(lines[1].contains("\"A\""));
}

#[test]
fn ignores_out_of_range_and_no_op_moves() {
    let mut s = store();
    let depth = s.undo_depth();
    assert!(!s.reorder_entity(Reorderable::Node, 0, 0));
    assert!(!s.reorder_entity(Reorderable::Node, 0, 5));
    assert!(!s.reorder_entity(Reorderable::Conductor, 0, 1));
    assert_eq!(ids(&s), ["A", "B"]);
    assert_eq!(s.undo_depth(), depth);
}

// ── named fluids, species, groups ───────────────────────────────────────

#[test]
fn renaming_a_named_fluid_retargets_nodes_in_one_undoable_edit() {
    let mut s = store();
    let air: openflume_core::schema::FluidSpec =
        serde_json::from_value(json!({ "model": "idealGas", "preset": "air" })).unwrap();
    s.set_named_fluid("fluid2", air);
    s.update_node("A", |n| n.fluid = Some("fluid2".into()));
    let depth = s.undo_depth();
    assert!(s.rename_named_fluid("fluid2", "coolant"));
    assert_eq!(s.undo_depth(), depth + 1);
    assert_eq!(s.config().nodes[0].fluid.as_deref(), Some("coolant"));
    assert!(!s.rename_named_fluid("coolant", "coolant"));
    assert!(!s.rename_named_fluid("ghost", "x"));
    s.remove_named_fluid("coolant");
    ok(&s);
    assert!(
        s.config().fluids.is_none(),
        "deleting the last entry removes the map"
    );
    assert_eq!(
        s.config().nodes[0].fluid,
        None,
        "referencing nodes fall back to the default"
    );
}

#[test]
fn removing_the_last_species_cleans_up_node_mass_fractions() {
    let mut s = store();
    s.update_species(Some(
        serde_json::from_value(
            json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032] }),
        )
        .unwrap(),
    ));
    s.update_node("A", |n| {
        n.mass_fractions = Some(
            [("N2".to_string(), 0.8), ("O2".to_string(), 0.2)]
                .into_iter()
                .collect(),
        )
    });
    s.update_species(Some(
        serde_json::from_value(json!({ "names": ["N2"], "molecularWeights": [0.028] })).unwrap(),
    ));
    assert_eq!(
        s.config().nodes[0].mass_fractions.as_ref().unwrap().len(),
        1
    );
    s.update_species(None);
    ok(&s);
    assert!(s.config().species.is_none());
    assert!(s.config().nodes[0].mass_fractions.is_none());
}

#[test]
fn creates_a_subnetwork_from_two_ungrouped_nodes_and_ungroup_keeps_positions() {
    let mut s = store();
    assert!(
        s.create_subnetwork().is_none(),
        "needs at least two selected members"
    );
    s.set_canvas_selection(vec!["A".into(), "B".into()]);
    let gid = s.create_subnetwork().expect("two ungrouped members");
    ok(&s);
    assert_eq!(s.config().nodes[0].group.as_deref(), Some(gid.as_str()));
    assert_eq!(s.selection(), &Selection::Group(gid.clone()));
    assert_eq!(s.notice(), "Subnetwork 1 created with 2 members");
    s.open_group_tab(&gid);
    let (x, y) = (s.config().nodes[0].x, s.config().nodes[0].y);
    s.remove_group(&gid);
    assert_eq!(s.config().nodes[0].group, None);
    assert_eq!((s.config().nodes[0].x, s.config().nodes[0].y), (x, y));
    assert!(
        s.view.open_group_tabs.is_empty(),
        "removing a group closes its tab"
    );
}

#[test]
fn placing_nodes_uses_the_canvas_defaults_and_unique_ids() {
    use openflume_app::state::store::Placement;
    use openflume_core::schema::{NodeKind, SolidKind};
    let mut s = store();
    let n = s.place_fluid_node(NodeKind::Internal, Placement::Pointer(200.0, 200.0), None);
    let b = s.place_fluid_node(NodeKind::Boundary, Placement::Free(0.0, 0.0), None);
    let w = s.place_solid_node(SolidKind::Solid, Placement::Pointer(10.0, 10.0), None);
    let amb = s.place_solid_node(SolidKind::Ambient, Placement::Pointer(10.0, 10.0), None);
    ok(&s);
    assert_eq!(
        (n.as_str(), b.as_str(), w.as_str(), amb.as_str()),
        ("N1", "B1", "S1", "A1")
    );
    let node = s.config().nodes.iter().find(|x| x.id == "N1").unwrap();
    assert_eq!(node.volume, Some(Param::Value(0.1)));
    assert_eq!(node.pressure, Some(Param::Value(101325.0)));
    assert_eq!(node.temperature, Some(Param::Value(293.0)));
    // Pointer placement centres the 22 px glyph on the nearest grid point:
    // round(200 / 15) * 15 = 195, minus half the glyph.
    assert_eq!((node.x, node.y), (184.0, 184.0));
}

// ── shared snapshots ───────────────────────────────────────────────────

/// The UI takes `config_arc` every frame: without an edit it is the same
/// allocation (no copy), an edit installs a new one, and the snapshot taken
/// before the edit still shows the model as it was.
#[test]
fn config_snapshots_are_shared_until_an_edit() {
    let mut s = store();
    let a = s.config_arc();
    let b = s.config_arc();
    assert!(std::sync::Arc::ptr_eq(&a, &b), "no copy per frame");
    let before = a.meta.name.clone();
    assert!(s.update_meta_name("Renamed"));
    let c = s.config_arc();
    assert!(
        !std::sync::Arc::ptr_eq(&a, &c),
        "an edit installs a new snapshot"
    );
    assert_eq!(a.meta.name, before, "the old snapshot is unchanged");
    assert_eq!(c.meta.name, "Renamed");
    s.undo();
    assert_eq!(s.config().meta.name, before);
    s.redo();
    assert_eq!(s.config().meta.name, "Renamed");
    ok(&s);
}
