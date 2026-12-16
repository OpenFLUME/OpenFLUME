//! Developer aid (from the design/ux branch): screenshots of the results
//! experience at the two reference window sizes of the UX redesign.
//! `OPENFLUME_UX_DIR=/path cargo test -p openflume-app --test ux_snapshots`
//! (a no-op without the variable, so CI never needs a GPU adapter).
mod common;

use common::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::state::workspace::AppTab;
use openflume_app::ui::StudioApp;

type H = egui_kittest::Harness<'static, StudioApp>;

fn harness(app: StudioApp, w: f32, h: f32) -> H {
    egui_kittest::Harness::builder()
        .with_size(egui::vec2(w, h))
        .build_state(
            |ctx, app: &mut StudioApp| {
                let mut frame = eframe::Frame::_new_kittest();
                eframe::App::update(app, ctx, &mut frame);
            },
            app,
        )
}

fn shot(h: &mut H, dir: &std::path::Path, name: &str) {
    h.run_steps(4);
    h.render()
        .expect("render")
        .save(dir.join(format!("{name}.png")))
        .unwrap();
}

fn dir() -> Option<std::path::PathBuf> {
    let d = std::path::PathBuf::from(std::env::var_os("OPENFLUME_UX_DIR")?);
    std::fs::create_dir_all(&d).unwrap();
    Some(d)
}

const SIZES: [(f32, f32, &str); 2] = [(1440.0, 900.0, "wide"), (1024.0, 700.0, "narrow")];

/// The element the "selected" shot picks: the first branch (steady), else a
/// mid-chain node or the first internal node (transient).
fn pick(store: &Store, steady: bool) -> Option<Selection> {
    let c = store.config();
    if steady {
        return c.branches.first().map(|b| Selection::Branch(b.id.clone()));
    }
    let internal: Vec<_> = c
        .nodes
        .iter()
        .filter(|n| n.node_type == openflume_core::schema::NodeKind::Internal)
        .collect();
    internal
        .get(internal.len() / 3)
        .map(|n| Selection::Node(n.id.clone()))
}

#[test]
fn ux_results_states() {
    let Some(dir) = dir() else { return };
    for (slug, short) in [
        ("three-pipe-junction", "steady"),
        ("tank-blowdown", "transient"),
        ("cryogenic-line-cooldown", "cryo"),
    ] {
        for (w, hgt, tag) in SIZES {
            let mut store = Store::in_memory();
            store.load_example(
                openflume_app::state::examples::example_by_slug(slug)
                    .unwrap()
                    .load()
                    .unwrap(),
            );
            let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
            app.set_run_for_tests(true);
            let mut h = harness(app, w, hgt);
            h.run_steps(3);
            // the canvas and the dock as the user lands on them after Run
            shot(&mut h, &dir, &format!("{short}-1-after-run-{tag}"));
            // an element selected: the inspector and the dock's preview
            if let Some(sel) = pick(&h.state().store, short == "steady") {
                h.state_mut().store.set_selection(sel);
                shot(&mut h, &dir, &format!("{short}-2-selected-{tag}"));
                h.state_mut().store.set_selection(Selection::None);
            }
            // the Results tab (the maximised dock)
            h.state_mut().store.set_active_tab(AppTab::Results);
            shot(&mut h, &dir, &format!("{short}-3-results-{tag}"));
        }
    }
}
