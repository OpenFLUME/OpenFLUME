//! Port of `junctionUi.test.tsx`: the reacting-junction store actions, the node
//! inspector's junction editor (through `egui_kittest`) and the junction results
//! readout (the pure reader plus its on-screen form).
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::junction_ui::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;
use openflume_core::schema::{
    CombustionPropellants, JunctionConfig, JunctionInletConfig, JunctionModelConfig, NetworkConfig,
};
use serde_json::{Value, json};

/// Feed tanks + chamber + exhaust: the minimal shape a junction wants.
fn base_config() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "junction-ui", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100,
                      "kineticEnergy": true },
        "fluid": { "model": "idealGas",
                   "params": { "R": 363.6, "gamma": 1.127, "mu": 0.000106, "cp": 3236 } },
        "fluids": {
            "gas": { "model": "idealGas",
                     "params": { "R": 363.6, "gamma": 1.127, "mu": 0.000106, "cp": 3236 } },
            "lox": { "model": "incompressible", "params": { "rho": 1141, "mu": 0.000195, "cp": 1700 } },
            "rp1": { "model": "incompressible", "params": { "rho": 810, "mu": 0.0017, "cp": 2000 } }
        },
        "nodes": [
            { "id": "loxTank", "type": "boundary", "x": 0, "y": 0, "pressure": 1.3e6,
              "temperature": 90, "fluid": "lox" },
            { "id": "fuelTank", "type": "boundary", "x": 0, "y": 100, "pressure": 1.3e6,
              "temperature": 300, "fluid": "rp1" },
            { "id": "chamber", "type": "internal", "x": 100, "y": 50, "pressure": 1e6,
              "temperature": 3200, "fluid": "gas" },
            { "id": "exhaust", "type": "boundary", "x": 200, "y": 50, "pressure": 1e5,
              "temperature": 2000, "fluid": "gas" }
        ],
        "branches": [
            { "id": "oxIn", "from": "loxTank", "to": "chamber",
              "component": { "type": "orifice", "area": 3.2e-5, "cd": 0.65 } },
            { "id": "fuelIn", "from": "fuelTank", "to": "chamber",
              "component": { "type": "orifice", "area": 1.5e-5, "cd": 0.65 } },
            { "id": "out", "from": "chamber", "to": "exhaust",
              "component": { "type": "pipe", "length": 0.1, "diameter": 0.02,
                             "roughness": 0, "frictionFactor": 0.02 } }
        ]
    }))
}

fn test_junction() -> JunctionConfig {
    JunctionConfig {
        id: "chamberCombustor".into(),
        label: None,
        node: "chamber".into(),
        inlets: vec![
            JunctionInletConfig {
                branch: "oxIn".into(),
                role: "oxidizer".into(),
            },
            JunctionInletConfig {
                branch: "fuelIn".into(),
                role: "fuel".into(),
            },
        ],
        model: JunctionModelConfig::CeaTable {
            propellants: CombustionPropellants::LoxRp1,
            efficiency: Some(0.94),
        },
        product_fluid: "gas".into(),
    }
}

fn with_junction() -> NetworkConfig {
    let mut c = base_config();
    c.junctions = Some(vec![test_junction()]);
    c
}

// ── store actions ──────────────────────────────────────────────────────────

#[test]
fn upsert_adds_a_junction_as_one_undoable_text_synced_edit() {
    let mut s = store_with(base_config());
    assert!(s.upsert_junction(test_junction()));

    assert_eq!(s.config().junctions.as_ref().unwrap().len(), 1);
    assert_eq!(s.config().junctions.as_ref().unwrap()[0].node, "chamber");
    assert_eq!(s.undo_depth(), 1);
    assert!(s.text_is_canonical());
    assert!(s.model_text().contains("junctions"));
    ok(&s);

    s.undo();
    assert!(s.config().junctions.is_none());
    ok(&s);
}

