//! The results plots' UX, driven through `egui_kittest`: series colours,
//! boundary references, the legend, the grid and ticks, the time cursor,
//! the layout of the dock and the Results tab, compared runs and exports.
mod common;

use common::cvd::{dist, simulate, views};
use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::chart_math::hex_rgb;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;
use openflume_app::ui::results::ChartState;

type H = Harness<'static, StudioApp>;

fn harness(app: StudioApp, w: f32, h: f32) -> H {
    Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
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

/// `slug` solved at `w × h`, the dock open on its opening view.
fn solved(slug: &str, w: f32, h: f32) -> H {
    let mut app = app_for(slug);
    app.set_run_for_tests(true);
    let mut h = harness(app, w, h);
    h.run_steps(6);
    assert!(h.state().store.results().result.is_some(), "{slug} solved");
    h
}

fn chart(h: &H) -> ChartState {
    let id = h
        .state()
        .store
        .results()
        .active_plot_id
        .clone()
        .expect("an active view");
    h.state()
        .results_ui_for_tests()
        .chart_state(&id)
        .expect("the chart was drawn")
        .clone()
}

// ── series colours ──────────────────────────────────────────────────────

#[test]
fn the_chilldown_walls_and_the_preview_take_colours_apart_under_every_cvd() {
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    // a mid-chain fluid node, previewed on the Temperature view
    h.state_mut()
        .store
        .set_selection(Selection::Node("n7".into()));
    h.run_steps(4);
    let drawn = chart(&h).drawn_series().to_vec();
    let (preview, series): (Vec<_>, Vec<_>) =
        drawn.iter().partition(|s| s.label.starts_with("Segment 7"));
    assert_eq!(series.len(), 5, "five walls: {drawn:?}");
    assert_eq!(preview.len(), 1, "the preview: {drawn:?}");
    assert_eq!(preview[0].color, "#ffffff", "the preview is white");
    let all: Vec<[u8; 3]> = drawn.iter().map(|s| hex_rgb(&s.color)).collect();
    for (view, m) in views() {
        let c: Vec<[u8; 3]> = all
            .iter()
            .map(|c| m.map_or(*c, |m| simulate(*c, &m)))
            .collect();
        for i in 0..c.len() {
            for j in i + 1..c.len() {
                let d = dist(c[i], c[j]);
                let floor = if m.is_none() { 0.17 } else { 0.07 };
                assert!(
                    d >= floor,
                    "({view}) {} and {} are {d:.3} apart",
                    drawn[i].label,
                    drawn[j].label
                );
            }
        }
    }
}

// ── boundary references ─────────────────────────────────────────────────

#[test]
fn a_constant_boundary_is_a_reference_that_never_widens_the_axis() {
    // tank-blowdown: the tank falls 500 → 226 kPa into a 101 kPa ambient
    let h = solved("tank-blowdown", 1440.0, 900.0);
    let c = chart(&h);
    assert!(
        c.drawn_series()
            .iter()
            .all(|s| !s.label.contains("Ambient")),
        "the ambient is not a series: {:?}",
        c.drawn_series()
    );
    assert_eq!(
        c.drawn_references(),
        &[("Ambient".to_string(), false)],
        "the ambient is a reference, outside the tank's range, so not drawn"
    );
    let (lo, _) = c.plot_bounds()[0];
    assert!(lo[1] > 200.0, "the y axis starts near the data: {lo:?}");
}

#[test]
fn references_inside_the_range_are_drawn_and_the_toggle_hides_them() {
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    let refs = chart(&h).drawn_references().to_vec();
    assert_eq!(refs.len(), 2, "{refs:?}");
    assert!(
        refs.iter().all(|(_, drawn)| *drawn),
        "the supply and the outlet lie inside the walls' 22–300 K: {refs:?}"
    );
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    h.get_by_label("More").click();
    h.run_steps(3);
    h.get_by_label("Boundary values").click();
    h.run_steps(3);
    assert!(!chart(&h).references);
    assert!(chart(&h).drawn_references().iter().all(|(_, d)| !d));
}

// ── grid and ticks ──────────────────────────────────────────────────────

#[test]
fn x_ticks_are_few_and_never_crowd_at_any_width() {
    for (w, hgt) in [(1440.0, 900.0), (1024.0, 700.0), (760.0, 520.0)] {
        let mut h = solved("cryogenic-line-cooldown", w, hgt);
        h.state_mut().store.set_active_tab(AppTab::Results);
        h.run_steps(4);
        let c = chart(&h);
        let ticks = c.x_ticks().to_vec();
        let plot = *c.plot_rects().last().unwrap();
        assert!(ticks.len() >= 3, "{w}: {ticks:?}");
        assert!(
            ticks.windows(2).all(|p| p[1] - p[0] >= 63.5),
            "{w}: ticks {ticks:?} closer than 64 px"
        );
        assert!(
            ticks.len() as f32 <= plot.width() / 64.0 + 1.0,
            "{w}: {} ticks on {} px",
            ticks.len(),
            plot.width()
        );
    }
}

// ── the x range and the time cursor ─────────────────────────────────────

#[test]
fn a_time_axis_fits_the_run_exactly_and_the_cursor_ends_on_the_last_sample() {
    let h = solved("tank-blowdown", 1440.0, 900.0);
    let c = chart(&h);
    let (lo, hi) = c.plot_bounds()[0];
    let times = match h.state().store.results().result.as_deref() {
        Some(openflume_app::state::solve::SolveOutput::Transient(t)) => t.times.clone(),
        _ => panic!("a transient result"),
    };
    let (t0, t1) = (times[0], *times.last().unwrap());
    assert!(
        (lo[0] - t0).abs() < 1e-9 && (hi[0] - t1).abs() < 1e-9,
        "x {}..{} is the run {t0}..{t1}",
        lo[0],
        hi[0]
    );
    // at the end of the run the cursor is the plot's right edge
    let plot = c.plot_rects()[0];
    let x = c.cursor_screen_x()[0];
    assert!((x - plot.right()).abs() < 1.5, "cursor {x} at {plot:?}");
}

// ── the legend ──────────────────────────────────────────────────────────

fn item<'a>(c: &'a ChartState, label: &str) -> &'a openflume_app::ui::results::LegendItem {
    c.legend_items()
        .iter()
        .find(|i| i.label == label)
        .unwrap_or_else(|| panic!("no legend item {label}: {:?}", c.legend_items()))
}

