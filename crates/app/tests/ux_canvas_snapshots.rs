//! Developer aid for the canvas redesign (phases 5–7): renders the editor's
//! canvas states with the wgpu renderer.  A no-op unless `OPENFLUME_UX_DIR` is
//! set: `OPENFLUME_UX_DIR=/path cargo test -p openflume-app --test ux_canvas_snapshots`.
mod common;

use common::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;
use openflume_app::ui::app::LeftTab;
use openflume_app::ui::canvas::TypeChip;
use serde_json::json;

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

const SIZES: [(f32, f32, &str); 3] = [
    (1440.0, 900.0, "wide"),
    (1024.0, 700.0, "narrow"),
    (760.0, 520.0, "min"),
];

fn building() -> openflume_core::schema::NetworkConfig {
    decode(json!({
        "meta": { "name": "My line", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "B1", "type": "boundary", "x": 90, "y": 195, "pressure": 250000, "temperature": 293, "label": "Supply" },
            { "id": "N1", "type": "internal", "x": 330, "y": 195, "pressure": 101325, "temperature": 293, "volume": 0.1, "label": "N1" }
        ],
        "branches": [
            { "id": "P1", "from": "B1", "to": "N1", "label": "P1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }))
}

#[test]
fn ux_canvas_states() {
    let Some(dir) = dir() else { return };
    for (w, hgt, tag) in SIZES {
        let mut store = Store::in_memory();
        store.new_network();
        let mut h = harness(
            StudioApp::with_store(Box::new(TestPlatform::default()), store),
            w,
            hgt,
        );
        shot(&mut h, &dir, &format!("01-empty-{tag}"));

        let mut store = Store::in_memory();
        store.new_network_from(building());
        let mut app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
        app.set_left_tab(LeftTab::Parts);
        let mut h = harness(app, w, hgt);
        shot(&mut h, &dir, &format!("02-building-{tag}"));
        h.state_mut()
            .store
            .set_selection(Selection::Branch("P1".into()));
        h.state_mut().canvas_for_tests().type_chip = Some(TypeChip::new("P1", false, true));
        shot(&mut h, &dir, &format!("03-type-chip-{tag}"));
        h.state_mut().canvas_for_tests().type_chip = None;
        h.state_mut()
            .store
            .set_selection(Selection::Node("B1".into()));
        shot(&mut h, &dir, &format!("04-node-selected-{tag}"));
        h.state_mut().store.set_selection(Selection::None);
        h.state_mut().canvas_for_tests().parts.query = "valve".into();
        shot(&mut h, &dir, &format!("05-parts-search-{tag}"));
        h.state_mut().canvas_for_tests().parts.query.clear();
        h.state_mut().set_left_tab(LeftTab::Outline);
        shot(&mut h, &dir, &format!("06-outline-{tag}"));
        // a port drag in flight from N1's right port into empty space
        h.state_mut().set_left_tab(LeftTab::Parts);
        h.run_steps(3);
        let (from, to) = {
            let st = h.state_mut().canvas_for_tests();
            let rect = st.rect;
            let v = *st.view_for(None);
            let c = v.to_screen(rect.min, egui::pos2(341.0, 206.0));
            (
                c + egui::vec2(11.0 * v.zoom + 9.0, 0.0),
                c + egui::vec2(180.0, 0.0),
            )
        };
        h.hover_at(from);
        h.step();
        h.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        for i in 1..=6 {
            h.hover_at(from + (to - from) * (i as f32 / 6.0));
            h.step();
        }
        shot(&mut h, &dir, &format!("07-port-drag-{tag}"));
        h.event(egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        shot(&mut h, &dir, &format!("08-extended-{tag}"));
    }
}
