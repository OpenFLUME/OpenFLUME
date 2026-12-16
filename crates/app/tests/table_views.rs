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

/// Numbers sort by value, not by their text: 83,000 Pa comes before
/// 517,000 Pa ascending (the grouping comma made both fail to parse, so
/// they sorted as strings).  The unit is in the header, "Pressure (Pa)".
#[test]
fn the_model_table_sorts_numbers_by_value() {
    let mut h = harness("cryogenic-line-cooldown", 1440.0, 900.0);
    open_model_table(&mut h);
    let pressure = h
        .query_all_by_role_and_label(egui::accesskit::Role::Button, "Pressure (Pa)")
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
        y("83,000") < y("517,000"),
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

/// One rule for every result table, dock and Results tab: a name that
/// repeats within its table carries the element's id as a muted suffix
/// ("Convergent · conv1"); a unique name stands alone.  (The dock has no ID
/// column, so the combustor's 15 "Convergent" rows were indistinguishable.)
#[test]
fn repeated_names_carry_their_id_in_every_result_table() {
    use openflume_app::state::workspace::AppTab;
    let mut h = harness("lox-rp-1-thruster-combustor", 1440.0, 900.0);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    let cfg = h.state().store.config().clone();
    let name = |n: &openflume_core::schema::FluidNode| n.label.clone().unwrap_or(n.id.to_string());
    let count = |l: &str| cfg.nodes.iter().filter(|n| name(n) == l).count();
    let dup = cfg.nodes.iter().find(|n| count(&name(n)) > 1).unwrap();
    let solo = cfg.nodes.iter().find(|n| count(&name(n)) == 1).unwrap();
    let dup_label = format!("{} · {}", name(dup), dup.id);
    // The dock: each row's accessible label leads with its shown name.
    assert!(
        h.query_by_label_contains(&format!("{dup_label}: "))
            .is_some(),
        "dock row {dup_label:?}"
    );
    assert!(
        h.query_all_by_label_contains(&format!("{}: ", name(solo)))
            .any(|n| n
                .accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(&format!("{}: ", name(solo))))),
        "dock row of the unique {:?} has no suffix",
        name(solo)
    );
    // The data: the id is display only, never in the CSV or the name sort.
    {
        use openflume_app::state::result_tables::{TableContext, result_tables};
        let store = &h.state().store;
        let r = store.results().result.clone().expect("a result");
        let tables = result_tables(
            &r,
            &TableContext {
                config: &cfg,
                units: &store.prefs.units,
                sig_figs: store.prefs.sig_figs,
                baseline: None,
            },
        );
        let nodes = &tables[0];
        let order = nodes.sorted_order(None);
        let csv = nodes.csv_body(&order);
        assert!(!csv.contains(" · "), "the CSV keeps plain names");
        let row = nodes.rows.iter().find(|r| r[1].text == dup.id).unwrap();
        assert_eq!(row[0].shown(), dup_label);
        assert_eq!(row[0].text, name(dup));
    }
    // The Results tab's full tables (a tall window, so the "Result tables"
    // disclosure is on screen to click).
    let mut h = harness("lox-rp-1-thruster-combustor", 1440.0, 3000.0);
    h.state_mut().set_run_for_tests(true);
    h.run_steps(6);
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(3);
    h.get_by_label_contains("Result tables").click();
    h.run_steps(3);
    assert!(
        h.query_by_label(&dup_label).is_some(),
        "Results tab {dup_label:?}"
    );
    assert!(h.query_by_label(&name(solo)).is_some());
    assert!(
        h.query_by_label(&format!("{} · {}", name(solo), solo.id))
            .is_none(),
        "a unique name has no suffix"
    );
}

/// The visible part of the first node whose label starts with `prefix`.
fn visible_of(h: &H, prefix: &str) -> (egui::Rect, egui::Rect) {
    let visible = visible_rects(h);
    let n = h
        .get_all_by(|n| {
            // Buttons carry a label, plain labels a value.
            n.label()
                .or(n.value())
                .is_some_and(|l| l.starts_with(prefix))
        })
        .next()
        .unwrap_or_else(|| panic!("{prefix:?}"));
    let full = n.rect();
    let r = visible
        .get(&n.accesskit_node().id().0)
        .map_or(full, |v| v.intersect(full));
    (full, r)
}