#[test]
fn the_legend_shows_each_series_value_at_the_time_cursor_and_follows_it() {
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    assert_eq!(
        item(&chart(&h), "Tank").value,
        "225.6 kPa",
        "the end of the run"
    );
    h.get_by_label_contains("t = 5 s");
    h.state_mut().store.set_time_index(Some(0));
    h.run_steps(3);
    assert_eq!(item(&chart(&h), "Tank").value, "500 kPa", "the start");
    h.get_by_label_contains("t = 0 s");
    // US units reach the legend too
    h.state_mut().store.set_unit_preset("US customary");
    h.run_steps(3);
    let us = item(&chart(&h), "Tank").value.clone();
    assert!(us.ends_with("psi") || us.ends_with("psia"), "{us}");
}

#[test]
fn the_legend_is_one_row_that_overflows_into_more_and_keeps_the_preview() {
    let mut h = solved("cryogenic-line-cooldown", 1024.0, 700.0);
    h.state_mut()
        .store
        .set_selection(Selection::Node("n7".into()));
    h.run_steps(4);
    let c = chart(&h);
    let items = c.legend_items();
    assert_eq!(items.len(), 6, "five walls and the preview: {items:?}");
    let preview = items
        .iter()
        .find(|i| i.label.contains("Segment 7"))
        .unwrap();
    assert!(!preview.overflowed, "the preview always shows");
    let overflowed = items.iter().filter(|i| i.overflowed).count();
    assert!(
        overflowed > 0,
        "the dock beside the inspector is narrow: {items:?}"
    );
    h.get_by_label(&format!("+{overflowed} more"));
    h.get_by_label("Keep Segment 7");
    // the legend row is one control tall: the plot starts right under it
    let tools = h.get_by_label("Add series").rect();
    let plot = c.plot_rects()[0];
    assert!(
        plot.top() - tools.bottom() < 24.0,
        "legend {tools:?}, plot {plot:?}"
    );
}

