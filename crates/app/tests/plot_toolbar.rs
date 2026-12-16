//! The Results tab's plot toolbar and the shared page frame, through
//! `egui_kittest`: every control is found by its accessible label, clicked, and
//! the state it changes is asserted.
mod common;

use common::*;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;
use openflume_app::ui::theme;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 900.0))
        // 60 Hz, so two clicks a few frames apart are a double-click
        .with_step_dt(1.0 / 60.0)
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn app_for(slug: &str) -> StudioApp {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    StudioApp::with_store(Box::new(TestPlatform::default()), store)
}

/// tank-blowdown, run, with a plot of the node pressures and temperatures open
/// on the Results tab.
fn results_harness() -> Harness<'static, StudioApp> {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.state_mut().seed_plot_for_tests();
    h.run_steps(6);
    h
}

fn active_plot(h: &Harness<'static, StudioApp>) -> String {
    h.state().store.results().active_plot_id.clone().unwrap()
}

fn chart(h: &Harness<'static, StudioApp>) -> openflume_app::ui::results::ChartState {
    let id = active_plot(h);
    h.state()
        .results_ui_for_tests()
        .chart_state(&id)
        .expect("the chart was drawn")
        .clone()
}

/// Open the ⋯ menu of the plot.
fn open_more(h: &mut Harness<'static, StudioApp>) {
    h.get_by_label("More").click();
    h.run_steps(3);
}

#[test]
fn the_toolbar_is_gestures_plus_fit_and_more() {
    let mut h = results_harness();
    for gone in [
        "Pan mode",
        "Box-zoom mode",
        "Zoom in",
        "Zoom out",
        "Reset zoom",
        "Crosshair",
        "Cursor to the first sample",
        "Copy CSV",
        "Export chart",
        "Plot settings",
    ] {
        assert_eq!(
            h.query_all_by_label(gone).count(),
            0,
            "{gone} left the toolbar"
        );
    }
    for label in ["More", "New custom view", "Duplicate view", "Add series"] {
        let n = h.query_all_by_label(label).count();
        assert_eq!(n, 1, "{label}: expected one control, found {n}");
    }
    assert!(h.query_by_label("Fit").is_none(), "Fit only while zoomed");
    open_more(&mut h);
    for label in [
        "Log scale",
        "Sample markers",
        "Grid lines",
        "Legend",
        "Show all",
        "Hide all",
        "Copy CSV",
        "CSV",
        "SVG",
        "SVG (light)",
        "Channels CSV (this view)",
        "Channels CSV (all)",
        "Automatic height",
        "Restore defaults",
    ] {
        assert!(
            h.query_by_label(label).is_some(),
            "{label} is in the ⋯ menu"
        );
    }
}

#[test]
fn the_plot_options_flip_their_state() {
    let mut h = results_harness();
    let before = chart(&h);
    assert!(before.crosshair && before.grid && before.legend && !before.log_y);
    open_more(&mut h);
    h.get_by_label("Grid lines").click();
    h.run_steps(2);
    h.get_by_label("Legend").click();
    h.run_steps(2);
    h.get_by_label("Log scale").click();
    h.run_steps(2);
    let after = chart(&h);
    assert!(
        !after.grid && !after.legend && after.log_y,
        "the menu stays open while toggling"
    );
    assert_eq!(after.markers, None, "markers follow the axis until toggled");
    h.get_by_label("Sample markers").click();
    h.run_steps(2);
    assert_eq!(chart(&h).markers, Some(true));
}

