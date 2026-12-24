//! The results dock and the automatic colouring through `egui_kittest`: what a
//! Run shows on the Model tab without another click.
mod common;

use common::*;
use egui::accesskit::Toggled;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use openflume_app::state::channels::ChannelField;
use openflume_app::state::color_data::ColorQuantity;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|_cc| app)
}

fn app_for(slug: &str) -> StudioApp {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

fn run(h: &mut Harness<'static, StudioApp>) {
    h.get_by_label("Run").click();
    h.run_steps(4);
}

fn chip_on(h: &Harness<'static, StudioApp>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(Toggled::True)
        || h.get_by_label(label).accesskit_node().is_selected() == Some(true)
}

#[test]
fn a_steady_run_opens_the_dock_with_tables_and_colours_by_pressure() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    assert!(
        h.query_by_label("Collapse results").is_none(),
        "no dock before a run"
    );
    assert_eq!(h.state().store.results().color_by, None);
    run(&mut h);
    assert_eq!(
        h.state().store.view.active_tab,
        AppTab::Editor,
        "Run stays on the Model tab"
    );
    h.get_by_label("Collapse results");
    // the compact table row of the junction, with its solved pressure
    h.get_by_label_contains("Junction: P (kPa) 283.9");
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Pressure.into()),
        "Run colors the canvas by pressure"
    );
    assert!(chip_on(&h, "Color by Pressure"));
}

#[test]
fn clicking_a_table_row_selects_its_element() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label_contains("Pipe 2: Flow (kg/s)").click();
    h.run_steps(3);
    assert_eq!(*h.state().store.selection(), Selection::Branch("b2".into()));
    let row = h.get_by_label_contains("Pipe 2: Flow (kg/s)");
    let node = row.accesskit_node();
    assert!(
        node.toggled() == Some(Toggled::True) || node.is_selected() == Some(true),
        "the selected element's row is highlighted"
    );
}

#[test]
fn collapsing_the_dock_survives_later_runs_in_the_session() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Collapse results").click();
    h.run_steps(3);
    assert!(h.state().store.results().dock_collapsed);
    assert!(h.query_by_label("Collapse results").is_none());
    h.get_by_label("Show results");
    run(&mut h);
    assert!(
        h.query_by_label("Collapse results").is_none(),
        "a second Run keeps the dock collapsed"
    );
    // a new document is the same session
    h.state_mut()
        .store
        .load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Collapse results").is_none());
    h.get_by_label("Show results").click();
    h.run_steps(3);
    h.get_by_label("Collapse results");
    assert!(!h.state().store.results().dock_collapsed);
}

#[test]
fn clicking_a_colour_chip_recolours_and_the_choice_survives_the_next_run() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Color by Mass flow").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Mdot.into())
    );
    assert!(chip_on(&h, "Color by Mass flow"));
    assert!(!chip_on(&h, "Color by Pressure"));
    h.get_by_label("Color by ΔP").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::DP.into())
    );
    run(&mut h);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::DP.into()),
        "the user's choice wins over Run's default"
    );
}

#[test]
fn the_quality_chip_is_offered_only_for_a_two_phase_result() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Color by Quality").is_none());
    let mut h = harness(app_for("cryogenic-line-cooldown"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Color by Quality").click();
    h.run_steps(3);
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Quality.into())
    );
}

#[test]
fn the_colour_range_sliders_sit_behind_the_range_toggle() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    assert!(h.query_by_label("Scale minimum").is_none());
    h.get_by_label("Color range").click();
    h.run_steps(3);
    h.get_by_label("Scale minimum");
    h.get_by_label("Scale maximum");
}

#[test]
fn the_open_dock_goes_idle() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label("Collapse results");
    std::thread::sleep(std::time::Duration::from_millis(400));
    let frames = h.try_run().expect("the app goes idle with the dock open");
    assert!(frames <= 10, "{frames} frames");
}

// ── quantity views ──────────────────────────────────────────────────────

fn active_plot(h: &Harness<'static, StudioApp>) -> openflume_app::state::result_plots::ResultPlot {
    let r = h.state().store.results();
    r.plots
        .iter()
        .find(|p| Some(&p.id) == r.active_plot_id.as_ref())
        .cloned()
        .expect("an active view")
}

#[test]
fn a_transient_run_plots_the_default_series_with_no_clicks() {
    use egui::accesskit::Role;
    use openflume_app::state::result_plots::{PlotKind, QuantityView};
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(3);
    let p = active_plot(&h);
    assert_eq!(p.kind, PlotKind::Quantity(QuantityView::Pressure));
    assert!(p.auto);
    // the rule's pick is a legend item; the constant ambient is a boundary
    // reference, not a series (and outside the tank's range, so not drawn)
    h.get_by_role_and_label(Role::CheckBox, "Tank");
    assert!(h.query_by_label_contains("(boundary)").is_none());
    h.get_by_label_contains("Auto: ");
    // the views replace the plot tabs
    for v in ["Pressure", "Temperature", "Mass flow", "Profile"] {
        assert!(
            h.query_all_by_role_and_label(Role::Button, v).count()
                + h.query_all_by_label(v).count()
                > 0,
            "{v}"
        );
    }
    assert!(
        h.query_by_label("Quality").is_none(),
        "single-phase: no Quality view"
    );
}

