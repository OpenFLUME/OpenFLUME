//! The results plots' UX, driven through `egui_kittest`: series colours,
//! boundary references, the legend, the grid and ticks, the time cursor,
//! the layout of the dock and the Results tab, compared runs and exports.
mod common;

use common::cvd::{dist, simulate, views};
use common::*;
use egui_kittest::Harness;
use openflume_app::state::chart_math::hex_rgb;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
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
    let drawn: Vec<_> = chart(&h)
        .drawn_series()
        .iter()
        .filter(|s| !s.label.ends_with("(boundary)"))
        .cloned()
        .collect();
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