#[test]
fn alt_click_shows_one_series_alone_and_again_shows_all() {
    use egui::accesskit::Role;
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    h.get_by_role_and_label(Role::CheckBox, "Wall 6")
        .click_modifiers(egui::Modifiers::ALT);
    h.run_steps(3);
    let c = chart(&h);
    let shown: Vec<_> = c
        .legend_items()
        .iter()
        .filter(|i| !i.hidden)
        .map(|i| i.label.clone())
        .collect();
    assert_eq!(shown, vec!["Wall 6".to_string()]);
    h.get_by_role_and_label(Role::CheckBox, "Wall 6")
        .click_modifiers(egui::Modifiers::ALT);
    h.run_steps(3);
    assert!(chart(&h).hidden.is_empty());
}

// ── the steady happy path ───────────────────────────────────────────────

fn active(h: &H) -> openflume_app::state::result_plots::ResultPlot {
    let r = h.state().store.results();
    let id = r.active_plot_id.clone().unwrap();
    r.plots.iter().find(|p| p.id == id).unwrap().clone()
}

#[test]
fn a_steady_dock_offers_the_table_and_a_profile_with_quantity_chips() {
    use openflume_app::state::result_plots::{PlotKind, QuantityView};
    let mut h = solved("three-pipe-junction", 1440.0, 900.0);
    h.get_by_label("Table");
    h.get_by_label("Profile").click();
    h.run_steps(4);
    assert_eq!(active(&h).kind, PlotKind::Profile);
    // no tab-strip "New view" for steady: custom views are in the plot's ⋯
    assert!(h.query_by_label("New view").is_none());
    h.get_by_label("Path");
    h.get_by_label("Profile of temperature").click();
    h.run_steps(4);
    let p = active(&h);
    assert_eq!(p.profile_quantity(), QuantityView::Temperature);
    assert!(p.auto);
    assert!(
        chart(&h)
            .drawn_series()
            .iter()
            .all(|s| s.label == "Temperature"),
        "{:?}",
        chart(&h).drawn_series()
    );
    // ⋯ → New custom view: a custom view that starts on the main path
    h.get_by_label("More").click();
    h.run_steps(3);
    h.get_by_label("New custom view").click();
    h.run_steps(4);
    let c = active(&h);
    assert_eq!(c.kind, PlotKind::Custom);
    assert!(!c.channels.is_empty(), "never an empty plot");
    assert!(h.query_by_label("Add series").is_some());
    assert!(h.query_by_label_contains("Pick channels").is_none());
}

#[test]
fn the_combustor_profile_follows_the_whole_main_path_with_its_names() {
    let mut h = solved("lox-rp-1-thruster-combustor", 1440.0, 900.0);
    h.get_by_label("Profile").click();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains("Drawing the first").is_none(),
        "a profile is one line, not capped"
    );
    let c = chart(&h);
    let (lo, hi) = c.plot_bounds()[0];
    assert!(lo[0] <= 1.0 && hi[0] > 40.0, "0 to 43 cm: {lo:?} {hi:?}");
    let names = c.drawn_names();
    assert_eq!(names.first().map(String::as_str), Some("LOX source"));
    assert!(
        names.last().is_some_and(|n| n.starts_with("Exhaust")),
        "{names:?}"
    );
}

#[test]
fn an_empty_view_holds_add_series_and_its_tab_has_one_menu() {
    use openflume_app::state::result_plots::PlotKind;
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    h.get_by_label("New view").click();
    h.run_steps(4);
    let v = active(&h);
    assert_eq!(v.kind, PlotKind::Custom);
    assert!(v.channels.is_empty());
    assert!(h.query_by_label_contains("Pick channels").is_none());
    h.get_by_label("Add series").click();
    h.run_steps(3);
    h.get_by_label("Clear");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    // one ⋯ on the active custom tab, no bare icons beside it
    for gone in ["Rename New plot", "Close New plot", "Duplicate view"] {
        assert!(h.query_by_label(gone).is_none(), "{gone}");
    }
    let n = h.state().store.results().plots.len();
    h.get_by_label("View actions: New plot").click();
    h.run_steps(3);
    h.get_by_label("Rename");
    h.get_by_label("Duplicate").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().plots.len(), n + 1);
    let name = active(&h).name;
    h.get_by_label(&format!("View actions: {name}")).click();
    h.run_steps(3);
    h.get_by_label("Close view").click();
    h.run_steps(3);
    assert_eq!(h.state().store.results().plots.len(), n);
}

