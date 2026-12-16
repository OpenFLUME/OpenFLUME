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

/// An empty Relaxation field means the solver's default, which is 1.0 for
/// steady and transient solves (`step_controls`, as `stepControls.ts`), not
/// the 0.9 new models are seeded with; the page says so.
#[test]
fn the_relaxation_help_states_the_solver_default() {
    use openflume_app::state::setup_summary::{
        DEFAULT_RELAXATION, relaxation_help, relaxation_placeholder,
    };
    use openflume_core::solver::step_controls::{steady_step_controls, transient_step_controls};
    let mut settings = cfg("t").settings;
    settings.relaxation = None;
    assert_eq!(
        steady_step_controls(&settings).relaxation,
        DEFAULT_RELAXATION
    );
    assert_eq!(
        transient_step_controls(&settings).relaxation,
        DEFAULT_RELAXATION
    );
    assert_eq!(relaxation_placeholder(), "1 (default)");
    assert!(relaxation_help().contains("Empty uses 1 (full steps) for steady and transient"));
    // new documents are seeded with 0.9, which the help mentions as such
    assert_eq!(Store::in_memory().config().settings.relaxation, Some(0.9));

    let mut store = store_with({
        let mut c = cfg("t");
        c.settings.relaxation = None;
        c
    });
    on_setup(&mut store, SettingsTab::Solver);
    let mut h = harness(store);
    h.run_steps(3);
    h.get_by_label(&relaxation_help());
    assert!(h.query_by_label("0.9 (default)").is_none());
}

/// Trust region is selectable in a transient model (whose default is line
/// search, so picking trust region must be stored), and picking the mode's
/// default stores nothing.  Both globalizations run in transient steps, as
/// in the TypeScript app (`transientStepControls`).
#[test]
fn a_transient_model_can_select_trust_region() {
    use openflume_core::schema::{Globalization, SolveMode};
    let mut store = store_with({
        let mut c = cfg("t");
        c.settings.mode = SolveMode::Transient;
        c.settings.dt = Some(0.1);
        c.settings.end_time = Some(1.0);
        c
    });
    on_setup(&mut store, SettingsTab::Solver);
    let mut h = harness(store);
    h.run_steps(3);
    h.get_by_label_contains("Newton strategy").click();
    h.run_steps(3);
    h.get_by_value("Line search (default)").scroll_to_me();
    h.run_steps(3);
    h.get_by_value("Line search (default)").click();
    h.run_steps(2);
    h.get_by_label("Trust region").click();
    h.run_steps(3);
    let glob = |h: &Harness<'static, StudioApp>| h.state().store.config().settings.globalization;
    assert_eq!(glob(&h), Some(Globalization::TrustRegion));
    h.get_by_value("Trust region").click();
    h.run_steps(2);
    h.get_by_label("Line search (default)").click();
    h.run_steps(3);
    assert_eq!(glob(&h), None);
}

/// The solver honours trust region in a transient real-fluid solve (the
/// only kind that uses it): a short run of the cryogenic vent example
/// completes with either globalization.
#[test]
fn a_transient_real_fluid_solve_runs_with_trust_region() {
    use openflume_core::schema::Globalization;
    let mut config = openflume_app::state::examples::example_by_slug(
        "extension-cryo-tank-vent-control-transient",
    )
    .unwrap()
    .load()
    .unwrap();
    config.settings.end_time = Some(1.0);
    for g in [Globalization::LineSearch, Globalization::TrustRegion] {
        config.settings.globalization = Some(g);
        let r = openflume_core::transient::solve_transient(&config, Default::default())
            .unwrap_or_else(|e| panic!("{g:?}: {e}"));
        assert!(r.converged, "{g:?} did not converge");
        assert!(r.times.last().is_some_and(|t| *t >= 1.0 - 1e-9), "{g:?}");
    }
}

/// The text field showing `value` (not its text run).
fn field<'h>(h: &'h Harness<'static, StudioApp>, value: &str) -> egui_kittest::Node<'h> {
    let v = value.to_string();
    h.get_by(move |n| {
        n.role() == egui::accesskit::Role::TextInput && n.value().as_deref() == Some(v.as_str())
    })
}

/// Replace the text of the field showing `value` and commit with `commit`.
fn retype(h: &mut Harness<'static, StudioApp>, value: &str, text: &str, commit: egui::Key) {
    field(h, value).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    if text.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        h.event(egui::Event::Text(text.to_string()));
    }
    h.run_steps(1);
    h.key_press(commit);
    h.run_steps(3);
}

/// An invalid number is never written to the model: the typed text stays in
/// the field with the reason underneath until a valid entry is committed,
/// and Escape reverts it.  (Before, -2 in dt or 1.5 in Relaxation silently
/// CLEARED the setting.)
#[test]
fn an_invalid_number_is_kept_shown_and_not_committed() {
    use openflume_core::schema::SolveMode;
    let mut store = store_with({
        let mut c = cfg("t");
        c.settings.mode = SolveMode::Transient;
        c.settings.dt = Some(0.0371);
        c.settings.end_time = Some(4.25);
        c.settings.relaxation = Some(0.77);
        c
    });
    on_setup(&mut store, SettingsTab::Solver);
    let mut h = harness(store);
    h.run_steps(3);
    let settings = |h: &Harness<'static, StudioApp>| h.state().store.config().settings.clone();

    retype(&mut h, "0.0371", "-2", egui::Key::Enter);
    assert_eq!(settings(&h).dt, Some(0.0371), "rejected, not cleared");
    field(&h, "-2");
    h.get_by_label("Must be greater than zero.");

    // Escape reverts the kept entry
    field(&h, "-2").click();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    field(&h, "0.0371");
    assert!(h.query_by_label("Must be greater than zero.").is_none());

    retype(&mut h, "0.0371", "abc", egui::Key::Enter);
    h.get_by_label("Enter a number.");
    assert_eq!(settings(&h).dt, Some(0.0371));
    retype(&mut h, "abc", "0.05", egui::Key::Enter);
    assert_eq!(settings(&h).dt, Some(0.05));
    assert!(h.query_by_label("Enter a number.").is_none());

    retype(&mut h, "0.77", "1.5", egui::Key::Enter);
    assert_eq!(settings(&h).relaxation, Some(0.77));
    h.get_by_label("Relaxation must be in (0, 1].");
    field(&h, "1.5");

    // clearing an optional field is a valid entry; a required one is not
    retype(&mut h, "4.25", "", egui::Key::Enter);
    assert_eq!(settings(&h).end_time, None);
    let tol = openflume_app::state::units::format_number(settings(&h).tolerance);
    retype(&mut h, &tol, "", egui::Key::Enter);
    h.get_by_label("A value is required.");
    assert_eq!(settings(&h).tolerance, cfg("t").settings.tolerance);
}

/// The same rules hold for every number field of the Setup pages: each
/// field's check, as the pages apply it.
#[test]
fn setup_number_checks_reject_out_of_range_entries() {
    use openflume_app::ui::form::{Number, positive};
    let p = Number::plain(Some(1.0), "").check(positive);
    assert_eq!(p.parse("2"), Ok(Some(2.0)));
    assert_eq!(p.parse(""), Ok(None));
    assert!(p.parse("0").is_err() && p.parse("-1").is_err());
    assert!(p.parse("1e400").is_err() && p.parse("x").is_err());
    let r = Number::plain(None, "").required();
    assert!(r.parse(" ").is_err());
    assert_eq!(r.parse(" 3 "), Ok(Some(3.0)));
}