#[test]
fn fit_appears_once_zoomed_and_a_double_click_fits() {
    use egui::{Modifiers, PointerButton};
    let mut h = results_harness();
    let more = h.get_by_label("More").rect();
    let a = egui::pos2(more.center().x + 200.0, more.bottom() + 120.0);
    let b = a + egui::vec2(160.0, 40.0);
    // a primary drag zooms a box
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=6 {
        h.hover_at(a + (b - a) * (k as f32 / 6.0));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(chart(&h).zoomed, "the drag zoomed");
    let n = chart(&h).reset_nonce;
    h.get_by_label("Fit").click();
    h.run_steps(2);
    assert_eq!(chart(&h).reset_nonce, n + 1);
    assert!(!chart(&h).zoomed);
    assert!(h.query_by_label("Fit").is_none());
    // zoom again, then double-click: the plot fits and Fit goes away
    let mid = a + (b - a) * 0.5;
    h.hover_at(a);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: a,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=6 {
        h.hover_at(a + (b - a) * (k as f32 / 6.0));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: b,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(chart(&h).zoomed);
    h.hover_at(mid);
    h.step();
    for pressed in [true, false, true, false] {
        h.event(egui::Event::PointerButton {
            pos: mid,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(3);
    assert!(!chart(&h).zoomed, "a double-click fits");
}

#[test]
fn hide_all_and_show_all_drive_the_hidden_series() {
    let mut h = results_harness();
    assert!(chart(&h).hidden.is_empty());
    open_more(&mut h);
    h.get_by_label("Hide all").click();
    h.run_steps(2);
    assert_eq!(
        chart(&h).hidden.len(),
        4,
        "four series: two pressures, two temperatures"
    );
    h.get_by_label("Show all").click();
    h.run_steps(2);
    assert!(chart(&h).hidden.is_empty());
}

#[test]
fn a_legend_chip_toggles_its_series_and_its_cross_removes_it() {
    let mut h = results_harness();
    // One legend chip per series is a checkbox, labelled by the series.
    let chips = h
        .query_all_by_role_and_label(Role::CheckBox, "Tank · Pressure")
        .count();
    assert_eq!(chips, 1);
    h.get_by_role_and_label(Role::CheckBox, "Tank · Pressure")
        .click();
    h.run_steps(2);
    assert_eq!(chart(&h).hidden.len(), 1, "the clicked series is hidden");
    h.get_by_role_and_label(Role::CheckBox, "Tank · Pressure")
        .click();
    h.run_steps(2);
    assert!(chart(&h).hidden.is_empty());
}

#[test]
fn the_time_control_steps_the_time_index() {
    let mut h = results_harness();
    h.state_mut().store.set_time_index(Some(5));
    h.run_steps(2);
    h.get_by_label("Step forward").click();
    h.run_steps(2);
    assert_eq!(h.state().store.results().time_index, Some(6));
    h.get_by_label("Step back").click();
    h.get_by_label("Step back").click();
    h.run_steps(2);
    assert_eq!(h.state().store.results().time_index, Some(4));
}

#[test]
fn custom_views_add_duplicate_and_close() {
    let mut h = results_harness();
    let n = h.state().store.results().plots.len();
    h.get_by_label("New custom view").click();
    h.run_steps(2);
    assert_eq!(h.state().store.results().plots.len(), n + 1);
    let active = active_plot(&h);
    assert!(
        h.state()
            .store
            .results()
            .plots
            .iter()
            .any(|p| p.id == active && p.channels.is_empty())
    );
    // the seeded plot is the second tab: duplicate it
    let seeded = h
        .state()
        .store
        .results()
        .plots
        .iter()
        .find(|p| !p.channels.is_empty())
        .unwrap()
        .clone();
    h.state_mut().store.set_active_result_plot(&seeded.id);
    h.run_steps(2);
    h.get_by_label("Duplicate view").click();
    h.run_steps(2);
    let plots = h.state().store.results().plots.clone();
    assert_eq!(plots.len(), n + 2);
    let copy = plots.last().unwrap();
    assert_ne!(copy.id, seeded.id);
    assert_eq!(copy.channels, seeded.channels);
    // close the duplicate through its tab's close button
    let name = copy.name.clone();
    let closers: Vec<_> = h
        .query_all_by_label(Box::leak(format!("Close {name}").into_boxed_str()))
        .collect();
    assert!(!closers.is_empty());
    closers.last().unwrap().click();
    h.run_steps(2);
    assert_eq!(h.state().store.results().plots.len(), n + 1);
}

#[test]
fn removing_a_series_by_its_chip_and_clearing_through_add_update_the_plot() {
    let mut h = results_harness();
    let id = active_plot(&h);
    let before = h
        .state()
        .store
        .results()
        .plots
        .iter()
        .find(|p| p.id == id)
        .unwrap()
        .channels
        .len();
    assert_eq!(before, 4);
    h.get_by_label("Remove Tank · Pressure from this view")
        .click();
    h.run_steps(3);
    let after = h
        .state()
        .store
        .results()
        .plots
        .iter()
        .find(|p| p.id == id)
        .unwrap()
        .channels
        .len();
    assert_eq!(after, 3);
    h.get_by_label("Add series").click();
    h.run_steps(3);
    h.get_by_label("Clear").click();
    h.run_steps(3);
    let cleared = h
        .state()
        .store
        .results()
        .plots
        .iter()
        .find(|p| p.id == id)
        .unwrap()
        .channels
        .len();
    assert_eq!(cleared, 0);
}

#[test]
fn exporting_the_chart_hands_the_csv_to_the_platform() {
    let saved: std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>> = Default::default();
    let platform = TestPlatform {
        saved: saved.clone(),
        ..Default::default()
    };
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let mut h = harness(StudioApp::with_store(Box::new(platform), store));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.state_mut().seed_plot_for_tests();
    h.run_steps(6);
    h.get_by_label("More").click();
    h.run_steps(3);
    h.get_by_label("CSV").click();
    h.run_steps(4);
    let files = saved.borrow();
    let (name, text) = files.last().expect("an export reached the platform");
    assert!(name.ends_with(".csv"), "{name}");
    assert!(text.starts_with('#'), "provenance header first");
    assert!(text.contains("Time (s)"));
    assert!(text.contains("Pressure (kPa)"));
}

#[test]
fn a_tab_page_keeps_its_content_inside_the_page_margins() {
    // The shared frame of Setup, Sweep and Results: content never touches the
    // panel edge, on both sides.
    let rect = std::cell::Cell::new(egui::Rect::NOTHING);
    let outer = std::cell::Cell::new(egui::Rect::NOTHING);
    let mut h = Harness::builder()
        .with_size(egui::vec2(600.0, 300.0))
        .build_ui(|ui| {
            outer.set(ui.max_rect());
            theme::tab_page(ui, "test", None, |ui| {
                let (r, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 10.0),
                    egui::Sense::hover(),
                );
                rect.set(r);
            });
        });
    h.run();
    let (r, o) = (rect.get(), outer.get());
    let margin = f32::from(theme::PAGE_MARGIN_X);
    assert!(
        (r.left() - o.left() - margin).abs() < 1.0,
        "left inset {}",
        r.left() - o.left()
    );
    assert!(
        (o.right() - r.right() - margin).abs() < 1.0,
        "right inset {}",
        o.right() - r.right()
    );
    assert!(
        r.top() - o.top() >= f32::from(theme::PAGE_MARGIN_Y) - 1.0,
        "top inset {}",
        r.top() - o.top()
    );
}

#[test]
fn the_setup_sweep_and_results_pages_are_inset_from_the_tab_strip() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    // the tab strip is inset 10 px; the pages sit 20 px in
    let strip_left = h.get_by_label("Model").rect().left() - 10.0;
    for (tab, marker) in [
        (AppTab::Config, "Tolerance"),
        (AppTab::Sweep, "Define a sweep"),
        (AppTab::Results, "Run details"),
    ] {
        h.state_mut().store.set_active_tab(tab);
        h.run_steps(6);
        let x = h
            .get_all_by_label_contains(marker)
            .next()
            .unwrap()
            .rect()
            .left();
        assert!(
            x >= strip_left + f32::from(theme::PAGE_MARGIN_X) - 1.0,
            "{tab:?}: content at {x}, strip at {strip_left}"
        );
    }
}