#[test]
fn upsert_replaces_the_junction_keyed_by_the_same_node() {
    let mut s = store_with(with_junction());
    let mut j = test_junction();
    j.model = JunctionModelConfig::CeaTable {
        propellants: CombustionPropellants::LoxRp1,
        efficiency: Some(0.88),
    };
    s.upsert_junction(j);
    let junctions = s.config().junctions.as_ref().unwrap();
    assert_eq!(junctions.len(), 1);
    assert_eq!(
        junctions[0].model,
        JunctionModelConfig::CeaTable {
            propellants: CombustionPropellants::LoxRp1,
            efficiency: Some(0.88)
        }
    );
}

#[test]
fn upsert_ignores_a_junction_whose_node_does_not_exist() {
    let mut s = store_with(base_config());
    let mut j = test_junction();
    j.node = "missing".into();
    assert!(!s.upsert_junction(j));
    assert!(s.config().junctions.is_none());
    assert_eq!(s.undo_depth(), 0);
}

#[test]
fn remove_drops_the_entry_and_the_emptied_field() {
    let mut s = store_with(with_junction());
    assert!(s.remove_junction("chamber"));
    assert!(s.config().junctions.is_none());
    assert!(s.text_is_canonical());
    assert_eq!(s.undo_depth(), 1);
    ok(&s);
}

#[test]
fn remove_is_a_no_op_with_no_undo_step_when_absent() {
    let mut s = store_with(base_config());
    assert!(!s.remove_junction("chamber"));
    assert_eq!(s.undo_depth(), 0);
}

// ── the editor's decisions ─────────────────────────────────────────────────

#[test]
fn offers_only_idealgas_named_fluids_as_the_product_fluid() {
    assert_eq!(product_fluid_choices(&base_config()), vec!["gas"]);
}

#[test]
fn a_junction_cannot_be_declared_without_a_named_idealgas_fluid() {
    let mut c = base_config();
    c.fluids.as_mut().unwrap().shift_remove("gas");
    assert!(!can_declare_junction(&c));
    assert_eq!(new_junction(&c, "chamber"), None);
    assert!(can_declare_junction(&base_config()));
}

#[test]
fn the_toggle_creates_a_junction_with_a_unique_id_the_node_fluid_and_no_inlets() {
    let c = base_config();
    let j = new_junction(&c, "chamber").unwrap();
    assert_eq!(j.id, "chamberCombustor");
    assert_eq!(j.node, "chamber");
    assert_eq!(j.product_fluid, "gas"); // the node's own idealGas fluid
    assert!(j.inlets.is_empty()); // which feed carries which role is the user's call
    assert_eq!(
        j.model,
        JunctionModelConfig::CeaTable {
            propellants: CombustionPropellants::LoxRp1,
            efficiency: None
        }
    );
    // A taken id gets a numeric suffix.
    let mut taken = base_config();
    taken.junctions = Some(vec![JunctionConfig {
        node: "exhaust".into(),
        ..test_junction()
    }]);
    assert_eq!(
        new_junction(&taken, "chamber").unwrap().id,
        "chamberCombustor2"
    );
}

#[test]
fn only_inbound_branches_are_role_candidates_and_a_role_can_be_cleared() {
    let c = with_junction();
    let inbound = inbound_branches(&c, "chamber");
    assert_eq!(
        inbound
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        vec!["oxIn", "fuelIn"]
    );
    let j = test_junction();
    let swapped = with_role(&j, "oxIn", Some("fuel"));
    assert_eq!(
        swapped
            .inlets
            .iter()
            .find(|i| i.branch == "oxIn")
            .unwrap()
            .role,
        "fuel"
    );
    let cleared = with_role(&j, "oxIn", None);
    assert!(!cleared.inlets.iter().any(|i| i.branch == "oxIn"));
    assert_eq!(cleared.inlets.len(), 1);
}

// ── the inspector editor ───────────────────────────────────────────────────

fn harness(config: NetworkConfig, selected: &str) -> Harness<'static, StudioApp> {
    let mut store = Store::in_memory_with(config);
    store.set_selection(Selection::Node(selected.into()));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 1100.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            StudioApp::with_store(Box::new(TestPlatform::default()), store),
        );
    h.run_steps(3);
    h
}

