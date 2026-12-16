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
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::store::Store;
use openflume_app::ui::StudioApp;

fn harness(app: StudioApp) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        // a 60 Hz display, so frame-counted playback reads in real seconds
        .with_step_dt(1.0 / 60.0)
        // `try_run` fails past this: a continuous repaint, not a slow settle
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
    // The same over a canvas overlay (an `Area` of the same order): the
    // view cluster's "Global map" toggle would open the map.
    let map = h.state().store.prefs.global_map_open;
    let toggle = h.get_by_label("Global map").rect().center();
    open_palette(&mut h);
    click_at(&mut h, toggle);
    assert!(!palette_open(&h));
    assert_eq!(h.state().store.prefs.global_map_open, map);
    // without the palette the same click does toggle it (the probe is real)
    click_at(&mut h, toggle);
    assert_eq!(h.state().store.prefs.global_map_open, !map);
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

// ── time scrubber (the "animate" control) ─────────────────────────────

fn transient_on_canvas() -> (Harness<'static, StudioApp>, usize) {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    let n = match h.state().store.results().result.as_deref() {
        Some(SolveOutput::Transient(t)) => t.times.len(),
        _ => panic!("tank-blowdown is transient"),
    };
    (h, n)
}

#[test]
fn play_advances_the_time_index_every_frame_and_stops_at_the_end() {
    let (mut h, n) = transient_on_canvas();
    h.get_by_label("Play").click();
    h.step();
    assert_eq!(
        h.state().store.results().time_index,
        Some(0),
        "Play at the end restarts"
    );
    // the icon is drawn before the click toggles it: Pause from the next frame
    h.step();
    let mut last = 0;
    let mut frames = 0;
    while h.query_by_label("Pause").is_some() {
        h.step();
        frames += 1;
        let idx = h.state().store.results().time_index.unwrap();
        assert!(idx >= last, "the play head never runs backwards");
        last = idx;
        assert!(
            frames < 2000,
            "playback must finish (stuck at {idx} of {n})"
        );
    }
    assert_eq!(last, n - 1, "playback ends on the last sample");
    // ~6 s at the harness' 60 fps, give or take a frame of rounding.
    assert!((340..=380).contains(&frames), "{frames} frames");
    h.get_by_label("Play");
}

#[test]
fn the_scrubber_does_not_move_under_the_pointer_while_playing() {
    let (mut h, _) = transient_on_canvas();
    let play = h.get_by_label("Play").rect();
    h.get_by_label("Play").click();
    let mut seen = Vec::new();
    for _ in 0..60 {
        h.step();
        let r = h
            .query_by_label("Pause")
            .or_else(|| h.query_by_label("Play"))
            .unwrap()
            .rect();
        seen.push(r);
    }
    assert!(
        seen.iter().all(|r| *r == play),
        "the play button stays where it was clicked: {play:?} vs {:?}",
        seen.iter().find(|r| **r != play)
    );
}

#[test]
fn pause_stops_the_play_head_and_the_frames() {
    let (mut h, _) = transient_on_canvas();
    h.get_by_label("Play").click();
    h.run_steps(30);
    h.get_by_label("Pause").click();
    h.run_steps(2);
    let idx = h.state().store.results().time_index;
    h.run_steps(30);
    assert_eq!(
        h.state().store.results().time_index,
        idx,
        "paused means still"
    );
    assert!(h.query_by_label("Play").is_some());
}

#[test]
fn a_new_run_starts_paused() {
    let (mut h, _) = transient_on_canvas();
    h.get_by_label("Play").click();
    h.run_steps(10);
    h.get_by_label("Run").click();
    h.run_steps(4);
    assert!(
        h.query_by_label("Play").is_some(),
        "a fresh result starts paused"
    );
}

// ── repaint when idle ──────────────────────────────────────────────────

/// Frames rendered until egui stops asking for one, after the live
/// validation debounce (300 ms of wall clock) has had time to expire.
fn idle_frames(h: &mut Harness<'static, StudioApp>) -> Result<u64, String> {
    std::thread::sleep(std::time::Duration::from_millis(400));
    h.try_run().map_err(|e| format!("{e:?}"))
}

