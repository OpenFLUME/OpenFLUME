//! Interaction regressions driven through `egui_kittest`: popups that must
//! close, toggles that must stay put, frames that must stop when idle.  Each
//! test reproduces a bug that shipped in the egui port and steps frames
//! explicitly where the behaviour is frame-dependent.
mod common;

use common::*;
use egui::{Key, Modifiers, PointerButton, Pos2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::examples::example_by_slug;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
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

/// A primary click at a screen position: move, press, release, each in its
/// own frame (as a real pointer does).
fn click_at(h: &mut Harness<'static, StudioApp>, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    h.event(egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.event(egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    h.step();
}

fn palette_open(h: &Harness<'static, StudioApp>) -> bool {
    h.state().store.view.show_command_palette
}

fn open_palette(h: &mut Harness<'static, StudioApp>) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.run_steps(3);
    assert!(palette_open(h), "Ctrl/Cmd+K opens the palette");
    assert!(
        h.query_by_label("Search commands").is_some(),
        "the palette input is on screen"
    );
}

// ── command palette ────────────────────────────────────────────────────

#[test]
fn the_command_palette_closes_on_a_click_outside_it() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    open_palette(&mut h);
    // The canvas, well clear of the palette card (anchored top centre).
    click_at(&mut h, pos2(400.0, 700.0));
    assert!(!palette_open(&h), "a click outside closes the palette");
    h.run_steps(2);
    assert!(h.query_by_label("Search commands").is_none());
}

#[test]
fn a_click_outside_the_palette_does_not_reach_the_widget_under_it() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    let undo = h.state().store.can_undo();
    open_palette(&mut h);
    // The toolbar "New" button sits outside the palette card.
    let new_btn = h.get_by_label("New").rect().center();
    click_at(&mut h, new_btn);
    assert!(!palette_open(&h));
    assert!(
        h.query_by_label("Blank model").is_none() && h.state().store.can_undo() == undo,
        "the dismissing click is swallowed by the palette's backdrop"
    );
    // The same over a canvas overlay (an `Area` of the same order).
    // The same over a canvas overlay (an `Area` of the same order): the
    // rail's "+ Boundary" would place a node.
    let nodes = h.state().store.config().nodes.len();
    let place = h.get_by_label_contains("Boundary").rect().center();
    open_palette(&mut h);
    click_at(&mut h, place);
    assert!(!palette_open(&h));
    assert_eq!(h.state().store.config().nodes.len(), nodes);
    // without the palette the same click does place one (the probe is real)
    click_at(&mut h, place);
    assert_eq!(h.state().store.config().nodes.len(), nodes + 1);
}

#[test]
fn the_command_palette_closes_on_escape_and_reopens_clean() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    open_palette(&mut h);
    h.get_by_label("Search commands").type_text("results");
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Escape);
    h.run_steps(2);
    assert!(!palette_open(&h), "Escape closes the palette");
    open_palette(&mut h);
    assert_eq!(
        h.get_by_label("Search commands").value().as_deref(),
        Some(""),
        "reopening starts with an empty query"
    );
}

#[test]
fn escape_in_the_palette_does_not_also_disarm_the_canvas_tool() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    h.state_mut().store.set_branch_tool(Some("pipe".into()));
    h.run_steps(2);
    open_palette(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!palette_open(&h));
    assert_eq!(
        h.state().store.view.branch_tool.as_deref(),
        Some("pipe"),
        "the Escape that closed the palette is not seen by the canvas"
    );
}

#[test]
fn the_command_palette_closes_when_the_window_loses_focus() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    open_palette(&mut h);
    h.event(egui::Event::WindowFocused(false));
    h.run_steps(2);
    assert!(!palette_open(&h), "losing window focus closes the palette");
}

#[test]
fn running_a_palette_command_closes_it() {
    use openflume_app::state::workspace::AppTab;
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    open_palette(&mut h);
    h.get_by_label("Search commands").type_text("Go to Setup");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(2);
    assert!(!palette_open(&h));
    assert_eq!(h.state().store.view.active_tab, AppTab::Config);
    // and by a click on a row
    open_palette(&mut h);
    h.get_by_label("Search commands")
        .type_text("Go to Model canvas");
    h.run_steps(2);
    let row = h.get_by_label("Go to Model canvas").rect().center();
    click_at(&mut h, row);
    assert!(!palette_open(&h));
    assert_eq!(h.state().store.view.active_tab, AppTab::Editor);
}

#[test]
fn the_palette_toolbar_button_toggles_and_does_not_reopen_on_the_same_click() {
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    let btn = h.get_by_label("Commands").rect().center();
    click_at(&mut h, btn);
    assert!(palette_open(&h), "the toolbar button opens the palette");
    h.run_steps(3);
    assert!(palette_open(&h), "and it stays open");
}