#[test]
fn the_toggle_is_offered_on_internal_nodes_only() {
    let h = harness(base_config(), "chamber");
    h.get_by_label("Reacting junction (combustor)");
    let h = harness(base_config(), "exhaust");
    assert_eq!(
        h.query_all_by_label("Reacting junction (combustor)")
            .count(),
        0
    );
}

#[test]
fn the_editor_fields_stay_hidden_until_the_node_is_declared_a_junction() {
    let h = harness(base_config(), "chamber");
    assert_eq!(h.query_all_by_label("Propellants").count(), 0);
    assert_eq!(h.query_all_by_label("Product Fluid").count(), 0);
    assert_eq!(h.query_all_by_label("Thermochemistry Model").count(), 0);
}

#[test]
fn clicking_the_toggle_declares_and_unticking_removes_the_junction() {
    let mut h = harness(base_config(), "chamber");
    h.get_by_label("Reacting junction (combustor)").click();
    h.run_steps(3);
    let j = h.state().store.config().junctions.clone().unwrap();
    assert_eq!(j[0].id, "chamberCombustor");
    assert!(h.state().store.config().junctions.is_some());
    // The editor appears.
    h.get_by_label("Propellants");
    h.get_by_label("Product Fluid");
    h.get_by_label("Reacting junction (combustor)").click();
    h.run_steps(3);
    assert!(h.state().store.config().junctions.is_none());
}

#[test]
fn renders_the_full_editor_for_a_declared_junction() {
    let h = harness(with_junction(), "chamber");
    h.get_by_label("Thermochemistry Model");
    h.get_by_value("NASA CEA equilibrium table");
    h.get_by_label("Propellants");
    h.get_by_value("lox-rp1");
    h.get_by_label_contains("Efficiency");
    h.get_by_label("Product Fluid");
    // One role select per inbound branch; the outflow is not a candidate.
    // (each branch id is also an outline row, so the role select is the second.)
    let plain = harness(base_config(), "chamber");
    for id in ["oxIn", "fuelIn", "out"] {
        let extra = usize::from(id != "out");
        assert_eq!(
            h.query_all_by_label(id).count(),
            plain.query_all_by_label(id).count() + extra,
            "{id}"
        );
    }
    assert!(h.query_all_by_value("gas").count() >= 2); // the node fluid and the product fluid
    assert_eq!(h.query_all_by_value("oxidizer").count(), 1);
    assert_eq!(h.query_all_by_value("fuel").count(), 1);
}

// ── results ────────────────────────────────────────────────────────────────

fn steady_with_junction(clamped_of: bool) -> SolveOutput {
    SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 12, "residual": 1e-10,
            "junctions": { "chamberCombustor": {
                "pc": 1.02e6, "productTemperature": 3196,
                "mdotByRole": { "oxidizer": 0.9, "fuel": 0.36 }, "mdotTotal": 1.26, "of": 2.5,
                "gas": { "T0": 3400, "mw": 0.0221, "R": 376.2, "gamma": 1.18, "cp": 2470,
                         "mu": 9.8e-5, "cstar": 1750 },
                "clampedPc": false, "clampedOf": clamped_of } },
            "nodes": { "chamber": { "pressure": 1.02e6, "temperature": 3196, "density": 0.8 } },
            "branches": {}
        }))
        .unwrap(),
    ))
}

