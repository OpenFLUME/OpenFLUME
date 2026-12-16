//! Developer aid: retake the user-manual figures (`docs/figures/user-manual`).
//! `OPENFLUME_DOCS_FIGURES=$PWD/docs/figures/user-manual cargo test -p openflume-app --test docs_figures`
//! (from the repository root; the test runs in `crates/app`, so give an absolute path)
//! (a no-op without the variable, so CI never needs a GPU adapter).  Each
//! figure is the whole window at 1400 × 920 points, rendered at 2× (2800 × 1840
//! pixels), as the manual's figures have always been.
mod common;

use common::*;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

type H = egui_kittest::Harness<'static, StudioApp>;

fn harness(slug: &str) -> H {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1400.0, 920.0))
        .with_pixels_per_point(2.0)
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        );
    h.run_steps(3);
    h
}

fn run(h: &mut H) {
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    assert!(
        h.state().store.results().result.is_some(),
        "the example solved"
    );
}

fn shot(h: &mut H, dir: &std::path::Path, name: &str) {
    h.run_steps(6);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn retake_user_manual_figures() {
    let Some(dir) = std::env::var_os("OPENFLUME_DOCS_FIGURES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Figure 2-1: the orifice sanity check, its branch selected.
    let mut h = harness("sanity-orifice-hand-calc");
    run(&mut h);
    let b = h.state().store.config().branches[0].id.clone();
    h.state_mut().store.set_selection(Selection::Branch(b));
    shot(&mut h, &dir, "first-run-orifice");

    // Figures 2-2 and 2-3: the blowdown on the Model tab (dock open), then the
    // Results tab part-way through the run.
    let mut h = harness("tank-blowdown");
    run(&mut h);
    shot(&mut h, &dir, "tank-blowdown-results");
    h.state_mut().store.set_time_index(Some(200));
    h.state_mut().store.set_active_tab(AppTab::Results);
    shot(&mut h, &dir, "tank-blowdown-scrubber");

    // Figure 6-1: a conjugate model coloured by temperature.
    let mut h = harness("spacecraft-radiator-panel-ammonia-loop-heat-pipe");
    run(&mut h);
    h.state_mut()
        .store
        .choose_color_by(Some(openflume_app::state::channels::ChannelField::Temperature));
    shot(&mut h, &dir, "regen-cooling-canvas");

    // The Setup tab (Solver) and the Model Text view of the same model.
    h.state_mut().store.set_active_tab(AppTab::Config);
    shot(&mut h, &dir, "configuration-view");
    h.state_mut().store.set_active_tab(AppTab::Editor);
    h.state_mut().request_model_view_for_tests(true);
    shot(&mut h, &dir, "model-text-view");
}
