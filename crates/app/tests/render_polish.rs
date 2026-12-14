//! Developer aid for the UI polish pass: renders the Model, Setup, Sweep and
//! Results tabs of a few examples at a wide and a narrow window.
//! `OPENFLUME_RENDER_DIR=docs/dev/ui-polish/after cargo test -p openflume-app --test render_polish`
//! (a no-op without the variable, so CI never needs a GPU adapter).
//! `OPENFLUME_RENDER_ONLY=<slug>` restricts the examples.

mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::{AppTab, SettingsTab};
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp, w: f32, h: f32) -> Harness<'static, StudioApp> {
    Harness::builder().with_size(egui::vec2(w, h)).build_state(
        |ctx, app: &mut StudioApp| {
            let mut frame = eframe::Frame::_new_kittest();
            eframe::App::update(app, ctx, &mut frame);
        },
        app,
    )
}

fn shot(h: &mut Harness<'static, StudioApp>, dir: &std::path::Path, name: &str) {
    h.run_steps(6);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

#[test]
fn render_polish() {
    let Some(dir) = std::env::var_os("OPENFLUME_RENDER_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let only = std::env::var("OPENFLUME_RENDER_ONLY").ok();
    for (slug, short) in [
        ("tank-blowdown", "tank"),
        ("three-pipe-junction", "junction"),
        ("cryogenic-line-cooldown", "cooldown"),
        ("lh2-tank-no-vent-fill", "lh2"),
    ] {
        if only.as_deref().is_some_and(|o| o != slug) {
            continue;
        }
        let mut store = Store::in_memory();
        store.load_example(example_by_slug(slug).unwrap().load().unwrap());
        let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
        let mut h = harness(app, 1360.0, 900.0);
        h.run_steps(3);
        if short == "tank" {
            let first = h.state().store.config().nodes.first().map(|n| n.id.clone());
            if let Some(id) = first {
                h.state_mut().store.set_selection(Selection::Node(id));
            }
            shot(&mut h, &dir, &format!("{short}-model"));
            h.state_mut().store.set_selection(Selection::None);
            for (tab, name) in [
                (SettingsTab::Solver, "solver"),
                (SettingsTab::Physics, "physics"),
                (SettingsTab::Fluids, "fluids"),
            ] {
                h.state_mut().store.set_active_tab(AppTab::Config);
                h.state_mut().store.set_settings_tab(tab);
                shot(&mut h, &dir, &format!("{short}-setup-{name}"));
            }
        }
        h.state_mut().store.set_active_tab(AppTab::Editor);
        h.get_by_label("Run").click();
        h.run_steps(8);
        if short == "tank" || short == "junction" {
            h.state_mut().store.set_active_tab(AppTab::Sweep);
            shot(&mut h, &dir, &format!("{short}-sweep"));
            h.get_by_label("Run Sweep").click();
            shot(&mut h, &dir, &format!("{short}-sweep-done"));
        }
        h.state_mut().store.set_active_tab(AppTab::Results);
        shot(&mut h, &dir, &format!("{short}-results-empty-plot"));
        h.state_mut().seed_plot_for_tests();
        shot(&mut h, &dir, &format!("{short}-results"));
        if short == "tank" {
            // The hover readout: crosshair rule, sample markers and the value list.
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(egui::pos2(1000.0, 380.0)));
            shot(&mut h, &dir, "tank-results-hover");
            h.input_mut()
                .events
                .push(egui::Event::PointerMoved(egui::pos2(1000.0, 385.0)));
            shot(&mut h, &dir, "tank-results-hover");
        }
    }
    // Narrow and mid-width windows: the outline and inspector must not squeeze
    // the content, and the plot toolbar must wrap rather than overflow.
    for (w, h, tag) in [(820.0, 700.0, "narrow"), (1000.0, 700.0, "mid")] {
        let mut store = Store::in_memory();
        store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
        let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
        let mut h = harness(app, w, h);
        h.run_steps(3);
        h.get_by_label("Run").click();
        h.run_steps(8);
        for (tab, name) in [
            (AppTab::Config, "setup"),
            (AppTab::Sweep, "sweep"),
            (AppTab::Results, "results"),
        ] {
            h.state_mut().store.set_active_tab(tab);
            if tab == AppTab::Results {
                h.state_mut().seed_plot_for_tests();
            }
            shot(&mut h, &dir, &format!("{tag}-{name}"));
        }
    }
}