/// The dock's tables keep their header row pinned while the rows scroll
/// under it, in the same columns as before scrolling.
#[test]
fn the_dock_table_header_stays_pinned_and_aligned() {
    for (w, ht) in SIZES {
        let mut h = harness("lox-rp-1-thruster-combustor", w, ht);
        h.state_mut().set_run_for_tests(true);
        h.run_steps(6);
        // A selection opens the inspector, which narrows the dock: select
        // the first branch (no scroll) for the reference columns.
        let first = h.state().store.config().branches[0].id.clone();
        h.state_mut().store.set_selection(Selection::Branch(first));
        h.run_steps(4);
        let (before, _) = visible_of(&h, "Sort by Flow");
        let last = h.state().store.config().branches.last().unwrap().id.clone();
        h.state_mut().store.set_selection(Selection::Branch(last));
        h.run_steps(4);
        let (full, shown) = visible_of(&h, "Sort by Flow");
        assert!(
            shown.height() > 0.0 && shown.width() > 0.0,
            "{w}: the header scrolled away ({full:?})"
        );
        assert_eq!(full.x_range(), before.x_range(), "{w}: same columns");
    }
}

/// The Results tab's tables keep their header row pinned to the top of the
/// page while their rows scroll under it, with the grid's columns.
#[test]
fn the_results_tab_table_header_stays_pinned_and_aligned() {
    use openflume_app::state::workspace::AppTab;
    for (w, ht) in SIZES {
        let mut h = harness("lox-rp-1-thruster-combustor", w, ht);
        h.state_mut().set_run_for_tests(true);
        h.run_steps(6);
        h.state_mut().store.set_active_tab(AppTab::Results);
        h.run_steps(3);
        let screen = h.ctx.content_rect();
        let wheel = |h: &mut H, dy: f32| {
            h.hover_at(screen.center());
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -dy),
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(6);
        };
        // Bring the "Result tables" disclosure on screen and open it.
        let at = h.get_by_label_contains("Result tables").rect();
        wheel(&mut h, at.top() - screen.center().y);
        h.get_by_label_contains("Result tables").click();
        h.run_steps(3);
        let (before, _) = visible_of(&h, "Pressure (");
        // Scroll on until the nodes table's header has passed the top.
        wheel(&mut h, before.top() - screen.top() + 200.0);
        let (full, shown) = visible_of(&h, "Pressure (");
        assert!(
            shown.height() > 0.0 && shown.width() > 0.0,
            "{w}: the header scrolled away ({full:?} from {before:?})"
        );
        assert!(full.top() >= screen.top(), "{w}: on screen");
        assert_eq!(full.x_range(), before.x_range(), "{w}: same columns");
    }
}

/// The Model table follows the numeric-column rule of the result tables:
/// the unit is in the header and the numbers are right-aligned, so every
/// pressure ends at one x (they were left-aligned "993,600 Pa").
#[test]
fn the_model_table_right_aligns_its_numbers_under_a_unit_header() {
    let mut h = harness("cryogenic-line-cooldown", 1440.0, 900.0);
    open_model_table(&mut h);
    let header = |label: &str| {
        h.query_all_by_role_and_label(egui::accesskit::Role::Button, label)
            .next()
            .unwrap_or_else(|| panic!("{label} header"))
            .rect()
    };
    let (p, t) = (header("Pressure (Pa)"), header("Temperature (K)"));
    let numeric = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == ',');
    let edges: Vec<f32> = h
        .query_all_by_role(egui::accesskit::Role::Label)
        .filter(|n| n.accesskit_node().value().is_some_and(|l| numeric(&l)))
        .map(|n| n.rect())
        // The Fluid Nodes rows just under the header (not a later table's).
        .filter(|r| {
            r.center().x > p.left()
                && r.center().x < t.left()
                && r.top() > p.bottom()
                && r.top() < p.bottom() + 10.0 * 27.0
        })
        .map(|r| r.right())
        .collect();
    assert!(edges.len() >= 5, "pressure cells {edges:?}");
    for e in &edges {
        assert!((e - edges[0]).abs() < 0.5, "pressure right edges {edges:?}");
    }
    assert!(
        (p.right() - edges[0]).abs() < 0.5,
        "the header aligns with its numbers"
    );
}
