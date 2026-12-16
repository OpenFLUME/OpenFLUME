//! Regressions for functional bugs of the Setup pages (see
//! docs/dev/setup-forms-design.md, finding 8): each drives the real page
//! through `egui_kittest`.
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::store::{Store, parse_model_file};
use openflume_app::state::workspace::{AppTab, SettingsTab};
use openflume_app::ui::StudioApp;

fn harness(store: Store) -> Harness<'static, StudioApp> {
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn on_setup(store: &mut Store, tab: SettingsTab) {
    store.set_active_tab(AppTab::Config);
    store.set_settings_tab(tab);
}

/// A hand-edited file whose species arrays disagree in length (two names,
/// one molecular weight, one cp) loads, the Species page names the ragged
/// arrays, and removing or adding a species does not index out of bounds.
#[test]
fn a_ragged_species_file_is_reported_and_editable_without_a_panic() {
    let text = include_str!("../../../examples/tank-blowdown.fn").replacen(
        "fluid: {\"model\":\"idealGas\",\"preset\":\"air\"}",
        "fluid: {\"model\":\"idealGas\",\"preset\":\"air\"}\n\
         species: {\"names\":[\"N2\",\"O2\"],\"molecularWeights\":[0.028],\"cp\":[1040]}",
        1,
    );
    let config = parse_model_file(&text).expect("the crafted file decodes");
    assert_eq!(config.species.as_ref().unwrap().molecular_weights.len(), 1);
    let mut store = Store::in_memory();
    store.load_file(config);
    on_setup(&mut store, SettingsTab::Species);
    let mut h = harness(store);
    h.run_steps(3);
    h.get_by_label("species.names and species.molecularWeights must have the same length");
    h.get_by_label("species.cp must have the same length as species.names");
    // O2 is the species with no molecular weight and no cp
    h.get_by_label("Remove O2").click();
    h.run_steps(3);
    let sp = h.state().store.config().species.clone().unwrap();
    assert_eq!(sp.names, ["N2"]);
    assert_eq!(sp.molecular_weights, [0.028]);
    assert_eq!(sp.cp.as_deref(), Some(&[1040.0][..]));
    assert!(
        h.query_by_label("species.cp must have the same length as species.names")
            .is_none()
    );
    h.get_by_label("Add species").click();
    h.run_steps(3);
    let sp = h.state().store.config().species.clone().unwrap();
    assert_eq!(sp.names.len(), 2);
    assert_eq!(sp.molecular_weights.len(), 2);
    ok(&h.state().store);
}
