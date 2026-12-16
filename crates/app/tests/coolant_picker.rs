//! Setup → Fluids: the INCOMP coolant picker (`state::fluids_ui` helpers and
//! the egui card, through `egui_kittest`).
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::fluids_ui::*;
use openflume_app::state::store::Store;
use openflume_app::ui::setup::fluids;
use openflume_core::schema::{FluidModelKind, FluidParamValue};
use serde_json::json;

#[test]
fn a_fresh_coolant_spec_is_mpg_40_and_labels_canonically() {
    let s = spec_for_model(FluidModelKind::IncompCoolant);
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        json!({"model": "incompCoolant", "params": {"fluidName": "MPG", "concentration": 0.4}})
    );
    assert_eq!(fluid_spec_label(&s), "INCOMP::MPG[0.4]");
    assert!(coolant_spec_issues(&s).is_empty());
}

#[test]
fn search_lists_solutions_before_pure_fluids_and_hides_examples() {
    let all = coolant_rows("");
    assert_eq!(all.len(), 120);
    assert!(all.iter().all(|r| !r.name.starts_with("Example")));
    let first_pure = all.iter().position(|r| r.basis.is_none()).unwrap();
    assert!(all[..first_pure].iter().all(|r| r.basis.is_some()));
    assert!(all[first_pure..].iter().all(|r| r.basis.is_none()));
    let glycols = coolant_rows("propylene");
    assert!(glycols.iter().any(|r| r.name == "MPG"));
    assert!(glycols.iter().any(|r| r.name == "APG"));
    let mpg = glycols.iter().find(|r| r.name == "MPG").unwrap();
    assert_eq!(mpg.concentration_hint(), "mass fraction 0–0.6");
    let t66 = coolant_rows("therminol66");
    assert_eq!(t66.len(), 1);
    assert_eq!(t66[0].concentration_hint(), "pure fluid");
}

#[test]
fn picking_keeps_an_in_range_concentration_and_drops_it_for_pure_fluids() {
    let s = coolant_spec("MPG", Some(0.5));
    let meg = coolant_rows("")
        .into_iter()
        .find(|r| r.name == "MEG")
        .unwrap();
    let to_meg = pick_coolant(&s, &meg);
    assert_eq!(fluid_spec_label(&to_meg), "INCOMP::MEG[0.5]");
    let akf = coolant_rows("")
        .into_iter()
        .find(|r| r.name == "AKF")
        .unwrap();
    // AKF's range is 0.4–1 (volume): 0.5 stays.
    assert_eq!(
        fluid_spec_label(&pick_coolant(&s, &akf)),
        "INCOMP::AKF[0.5]"
    );
    let fre = coolant_rows("")
        .into_iter()
        .find(|r| r.name == "FRE")
        .unwrap();
    // FRE is 0.19–0.5 (mass): 0.6 is outside, the default 0.4 is inside.
    assert_eq!(
        fluid_spec_label(&pick_coolant(&coolant_spec("MEG", Some(0.6)), &fre)),
        "INCOMP::FRE[0.4]"
    );
    let t66 = coolant_rows("")
        .into_iter()
        .find(|r| r.name == "T66")
        .unwrap();
    let pure = pick_coolant(&s, &t66);
    assert!(!pure.params.as_ref().unwrap().contains_key("concentration"));
    assert_eq!(coolant_row_of(&pure).unwrap().name, "T66");
}

#[test]
fn issues_are_the_validation_messages_without_the_label() {
    let s = coolant_spec("MPG", Some(0.9));
    assert_eq!(
        coolant_spec_issues(&s),
        ["params.concentration 0.9 is outside the INCOMP::MPG fit range [0, 0.6] (mass fraction)"]
    );
}

fn harness(store: Store) -> Harness<'static, Store> {
    let mut h = Harness::builder()
        .with_size(egui::vec2(600.0, 900.0))
        .build_ui_state(
            |ui, store: &mut Store| {
                // The page's section headers name the theme's semibold
                // family: install the fonts first (they bind next pass),
                // as the app does.
                let id = egui::Id::new("theme-installed");
                if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
                    openflume_app::ui::theme::apply(ui.ctx());
                    ui.data_mut(|d| d.insert_temp(id, true));
                    return;
                }
                fluids::show(ui, store)
            },
            store,
        );
    h.run_steps(2);
    h
}

#[test]
fn the_card_shows_the_list_concentration_and_issues_and_persists_picks() {
    let mut c = cfg("Sanity: orifice hand-calc");
    c.fluid = coolant_spec("MPG", Some(0.9));
    let mut h = harness(Store::in_memory_with(c));
    h.get_by_label("Incompressible coolants (120)");
    h.get_by_label("Pure heat-transfer fluids");
    h.get_by_label("Concentration (mass fraction)");
    h.get_by_label(
        "params.concentration 0.9 is outside the INCOMP::MPG fit range [0, 0.6] (mass fraction)",
    );
    // A row near the top of the (scrolled) list: Antifrogen N, volume basis.
    h.get_by_label("AN — Antifrogen N, Ethylene Glycol").click();
    h.run_steps(2);
    let spec = h.state().config().fluid.clone();
    assert_eq!(spec.model, FluidModelKind::IncompCoolant);
    assert_eq!(
        spec.params.as_ref().unwrap()["fluidName"],
        FluidParamValue::Text("AN".into())
    );
    assert_eq!(
        spec.params.as_ref().unwrap()["concentration"],
        FluidParamValue::Number(0.4)
    );
    h.get_by_label("Concentration (volume fraction)");
}