#[test]
fn the_findings_item_names_its_finding_and_shows_it_on_the_diagram() {
    let mut h = solved("lox-rp-1-thruster-combustor", 1440.0, 900.0);
    let pill = h.get_by_label("1 finding");
    pill.click();
    h.run_steps(3);
    h.get_by_label_contains("Divergent reaches Mach");
    h.get_by_label("Select").click();
    h.run_steps(3);
    assert_ne!(
        *h.state().store.selection(),
        Selection::None,
        "Select shows the finding's element"
    );
}

// ── layout ──────────────────────────────────────────────────────────────

#[test]
fn the_results_tab_plot_fills_the_page_above_its_collapsed_sections() {
    for (w, hgt) in [(1440.0, 900.0), (1024.0, 700.0)] {
        let mut h = solved("cryogenic-line-cooldown", w, hgt);
        h.state_mut().store.set_active_tab(AppTab::Results);
        h.run_steps(6);
        let last = h.get_by_label_contains("Run history").rect();
        // the status bar is the window's last 24 px; on a short window the
        // plot keeps its minimum and the sections scroll
        let gap = hgt - 24.0 - last.bottom();
        assert!(
            (0.0..60.0).contains(&gap) || (hgt < 800.0 && gap < 0.0),
            "{w}: the last section ends {gap} px above the status bar"
        );
        let plot = chart(&h).plot_rects()[0];
        assert!(
            plot.height() > (hgt * 0.35).min(200.0),
            "{w}: plot {plot:?}"
        );
    }
}

#[test]
fn the_dock_chart_fills_the_dock() {
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.run_steps(4);
    let plot = chart(&h).plot_rects()[0];
    // under the plot: its x axis (ticks and title), the dock's margin,
    // then the 24 px status bar
    assert!(
        900.0 - 24.0 - plot.bottom() < 64.0,
        "plot ends at {}",
        plot.bottom()
    );
}

