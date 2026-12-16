//! The editor's table views as a user meets them: the Model table (the view
//! cluster's ⋯ → "Table view"), the steady dock's compact tables and the
//! Results tab's tables, on a small, a long and a wide example at the two
//! reference window sizes.
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::selection::Selection;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;

type H = Harness<'static, StudioApp>;

const SIZES: [(f32, f32); 2] = [(1440.0, 900.0), (1024.0, 700.0)];

fn harness(slug: &str, w: f32, h: f32) -> H {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug(slug).unwrap().load().unwrap());
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store);
    let mut h = Harness::builder().with_size(egui::vec2(w, h)).build_state(
        |ctx, app: &mut StudioApp| {
            let mut frame = eframe::Frame::_new_kittest();
            eframe::App::update(app, ctx, &mut frame);
        },
        app,
    );
    h.run_steps(3);
    h
}

/// Open the Model table the way a user does: ⋯ → "Table view".
fn open_model_table(h: &mut H) {
    h.get_by_label_contains("More canvas tools").click();
    h.run_steps(3);
    h.get_by_label("Table view").click();
    h.run_steps(4);
}

/// The part of each widget its clip rect leaves visible, by accesskit id (a
/// row scrolled out of a list keeps an accessibility node with its full
/// rect).
fn visible_rects(h: &H) -> std::collections::HashMap<u64, egui::Rect> {
    h.ctx.viewport(|v| {
        v.this_pass
            .widgets
            .layers()
            .flat_map(|(_, ws)| ws.iter())
            .map(|w| (w.id.value(), w.interact_rect))
            .collect()
    })
}

/// The Model table opens inside the window on every example and size: its
/// title, close button and first "Open" button are on screen, and it uses
/// most of the window's height instead of egui's 400 px first-pass area.
/// (Long notes and formulas widened the modal past the window, which kept
/// it centred: at 1024 px the whole table sat off the left edge.)
#[test]
fn the_model_table_opens_inside_the_window() {
    for slug in [
        "three-pipe-junction",
        "tank-blowdown",
        "cryogenic-line-cooldown",
        "lox-rp-1-thruster-combustor",
    ] {
        for (w, ht) in SIZES {
            let mut h = harness(slug, w, ht);
            open_model_table(&mut h);
            let screen = h.ctx.content_rect();
            for label in ["Model table", "Close Model table"] {
                let r = h.get_by_label(label).rect();
                assert!(
                    screen.contains_rect(r),
                    "{slug} {w}: {label:?} at {r:?} is outside the window {screen:?}"
                );
            }
            let open = h.query_all_by_label("Open").next().expect("rows").rect();
            assert!(
                screen.contains_rect(open),
                "{slug} {w}: the first row's Open at {open:?} is off screen"
            );
            let area = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::new("model-view-dialog")))
                .expect("the dialog's area");
            assert!(
                screen.contains_rect(area),
                "{slug} {w}: dialog {area:?} overflows {screen:?}"
            );
            assert!(
                area.height() > 0.6 * screen.height(),
                "{slug} {w}: dialog only {} px tall in a {} px window",
                area.height(),
                screen.height()
            );
        }
    }
}

/// Numbers sort by value, not by their text: "83,000 Pa" comes before
/// "517,000 Pa" ascending (the grouping comma made both fail to parse, so
/// they sorted as strings).
#[test]
fn the_model_table_sorts_numbers_by_value() {
    let mut h = harness("cryogenic-line-cooldown", 1440.0, 900.0);
    open_model_table(&mut h);
    let pressure = h
        .query_all_by_role_and_label(egui::accesskit::Role::Button, "Pressure")
        .next()
        .expect("the Fluid Nodes pressure header");
    pressure.click();
    h.run_steps(3);
    let y = |label: &str| {
        h.query_all_by_label(label)
            .map(|n| n.rect().top())
            .fold(f32::INFINITY, f32::min)
    };
    assert!(
        y("83,000 Pa") < y("517,000 Pa"),
        "ascending pressure puts 83 kPa above 517 kPa"
    );
}

/// "Open" selects the element and closes the dialog, so the user is back on
/// the diagram with the inspector showing it (the dialog stayed open over
/// both).
#[test]
fn open_in_the_model_table_returns_to_the_diagram() {
    let mut h = harness("three-pipe-junction", 1440.0, 900.0);
    open_model_table(&mut h);
    h.query_all_by_label("Open").nth(1).unwrap().click();
    h.run_steps(4);
    assert_eq!(h.state().store.selection(), &Selection::Node("j".into()));
    assert!(
        h.query_by_label("Close Model table").is_none(),
        "the dialog closed"
    );
}

/// A selection made on the diagram scrolls the steady dock's table to its
/// row (it was highlighted, but out of view on a long table).
#[test]
fn the_dock_table_scrolls_to_the_canvas_selection() {
    for (w, ht) in SIZES {
        let mut h = harness("lox-rp-1-thruster-combustor", w, ht);
        h.state_mut().set_run_for_tests(true);
        h.run_steps(6);
        let id = h.state().store.config().branches[40].id.clone();
        h.state_mut().store.set_selection(Selection::Branch(id));
        h.run_steps(4);
        let row = h
            .get_all_by(|n| {
                n.toggled() == Some(egui::accesskit::Toggled::True) || n.is_selected() == Some(true)
            })
            .find(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.contains("Flow"))
            })
            .expect("the selected branch's row");
        let visible = visible_rects(&h);
        let r = visible
            .get(&row.accesskit_node().id().0)
            .map_or(row.rect(), |v| v.intersect(row.rect()));
        assert!(
            r.height() > 0.0 && r.width() > 0.0,
            "{w}: the selected row {:?} is scrolled out of the dock",
            row.rect()
        );
    }
}

/// The Text view, the Model table's sibling dialog, uses most of the window
/// too (it was held at egui's 400 px first-frame area), and still fits when
/// the "Text problems" list shows under it.
#[test]
fn the_text_view_uses_the_window_height_and_fits_with_problems() {
    for slug in ["three-pipe-junction", "lox-rp-1-thruster-combustor"] {
        for (w, ht) in SIZES {
            let mut h = harness(slug, w, ht);
            h.state_mut().request_model_view_for_tests(true);
            h.run_steps(4);
            let screen = h.ctx.content_rect();
            let area = |h: &H| {
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::new("model-view-dialog")))
                    .expect("the dialog's area")
            };
            let a = area(&h);
            assert!(screen.contains_rect(a), "{slug} {w}: {a:?} overflows");
            assert!(
                a.height() > 0.6 * screen.height(),
                "{slug} {w}: text view only {} px tall",
                a.height()
            );
            h.state_mut().store.set_model_text("this is not a model");
            h.run_steps(4);
            assert!(!h.state().store.text_diagnostics().is_empty());
            let a = area(&h);
            assert!(
                screen.contains_rect(a),
                "{slug} {w}: with problems {a:?} overflows {screen:?}"
            );
        }
    }
}