#[test]
fn a_pointer_resting_on_a_results_chart_does_not_repaint_continuously() {
    use openflume_app::state::workspace::AppTab;
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut().seed_plot_for_tests();
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    let plot_id = h.state().store.results().active_plot_id.clone().unwrap();
    // A point inside the first chart.
    let on_chart = h
        .state()
        .results_ui_for_tests()
        .chart_state(&plot_id)
        .expect("the chart was drawn")
        .plot_rects()[0]
        .lerp_inside(egui::vec2(0.3, 0.5));
    h.hover_at(on_chart);
    h.run_steps(3);
    let frames = idle_frames(&mut h).expect("the app goes idle with the pointer on a chart");
    // a tooltip fading in is a handful of frames, not a stream
    assert!(frames <= 10, "{frames} frames");
    // Moving still repaints (the crosshair rule follows the pointer).
    h.hover_at(on_chart + egui::vec2(60.0, 0.0));
    assert!(h.try_run().is_ok());
}

// ── keys behind dialogs and while typing ───────────────────────────────

#[test]
fn delete_and_undo_do_not_reach_the_canvas_behind_a_dialog() {
    use openflume_app::state::selection::Selection;
    let mut h = harness(app_for("three-pipe-junction"));
    h.run_steps(3);
    let id = h.state().store.config().nodes[0].id.clone();
    h.state_mut().store.set_selection(Selection::Node(id));
    h.run_steps(2);
    let nodes = h.state().store.config().nodes.len();
    h.get_by_label("About OpenFLUME").click();
    h.run_steps(3);
    h.key_press(Key::Delete);
    h.run_steps(2);
    h.key_press(Key::Backspace);
    h.run_steps(2);
    assert_eq!(
        h.state().store.config().nodes.len(),
        nodes,
        "Delete behind the About dialog must not delete the selection"
    );
    let undo = h.state().store.can_undo();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(2);
    assert_eq!(h.state().store.can_undo(), undo, "no undo behind a dialog");
    // closed, the same key acts again (the guard is the dialog, not the key)
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.key_press(Key::Delete);
    h.run_steps(2);
    assert_eq!(h.state().store.config().nodes.len(), nodes - 1);
}

#[test]
fn the_chart_arrow_keys_do_not_fire_while_typing_in_a_field() {
    use openflume_app::state::workspace::AppTab;
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(2);
    h.get_by_label("Run").click();
    h.run_steps(4);
    h.state_mut().seed_plot_for_tests();
    h.state_mut().store.set_time_index(Some(10));
    h.state_mut().store.set_active_tab(AppTab::Results);
    h.run_steps(4);
    let plot_id = h.state().store.results().active_plot_id.clone().unwrap();
    let on_chart = h
        .state()
        .results_ui_for_tests()
        .chart_state(&plot_id)
        .expect("the chart was drawn")
        .plot_rects()[0]
        .center();
    // the probe is real: over the chart, ArrowRight steps the cursor
    h.hover_at(on_chart);
    h.run_steps(2);
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    assert_eq!(h.state().store.results().time_index, Some(11));
    // typing in the network name with the pointer resting on the chart
    h.ctx
        .memory_mut(|m| m.request_focus(egui::Id::new("network-name")));
    h.run_steps(2);
    assert!(h.ctx.wants_keyboard_input(), "the name field has focus");
    h.key_press(Key::ArrowRight);
    h.run_steps(2);
    assert_eq!(
        h.state().store.results().time_index,
        Some(11),
        "the arrow key moved the text caret, not the time cursor"
    );
}

// ── outline variant picker ─────────────────────────────────────────────

#[test]
fn renaming_a_variant_keeps_the_picker_open_and_is_not_resumed_after_closing() {
    let mut store = Store::in_memory();
    store.load_example(example_by_slug("tank-blowdown").unwrap().load().unwrap());
    let vid = store.create_variant("V1");
    store.set_active_variant(None);
    let mut h = harness(StudioApp::with_store(
        Box::new(TestPlatform::default()),
        store,
    ));
    h.run_steps(3);
    h.get_by_label_contains("Variant: Base").click();
    h.run_steps(3);
    h.get_by_label("Rename variant").click();
    h.run_steps(3);
    assert!(
        h.query_by_label("Rename variant").is_some(),
        "the picker stays open after Rename"
    );
    assert!(h.ctx.wants_keyboard_input(), "the name field has focus");
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("Hot day".into()));
    h.run_steps(1);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().store.variant(&vid).unwrap().name, "Hot day");
    // start a rename, then click outside: the picker closes and a reopen
    // shows the list again, not a stale name field
    h.get_by_label("Rename variant").click();
    h.run_steps(3);
    click_at(&mut h, pos2(800.0, 600.0));
    assert!(h.query_by_label("Rename variant").is_none(), "closed");
    h.get_by_label_contains("Variant: Base").click();
    h.run_steps(3);
    assert!(!h.ctx.wants_keyboard_input(), "no rename resumed on reopen");
    assert!(h.query_by_label_contains("Hot day").is_some());
}