/// A transient junction summary trajectory with three steps whose O/F is distinct
/// at each index, so time-step selection can be pinned by value.
fn transient_with_junction() -> SolveOutput {
    let v: Value = json!({
        "converged": true,
        "times": [0, 0.01, 0.02],
        "junctions": { "chamberCombustor": {
            "pc": [8e5, 9.5e5, 1.02e6],
            "productTemperature": [3000, 3100, 3196],
            "mdotByRole": { "oxidizer": [0.7, 0.8, 0.9], "fuel": [0.28, 0.32, 0.36] },
            "mdotTotal": [0.98, 1.12, 1.26],
            "of": [2.1, 2.3, 2.5],
            "gas": { "T0": [3200, 3300, 3400], "mw": [0.0221, 0.0221, 0.0221],
                     "R": [376.2, 376.2, 376.2], "gamma": [1.18, 1.18, 1.18],
                     "cp": [2470, 2470, 2470], "mu": [9.6e-5, 9.7e-5, 9.8e-5],
                     "cstar": [1700, 1725, 1750] },
            "clampedPc": [false, false, false], "clampedOf": [false, false, false] } },
        "nodes": { "chamber": { "pressure": [8e5, 9.5e5, 1.02e6],
                                "temperature": [3000, 3100, 3196], "density": [0.6, 0.7, 0.8] } },
        "branches": {}
    });
    SolveOutput::Transient(Box::new(serde_json::from_value(v).unwrap()))
}

#[test]
fn reads_nothing_before_a_solve_for_a_non_junction_or_a_foreign_id() {
    assert_eq!(
        junction_reading(&steady_with_junction(false), "nope", None),
        None
    );
    // A result without the junctions block (nothing solved with one).
    let plain = SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 1, "residual": 0,
            "nodes": {}, "branches": {}
        }))
        .unwrap(),
    ));
    assert_eq!(junction_reading(&plain, "chamberCombustor", None), None);
}

#[test]
fn reads_the_steady_summary_pc_of_per_role_mdot_and_cea_gas_state() {
    let r = junction_reading(&steady_with_junction(false), "chamberCombustor", None).unwrap();
    assert_eq!(r.step_label, "");
    let s = r.summary;
    assert_eq!(s.pc, 1.02e6);
    assert_eq!(s.of, Some(2.5));
    assert_eq!(s.mdot_by_role["oxidizer"], 0.9);
    assert_eq!(s.mdot_by_role["fuel"], 0.36);
    assert_eq!(s.gas.t0, 3400.0);
    assert!(!s.clamped_pc && !s.clamped_of);
    let clamped = junction_reading(&steady_with_junction(true), "chamberCombustor", None).unwrap();
    assert!(clamped.summary.clamped_of);
}

#[test]
fn indexes_a_transient_junction_history_by_the_selected_time_step() {
    let t = transient_with_junction();
    let at0 = junction_reading(&t, "chamberCombustor", Some(0)).unwrap();
    assert_eq!(at0.step_label, " @ step 0");
    assert_eq!(at0.summary.of, Some(2.1));

    let last = junction_reading(&t, "chamberCombustor", None).unwrap();
    assert_eq!(last.step_label, "");
    assert_eq!(last.summary.of, Some(2.5));
    // An index past the end reads the last step (the label keeps the index).
    let past = junction_reading(&t, "chamberCombustor", Some(9)).unwrap();
    assert_eq!(past.summary.of, Some(2.5));
}

#[test]
fn the_inspector_shows_the_junction_summary_and_flags_a_clamped_result() {
    let mut h = harness(with_junction(), "chamber");
    // Nothing solved yet: no summary.
    assert_eq!(h.query_all_by_label_contains("JUNCTION SUMMARY").count(), 0);
    h.state_mut()
        .store
        .set_result(Some(std::sync::Arc::new(steady_with_junction(false))));
    h.run_steps(3);
    h.get_by_label_contains("JUNCTION SUMMARY");
    h.get_by_label("Chamber pressure (Pc)");
    h.get_by_label("O/F");
    h.get_by_label("mdot (oxidizer)");
    h.get_by_label("mdot (fuel)");
    h.get_by_label("Adiabatic T0 (CEA)");
    assert_eq!(h.query_all_by_label("clamped").count(), 0);

    h.state_mut()
        .store
        .set_result(Some(std::sync::Arc::new(steady_with_junction(true))));
    h.run_steps(3);
    h.get_by_label("clamped");
    let _ = AppTab::Editor;
}
