//! Developer aid for the design system: renders the specimen pages, the IDE
//! frame mock and the Model tab.
//! `OPENFLUME_DESIGN_DIR=/abs/dir cargo test -p openflume-app --test design_system_render`
//! (a no-op without the variable, so CI never needs a GPU adapter; the test's
//! working directory is `crates/app`, so pass an absolute path).

mod common;

use common::*;
use egui_kittest::Harness;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::specimen::{Page, SpecimenApp};

fn harness(app: StudioApp, w: f32, h: f32) -> Harness<'static, StudioApp> {
    Harness::builder().with_size(egui::vec2(w, h)).build_state(
        |ctx, app: &mut StudioApp| {
            let mut frame = eframe::Frame::_new_kittest();
            eframe::App::update(app, ctx, &mut frame);
        },
        app,
    )
}

fn dir() -> Option<std::path::PathBuf> {
    let dir = std::path::PathBuf::from(std::env::var_os("OPENFLUME_DESIGN_DIR")?);
    // `OPENFLUME_SYSTEM_FONTS=1`: render in this machine's UI font (the
    // native app's), not the bundled Inter the CI renders use.
    if std::env::var_os("OPENFLUME_SYSTEM_FONTS").is_some() {
        openflume_app::ui::fonts::use_system_fonts();
    }
    std::fs::create_dir_all(&dir).unwrap();
    Some(dir)
}

#[test]
fn render_app_model_tab() {
    let Some(dir) = dir() else { return };
    let name = std::env::var("OPENFLUME_DESIGN_APP_NAME").unwrap_or("app-model".into());
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    app.set_run_for_tests(true);
    let mut h = harness(app, 1440.0, 900.0);
    h.run_steps(8);
    let first = h.state().store.config().nodes.first().map(|n| n.id.clone());
    if let Some(id) = first {
        h.state_mut().store.set_selection(Selection::Node(id));
    }
    h.run_steps(6);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

/// The canvas with the view-tweaks controls on the tokens: temperature on
/// the diverging map with the range popover open, a selected branch (the
/// selection bar with Change type), and View options open with its eye rows.
#[test]
fn render_app_canvas_controls() {
    use egui_kittest::kittest::Queryable;
    use openflume_app::state::channels::ChannelField;
    let Some(dir) = dir() else { return };
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    app.set_run_for_tests(true);
    let mut h = harness(app, 1440.0, 900.0);
    h.run_steps(8);
    h.state_mut()
        .store
        .choose_color_by(Some(ChannelField::Temperature));
    let branch = h
        .state()
        .store
        .config()
        .branches
        .first()
        .map(|b| b.id.clone());
    if let Some(id) = branch {
        h.state_mut().store.set_selection(Selection::Branch(id));
    }
    h.run_steps(4);
    h.get_by_label("Color range").click();
    h.run_steps(4);
    h.render()
        .expect("render")
        .save(dir.join("app-canvas.png"))
        .unwrap();
    h.get_by_label("Color range").click();
    h.run_steps(2);
    h.get_by_label_contains("View options").click();
    h.run_steps(4);
    h.render()
        .expect("render")
        .save(dir.join("app-view-options.png"))
        .unwrap();
}

fn specimen_harness(page: Page) -> Harness<'static, SpecimenApp> {
    Harness::builder()
        .with_size(egui::vec2(1440.0, 900.0))
        .build_state(
            |ctx, app: &mut SpecimenApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            SpecimenApp::new(page),
        )
}

#[test]
fn render_specimen_pages() {
    let Some(dir) = dir() else { return };
    // The data-color page has no figure in design-system.md.
    for page in Page::ALL.into_iter().filter(|p| *p != Page::Data) {
        let mut h = specimen_harness(page);
        h.run_steps(4);
        let name = match page {
            Page::Foundations => "specimen".to_owned(),
            Page::Frame => "frame".to_owned(),
            p => format!("specimen-{}", p.slug()),
        };
        h.render()
            .expect("render")
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    }
}