#[test]
fn the_canvas_view_options_stay_open_while_toggling_and_close_outside() {
    let mut h = harness(app_for("tank-blowdown"));
    h.run_steps(3);
    h.get_by_label_contains("View").click();
    h.run_steps(3);
    h.get_by_label("Hide fluid nodes").click();
    h.run_steps(3);
    assert!(!h.state().store.prefs.canvas_visibility.fluid_nodes);
    assert!(
        h.query_by_label("Hide thermal nodes").is_some(),
        "the list stays open after a toggle"
    );
    assert!(
        h.query_by_label("Show fluid nodes").is_some(),
        "the eye flipped"
    );
    h.get_by_label("Hide thermal nodes").click();
    h.run_steps(3);
    assert!(!h.state().store.prefs.canvas_visibility.thermal_nodes);
    click_at(&mut h, pos2(900.0, 650.0));
    assert!(
        h.query_by_label("Show thermal nodes").is_none(),
        "closed by a click outside"
    );
    h.get_by_label_contains("View").click();
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(
        h.query_by_label("Show thermal nodes").is_none(),
        "closed by Escape"
    );
}

// ── formula autocomplete ───────────────────────────────────────────────

mod formula_popup {
    use super::*;
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use openflume_app::state::selection::Selection;
    use openflume_core::schema::{BranchComponent, Param};

    const EXPR: &str = "pipe('b1').diameter * 2";

    fn field_with_typed(suffix: &str) -> Harness<'static, StudioApp> {
        let mut s = store();
        s.update_branch("b1", |b| {
            if let BranchComponent::Pipe { length, .. } = &mut b.component {
                *length = Param::Expr { expr: EXPR.into() };
            }
        });
        s.set_selection(Selection::Branch("b1".into()));
        let mut h = harness(StudioApp::with_store(Box::new(TestPlatform::default()), s));
        h.run_steps(4);
        h.query_all_by_role(Role::TextInput)
            .find(|n| n.value().as_deref() == Some(EXPR))
            .expect("the length field")
            .click();
        h.run_steps(3);
        h.key_press(Key::End);
        h.run_steps(1);
        h.event(egui::Event::Text(suffix.into()));
        h.run_steps(3);
        h
    }

    fn field_text(h: &Harness<'static, StudioApp>) -> String {
        h.query_all_by_role(Role::TextInput)
            .find_map(|n| n.value().filter(|v| v.starts_with(EXPR)))
            .expect("the field")
    }

    fn model_length(h: &Harness<'static, StudioApp>) -> String {
        match &h.state().store.config().branches[0].component {
            BranchComponent::Pipe {
                length: Param::Expr { expr },
                ..
            } => expr.clone(),
            other => panic!("not a formula: {other:?}"),
        }
    }

    #[test]
    fn clicking_a_suggestion_inserts_it_like_tab_and_commits_nothing() {
        // Tab accepts the first suggestion: the reference result.
        let mut by_tab = field_with_typed(" + pip");
        by_tab.key_press(Key::Tab);
        by_tab.run_steps(3);
        let want = field_text(&by_tab);
        assert_ne!(want, format!("{EXPR} + pip"), "Tab completed something");

        let mut h = field_with_typed(" + pip");
        let row = h
            .get_all_by_label("pipe  ")
            .find(|n| n.accesskit_node().role() != Role::TextInput)
            .expect("the suggestion row")
            .rect()
            .center();
        click_at(&mut h, row);
        assert_eq!(field_text(&h), want, "the click inserted the suggestion");
        assert_eq!(
            model_length(&h),
            EXPR,
            "the half-typed text was not committed to the model"
        );
        assert!(h.ctx.wants_keyboard_input(), "the field keeps focus");
        // a click away still commits what is in the field
        click_at(&mut h, pos2(700.0, 650.0));
        assert!(!h.ctx.wants_keyboard_input());
    }
}