#[test]
fn the_chilldown_opens_on_temperature_and_colours_by_it() {
    use egui::accesskit::Role;
    use openflume_app::state::result_plots::{PlotKind, QuantityView};
    let mut h = harness(app_for("cryogenic-line-cooldown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(3);
    assert_eq!(
        active_plot(&h).kind,
        PlotKind::Quantity(QuantityView::Temperature)
    );
    assert_eq!(
        h.state().store.results().color_by,
        Some(ChannelField::Temperature.into()),
        "the color follows the opening view"
    );
    for wall in ["Wall 1", "Wall 6", "Wall 11", "Wall 15", "Wall 20"] {
        h.get_by_role_and_label(Role::CheckBox, wall);
    }
}

#[test]
fn switching_views_keeps_each_views_edits() {
    use openflume_app::state::result_plots::{PlotKind, QuantityView};
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(3);
    // remove the rule's pick from the pressure view: the view is now the user's
    h.get_by_label("Remove Tank from this view").click();
    h.run_steps(3);
    let p = active_plot(&h);
    assert!(!p.auto && p.channels.is_empty());
    h.get_by_label("Reset to auto");
    // switch to Temperature and back
    h.get_by_label("Temperature").click();
    h.run_steps(3);
    assert_eq!(
        active_plot(&h).kind,
        PlotKind::Quantity(QuantityView::Temperature)
    );
    h.get_by_label("Pressure").click();
    h.run_steps(3);
    let back = active_plot(&h);
    assert_eq!(back.kind, PlotKind::Quantity(QuantityView::Pressure));
    assert!(!back.auto, "the edit survived the switch");
    h.get_by_label("Reset to auto").click();
    h.run_steps(3);
    assert!(active_plot(&h).auto);
    // a chosen view survives the next run
    h.get_by_label("Mass flow").click();
    h.run_steps(2);
    run(&mut h);
    assert_eq!(
        active_plot(&h).kind,
        PlotKind::Quantity(QuantityView::MassFlow)
    );
}

#[test]
fn the_steady_dock_switches_between_its_tables_and_the_profile() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(2);
    run(&mut h);
    h.get_by_label_contains("Junction: P (kPa)");
    h.get_by_label("Profile").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Junction: P (kPa)").is_none());
    assert!(h.state().store.results().dock_plot);
    h.get_by_label("Table").click();
    h.run_steps(3);
    h.get_by_label_contains("Junction: P (kPa)");
}

// ── one time control, plotting from the canvas ──────────────────────────

fn chart_of(h: &Harness<'static, StudioApp>) -> openflume_app::ui::results::ChartState {
    let id = active_plot(h).id;
    h.state()
        .results_ui_for_tests()
        .chart_state(&id)
        .expect("the chart was drawn")
        .clone()
}

#[test]
fn selecting_an_element_previews_it_and_keep_pins_it_as_a_chip() {
    use egui::accesskit::Role;
    let mut h = harness(app_for("cryogenic-line-cooldown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(2);
    // the selection (as a canvas click makes it) previews Wall 7's temperature
    h.state_mut()
        .store
        .set_selection(Selection::SolidNode("wall7".into()));
    h.run_steps(3);
    let label = {
        let c = h.state().store.config();
        c.solid_nodes
            .iter()
            .flatten()
            .find(|n| n.id == "wall7")
            .and_then(|n| n.label.clone())
            .unwrap_or("wall7".into())
    };
    h.get_by_role_and_label(Role::CheckBox, &format!("{label} (preview)"));
    assert!(active_plot(&h).auto, "a preview is not an edit");
    h.get_by_label(&format!("Keep {label}")).click();
    h.run_steps(3);
    let p = active_plot(&h);
    assert!(!p.auto, "Keep hands the view to the user");
    assert_eq!(p.channels.len(), 6, "five walls by rule, plus the kept one");
    assert!(
        chart_of(&h).legend_items().iter().any(|i| i.label == label),
        "the kept series is a legend item"
    );
    assert!(h.query_by_label(&format!("Keep {label}")).is_none());
    // six items beside the inspector: the last ones are under "+N more"
    if h.query_by_label(&format!("Remove {label} from this view"))
        .is_none()
    {
        let n = chart_of(&h)
            .legend_items()
            .iter()
            .filter(|i| i.overflowed)
            .count();
        h.get_by_label(&format!("+{n} more")).click();
        h.run_steps(3);
    }
    // × removes it again
    h.get_by_label(&format!("Remove {label} from this view"))
        .click();
    h.run_steps(3);
    assert_eq!(active_plot(&h).channels.len(), 5);
    // a deselection drops the preview
    h.state_mut().store.set_selection(Selection::None);
    h.run_steps(3);
    assert!(h.query_by_label_contains("(preview)").is_none());
}

#[test]
fn the_dock_time_control_drives_the_canvas_colouring_and_the_plot_cursor() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(3);
    // at the last sample the tank has blown down: the legend's top is low
    let cursor_end = chart_of(&h).cursor_x.expect("a cursor on the time plot");
    assert!(h.query_by_label("500").is_none());
    // drag the dock's slider to the start
    let slider = h.get_by_label("Time index").rect();
    let at = slider.left_center() + egui::vec2(1.0, 0.0);
    h.hover_at(at);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert_eq!(h.state().store.results().time_index, Some(0));
    // the canvas colour legend now spans the initial 500 kPa tank
    h.get_by_label("500");
    // and the plot cursor moved to t = 0
    let cursor_start = chart_of(&h).cursor_x.unwrap();
    assert!(cursor_start < cursor_end, "{cursor_start} vs {cursor_end}");
    assert_eq!(cursor_start, 0.0);
}

#[test]
fn space_over_the_dock_plays_and_pauses_and_playback_goes_idle_at_the_end() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    run(&mut h);
    h.run_steps(3);
    let slider = h.get_by_label("Time index").rect();
    h.hover_at(slider.center() + egui::vec2(0.0, 80.0));
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(h.state().results_ui_for_tests().playing(), "Space plays");
    assert_eq!(
        h.state().store.results().time_index.map(|i| i < 30),
        Some(true)
    );
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(!h.state().results_ui_for_tests().playing(), "Space pauses");
    let idx = h.state().store.results().time_index;
    h.run_steps(20);
    assert_eq!(
        h.state().store.results().time_index,
        idx,
        "paused means still"
    );
    // played to the end, nothing keeps repainting
    h.get_by_label("Play").click();
    for _ in 0..600 {
        h.step();
        if !h.state().results_ui_for_tests().playing() {
            break;
        }
    }
    assert!(!h.state().results_ui_for_tests().playing());
    std::thread::sleep(std::time::Duration::from_millis(400));
    let frames = h.try_run().expect("idle after playback");
    assert!(frames <= 10, "{frames} frames");
}

/// A He–N₂ stream through a heated pipe into a node vented to 1 bar.
fn mixture_app() -> StudioApp {
    let heos = |name: &str| serde_json::json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } });
    let y = serde_json::json!({ "he": 0.2, "n2": 0.8 });
    let config = decode(serde_json::json!({
        "meta": { "name": "mixture", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300, "fluid": "gas", "massFractions": y },
            { "id": "mid", "type": "internal", "x": 200, "y": 0, "volume": 1e-3, "pressure": 1.5e5, "temperature": 350, "fluid": "gas", "massFractions": y },
            { "id": "out", "type": "boundary", "x": 400, "y": 0, "pressure": 1e5, "temperature": 300, "fluid": "gas", "massFractions": y }
        ],
        "branches": [
            { "id": "hp", "from": "inlet", "to": "mid", "component": { "type": "heatedPipe",
              "length": 1.0, "diameter": 0.01, "roughness": 1e-6, "ua": 2.0, "wallTemperature": 400.0 } },
            { "id": "vent", "from": "mid", "to": "out", "component": { "type": "orifice", "area": 2e-5, "cd": 0.6 } }
        ]
    }));
    let mut store = Store::in_memory();
    store.load_example(config);
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

#[test]
fn more_colors_the_canvas_by_a_mixture_component() {
    let mut h = harness(mixture_app());
    h.run_steps(2);
    run(&mut h);
    assert!(h.state().store.results().result.is_some());
    h.get_by_label("More color quantities").click();
    h.run_steps(3);
    h.get_by_label("Composition").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Mass fraction (he)").click();
    h.run_steps(3);
    let he = ColorQuantity::of_component(ChannelField::MassFraction, "he");
    assert_eq!(h.state().store.results().color_by, Some(he));
    assert!(!chip_on(&h, "Color by Pressure"));
    // The More menu is named by its quantity, as a chip is, and selected.
    assert!(h.query_by_label("More color quantities").is_none());
    assert!(chip_on(&h, "Color by Mass fraction (he)"));
    // Back on a chip it is the plain More menu again.
    h.get_by_label("Color by Pressure").click();
    h.run_steps(3);
    assert!(h.query_by_label("Color by Mass fraction (he)").is_none());
    let more = h.get_by_label("More color quantities");
    assert_ne!(more.accesskit_node().is_selected(), Some(true));
}