#[test]
fn the_results_tab_never_runs_off_a_small_window() {
    let mut h = solved("tank-blowdown", 760.0, 520.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(6);
    for label in ["Time index", "Step forward", "More", "Add series"] {
        let r = h.get_by_label(label).rect();
        assert!(r.right() <= 760.0, "{label} {r:?} runs off the window");
    }
    let plot = chart(&h).plot_rects()[0];
    assert!(plot.right() <= 760.0, "{plot:?}");
}

// ── compared runs ───────────────────────────────────────────────────────

#[test]
fn compared_runs_each_take_their_own_dash_and_name() {
    use openflume_core::schema::Param;
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    for p0 in [400_000.0, 300_000.0] {
        h.state_mut().store.edit(|c| {
            if let Some(n) = c.nodes.iter_mut().find(|n| n.id == "tank") {
                n.pressure = Some(Param::Value(p0));
            }
        });
        h.state_mut().set_run_for_tests(true);
        h.run_steps(6);
    }
    let ids: Vec<String> = h
        .state()
        .store
        .results()
        .run_history
        .iter()
        .map(|r| r.id.clone())
        .collect();
    let mut p = active(&h);
    p.compare_run_ids = ids[..2].to_vec();
    h.state_mut().store.update_result_plot(p);
    h.run_steps(4);
    let c = chart(&h);
    let labels: Vec<&str> = c.drawn_series().iter().map(|s| s.label.as_str()).collect();
    assert_eq!(
        labels.len(),
        3,
        "the tank in three runs, no ambient overlays: {labels:?}"
    );
    assert!(
        labels.iter().all(|l| l.starts_with("Tank · Run ")),
        "{labels:?}"
    );
    let spec_patterns = c.drawn_patterns();
    assert_eq!(
        spec_patterns,
        vec![None, Some(1), Some(2)],
        "solid, dashed, dotted"
    );
    h.get_by_label("Stop comparing Run 1");
}

// ── zoom, log axis, stacks ──────────────────────────────────────────────

#[test]
fn zoomed_away_from_the_cursor_it_is_not_pinned_to_the_edge() {
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    assert!(
        chart(&h).cursor_visible(),
        "at the end of the run, on the edge"
    );
    let id = h.state().store.results().active_plot_id.clone().unwrap();
    h.state_mut()
        .results_ui_mut_for_tests()
        .chart_state_mut(&id)
        .zoom(4.0);
    h.run_steps(4);
    assert!(
        !chart(&h).cursor_visible(),
        "zoomed into the middle, the cursor at 80 s is off the view"
    );
}

#[test]
fn a_log_axis_under_a_decade_still_has_several_ticks() {
    let mut h = solved("tank-blowdown", 1440.0, 900.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    let id = h.state().store.results().active_plot_id.clone().unwrap();
    h.state_mut().set_chart_log_for_tests(&id, true);
    h.run_steps(4);
    let ticks = chart(&h).y_ticks().to_vec();
    assert!(ticks.len() >= 3, "225–500 kPa on a log axis: {ticks:?}");
}

#[test]
fn a_stack_on_the_results_tab_keeps_each_plot_readable() {
    let mut h = solved("cryogenic-line-cooldown", 1024.0, 700.0);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    h.state_mut().seed_plot_for_tests();
    h.run_steps(4);
    let rects = chart(&h).plot_rects().to_vec();
    assert_eq!(rects.len(), 2, "pressure and temperature");
    for r in rects {
        assert!(r.height() >= 140.0, "{r:?}");
    }
}

#[test]
fn the_quality_view_names_its_axis_and_spans_the_whole_run() {
    use openflume_app::state::result_plots::{PlotKind, QuantityView};
    let mut h = solved("cryogenic-line-cooldown", 1440.0, 900.0);
    let id = h
        .state()
        .store
        .result_view_id(PlotKind::Quantity(QuantityView::Quality))
        .expect("a two-phase run has a Quality view");
    h.state_mut().store.choose_result_plot(&id);
    h.run_steps(4);
    assert_eq!(chart(&h).y_titles(), &["Vapour quality".to_string()]);
    let (lo, _) = chart(&h).plot_bounds()[0];
    assert!(lo[0].abs() < 1e-9, "the axis starts at t = 0: {lo:?}");
    // the trace is placed by time: at a step where Segment 1 is two-phase
    // the legend reads that step's quality, not one shifted by the steps
    // before it turned two-phase
    let q: Vec<f64> = match h.state().store.results().result.as_deref() {
        Some(openflume_app::state::solve::SolveOutput::Transient(t)) => {
            t.nodes["n1"].quality.clone().expect("a quality series")
        }
        _ => panic!("transient"),
    };
    let first = q.iter().position(|v| v.is_finite()).unwrap();
    assert!(first > 0, "Segment 1 starts single-phase");
    let i = first + 3;
    h.state_mut().store.set_time_index(Some(i));
    h.run_steps(3);
    let want = openflume_app::state::format::format_sig(q[i], 4);
    assert_eq!(item(&chart(&h), "Segment 1").value, want, "step {i}");
}

// ── exports ─────────────────────────────────────────────────────────────

#[test]
fn the_svg_export_is_the_view_on_screen() {
    let saved: std::rc::Rc<std::cell::RefCell<Vec<(String, String)>>> = Default::default();
    let platform = TestPlatform {
        saved: saved.clone(),
        ..Default::default()
    };
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let mut app = StudioApp::with_store(Box::new(platform), store);
    app.set_run_for_tests(true);
    let mut h = harness(app, 1440.0, 900.0);
    h.run_steps(6);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    let id = h.state().store.results().active_plot_id.clone().unwrap();
    h.state_mut().set_chart_log_for_tests(&id, true);
    h.state_mut()
        .results_ui_mut_for_tests()
        .chart_state_mut(&id)
        .zoom(2.0);
    h.run_steps(3);
    // a zoom through the API is a zoom (Fit appears with the next input)
    h.state_mut()
        .results_ui_mut_for_tests()
        .chart_state_mut(&id)
        .zoomed = true;
    h.run_steps(2);
    h.get_by_label("More").click();
    h.run_steps(3);
    h.get_by_label("SVG").click();
    h.run_steps(3);
    let files = saved.borrow();
    let (name, svg) = files.last().expect("an SVG reached the platform");
    assert!(name.ends_with(".svg"));
    assert!(
        svg.contains("Pressure (kPa) · log"),
        "the log scale is exported"
    );
    assert!(
        svg.contains(">2.0</text>") && svg.contains(">3.0</text>"),
        "ticks of the zoomed range"
    );
    assert!(
        !svg.contains(">0.0</text>")
            && !svg.contains(">0.00</text>")
            && !svg.contains(">5.0</text>")
            && !svg.contains(">5.00</text>"),
        "the run's ends are outside the zoomed view"
    );
    assert!(svg.contains("clip-path"), "lines are clipped to the view");
}
