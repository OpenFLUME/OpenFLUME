//! Schedule pasting, the Extensibility JSON editors, zoom tiers, workspace
//! layout, canvas visibility, the component registry and the command-palette
//! list.

use openflume_app::state::component_registry::{default_component, default_conductor};
use openflume_app::state::palette::{
    CommandAction, MAX_PALETTE_ROWS, build_commands, filter_commands,
};
use openflume_app::state::persistence::{
    CanvasVisibility, KEY_CANVAS_VISIBILITY, KEY_SHOW_LABELS, MemoryStorage, Prefs, Storage,
};
use openflume_app::state::schedule_parse::*;
use openflume_app::state::selection::Selection;
use openflume_app::state::settings_json::{AdvancedSection, parse_advanced_config_json};
use openflume_app::state::units::QuantityKind;
use openflume_app::state::workspace::{AppTab, SETTINGS_TABS, SettingsTab, show_canvas_sidebars};
use openflume_app::state::zoom_tiers::*;
use serde_json::json;

fn rows(cells: &[[&str; 2]]) -> Vec<Vec<String>> {
    cells
        .iter()
        .map(|r| r.iter().map(|c| c.to_string()).collect())
        .collect()
}

// ── scheduleParse ──────────────────────────────────────────────────────

#[test]
fn parse_delimited_handles_tsv_csv_and_mixed_line_endings() {
    assert_eq!(
        parse_delimited("0\t100\n1\t90"),
        rows(&[["0", "100"], ["1", "90"]])
    );
    assert_eq!(
        parse_delimited("0,100\r\n1,90\r"),
        rows(&[["0", "100"], ["1", "90"]])
    );
    assert_eq!(
        parse_delimited("0, 100\n\n1, 90\n"),
        rows(&[["0", "100"], ["1", "90"]])
    );
    // A tab anywhere on the line wins over commas (Excel paste style).
    assert_eq!(parse_delimited("a\tb,c"), rows(&[["a", "b,c"]]));
}

#[test]
fn cells_to_schedule_converts_display_units_to_si() {
    // Tolerance: the unit factors are exact decimal constants; 1e-9 relative is
    // far looser than f64 rounding and tighter than any display precision.
    let r = cells_to_schedule(
        &rows(&[["0", "150"], ["2", "101.325"]]),
        QuantityKind::Time,
        QuantityKind::Pressure,
        "s",
        "kPa",
    );
    assert_eq!(r.skipped, 0);
    assert!((r.rows[0][1] - 150_000.0).abs() < 1e-6);
    assert!((r.rows[1][1] - 101_325.0).abs() < 1e-6);
    // °C → K (offset unit), reference 293.15 K.
    let t = cells_to_schedule(
        &rows(&[["0", "20"]]),
        QuantityKind::Time,
        QuantityKind::Temperature,
        "s",
        "C",
    );
    assert!((t.rows[0][1] - 293.15).abs() < 1e-9);
}

#[test]
fn skips_header_lines_and_malformed_rows_counting_them() {
    let r = parse_schedule_text(
        "Time\tPressure\n0\t100\nabc\t50\n1\n2\t90\n",
        QuantityKind::Time,
        QuantityKind::Pressure,
        "s",
        "Pa",
    );
    assert_eq!(r.rows, vec![[0.0, 100.0], [2.0, 90.0]]);
    assert_eq!(r.skipped, 3);
}

#[test]
fn rejects_cells_with_trailing_garbage_instead_of_truncating() {
    let r = parse_schedule_text(
        "10 ft\t100\n0\t1.5e3Pa\n1\t90\n",
        QuantityKind::Time,
        QuantityKind::Pressure,
        "s",
        "Pa",
    );
    assert_eq!(r.rows, vec![[1.0, 90.0]]);
    assert_eq!(r.skipped, 2);
    let sci = cells_to_schedule(
        &rows(&[["1.5e3", "2"]]),
        QuantityKind::Time,
        QuantityKind::Pressure,
        "s",
        "Pa",
    );
    assert_eq!(sci.rows, vec![[1500.0, 2.0]]);
    assert_eq!(sci.skipped, 0);
}

#[test]
fn first_monotonic_violation_finds_the_first_out_of_order_row() {
    assert_eq!(
        first_monotonic_violation(&[[0.0, 1.0], [1.0, 2.0], [3.0, 4.0]]),
        None
    );
    assert_eq!(
        first_monotonic_violation(&[[0.0, 1.0], [3.0, 2.0], [2.0, 4.0]]),
        Some(2)
    );
    assert_eq!(
        first_monotonic_violation(&[[0.0, 1.0], [0.0, 5.0]]),
        None,
        "equal x is allowed here"
    );
}

#[test]
fn has_duplicate_x_detects_repeated_x_values() {
    assert!(!has_duplicate_x(&[[0.0, 1.0], [1.0, 2.0]]));
    assert!(has_duplicate_x(&[[0.0, 1.0], [0.0, 2.0]]));
}

// ── settingsJson ───────────────────────────────────────────────────────

#[test]
fn advanced_json_parses_the_expected_section_containers() {
    assert_eq!(
        parse_advanced_config_json(AdvancedSection::Registers, r#"{"count": 1}"#),
        Ok(json!({"count": 1}))
    );
    assert_eq!(
        parse_advanced_config_json(AdvancedSection::Logic, r#"[{"id":"tick","when":"t > 1"}]"#),
        Ok(json!([{"id": "tick", "when": "t > 1"}]))
    );
    assert_eq!(
        parse_advanced_config_json(AdvancedSection::Controllers, "[]"),
        Ok(json!([]))
    );
}

#[test]
fn advanced_json_returns_local_errors_for_invalid_json_and_shapes() {
    assert!(parse_advanced_config_json(AdvancedSection::Logic, "{").is_err());
    assert_eq!(
        parse_advanced_config_json(AdvancedSection::Registers, r#"{"count":"one"}"#),
        Err("Register values must be finite numbers.".to_string())
    );
    assert_eq!(
        parse_advanced_config_json(AdvancedSection::Controllers, "{}"),
        Err("Controllers must be a JSON array.".to_string())
    );
}

// ── zoomTiers ──────────────────────────────────────────────────────────

const ALL_TIERS: [ZoomTier; 4] = [
    ZoomTier::Full,
    ZoomTier::Names,
    ZoomTier::Sparse,
    ZoomTier::Hidden,
];

#[allow(clippy::fn_params_excessive_bools)]
fn name(tier: ZoomTier, selected: bool, hovered: bool, pinned: bool, culled: bool) -> bool {
    shows_node_name(tier, true, selected, hovered, pinned, culled)
}

#[test]
fn zoom_tier_steps_down_through_the_density_ladder() {
    assert_eq!(zoom_tier(1.5, false), ZoomTier::Full);
    assert_eq!(zoom_tier(ZOOM_TIER_FULL, false), ZoomTier::Full);
    assert_eq!(zoom_tier(0.5, false), ZoomTier::Names);
    assert_eq!(zoom_tier(0.35, false), ZoomTier::Sparse);
    assert_eq!(zoom_tier(0.1, false), ZoomTier::Hidden);
}

#[test]
fn dense_graphs_escalate_the_full_and_names_thresholds() {
    assert_eq!(zoom_tier(0.65, false), ZoomTier::Full);
    assert_eq!(zoom_tier(0.65, true), ZoomTier::Names);
    assert_eq!(zoom_tier(0.5, false), ZoomTier::Names);
    assert_eq!(zoom_tier(0.5, true), ZoomTier::Sparse);
    assert_eq!(DENSE_ELEMENT_COUNT, 50);
}

#[test]
fn names_draw_at_full_detail_even_if_culled() {
    assert!(name(ZoomTier::Full, false, false, false, false));
    assert!(name(ZoomTier::Full, false, false, false, true));
}

#[test]
fn the_declutter_verdict_applies_at_the_names_tier_but_selection_outranks_it() {
    assert!(name(ZoomTier::Names, false, false, false, false));
    assert!(!name(ZoomTier::Names, false, false, false, true));
    assert!(name(ZoomTier::Names, true, false, false, true));
}

#[test]
fn sparse_keeps_only_pointed_at_and_pinned_names() {
    assert!(!name(ZoomTier::Sparse, false, false, false, false));
    assert!(name(ZoomTier::Sparse, false, true, false, false));
    assert!(name(ZoomTier::Sparse, true, false, false, false));
    assert!(name(ZoomTier::Sparse, false, false, true, false));
}

#[test]
fn hidden_keeps_only_the_selection() {
    assert!(!name(ZoomTier::Hidden, false, true, true, false));
    assert!(name(ZoomTier::Hidden, true, false, false, false));
}

#[test]
fn labels_off_beats_every_reason_a_name_would_otherwise_show() {
    for tier in ALL_TIERS {
        assert!(!shows_node_name(tier, false, true, true, true, false));
    }
}

#[test]
fn readout_chips_draw_at_full_detail_only_and_follow_the_labels_toggle() {
    assert!(shows_node_chip(ZoomTier::Full, true, true));
    for tier in ALL_TIERS.into_iter().filter(|t| *t != ZoomTier::Full) {
        assert!(!shows_node_chip(tier, true, true));
    }
    assert!(
        !shows_node_chip(ZoomTier::Full, true, false),
        "nothing to show"
    );
    assert!(
        !shows_node_chip(ZoomTier::Full, false, true),
        "labels off hides readouts too"
    );
}

#[test]
fn show_labels_defaults_to_shown_and_round_trips() {
    let storage = MemoryStorage::default();
    assert!(Prefs::load(&storage).show_labels);
    let mut p = Prefs::load(&storage);
    p.show_labels = false;
    p.save_show_labels(&storage);
    assert!(!Prefs::load(&storage).show_labels);
    p.show_labels = true;
    p.save_show_labels(&storage);
    assert!(Prefs::load(&storage).show_labels);
    storage.set(KEY_SHOW_LABELS, "0").unwrap();
    assert!(!Prefs::load(&storage).show_labels);
}

// ── workspaceLayout ────────────────────────────────────────────────────

#[test]
fn the_canvas_sidebars_show_on_the_model_tab_only() {
    assert!(show_canvas_sidebars(AppTab::Editor));
    for tab in [AppTab::Config, AppTab::Sweep, AppTab::Results] {
        assert!(!show_canvas_sidebars(tab), "{tab:?}");
    }
}

#[test]
fn a_subnetwork_tab_keeps_the_canvas_chrome_and_leaving_clears_it() {
    let mut s = openflume_app::state::store::Store::in_memory();
    s.open_group_tab("g1");
    assert_eq!(s.view.active_tab, AppTab::Editor);
    assert_eq!(s.view.active_group_tab.as_deref(), Some("g1"));
    assert!(show_canvas_sidebars(s.view.active_tab));
    s.set_active_tab(AppTab::Sweep);
    assert_eq!(s.view.active_group_tab, None);
    assert!(!show_canvas_sidebars(s.view.active_tab));
    // Re-selecting the still-open tab restores the canvas chrome (the test sets
    // the active tab directly, as the tab strip does).
    s.set_active_group_tab(Some("g1".into()));
    s.view.active_tab = AppTab::Editor;
    assert!(show_canvas_sidebars(s.view.active_tab));
}

#[test]
fn setup_lands_on_solver_and_lists_each_section_once() {
    assert_eq!(SettingsTab::default(), SettingsTab::Solver);
    assert_eq!(SETTINGS_TABS[0].id, SettingsTab::Solver);
    let ids: std::collections::HashSet<_> = SETTINGS_TABS.iter().map(|t| t.id).collect();
    assert_eq!(ids.len(), SETTINGS_TABS.len());
}

// ── canvasVisibility ───────────────────────────────────────────────────

#[test]
fn canvas_visibility_defaults_to_everything_shown() {
    let p = Prefs::load(&MemoryStorage::default());
    assert_eq!(p.canvas_visibility, CanvasVisibility::default());
    assert!(p.canvas_visibility.all_shown());
}

#[test]
fn a_partial_hide_round_trips_through_save_and_load() {
    let storage = MemoryStorage::default();
    let mut p = Prefs::load(&storage);
    p.canvas_visibility = CanvasVisibility {
        thermal_nodes: false,
        radiation: false,
        ..Default::default()
    };
    p.save_canvas_visibility(&storage);
    let loaded = Prefs::load(&storage).canvas_visibility;
    assert_eq!(loaded, p.canvas_visibility);
    assert!(!loaded.all_shown());
}

#[test]
fn an_older_persisted_preference_merges_over_the_current_defaults() {
    let storage = MemoryStorage::default();
    storage
        .set(KEY_CANVAS_VISIBILITY, r#"{"fluidNodes":false}"#)
        .unwrap();
    let v = Prefs::load(&storage).canvas_visibility;
    assert!(!v.fluid_nodes);
    assert!(
        v.radiation,
        "a kind added after the preference was saved comes back shown"
    );
    assert!(v.thermal_nodes);
}

#[test]
fn malformed_visibility_storage_falls_back_to_defaults() {
    let storage = MemoryStorage::default();
    storage.set(KEY_CANVAS_VISIBILITY, "not json").unwrap();
    assert_eq!(
        Prefs::load(&storage).canvas_visibility,
        CanvasVisibility::default()
    );
}

// ── componentRegistry ──────────────────────────────────────────────────

#[test]
fn declarative_registry_defaults_for_dp_table_custom_resistance_and_user_component() {
    let to_json = |t: &str| serde_json::to_value(default_component(t).unwrap()).unwrap();
    assert_eq!(
        to_json("dpTable"),
        json!({"type": "dpTable", "points": [[0.0, 0.0], [1.0, 1000.0]], "extrapolate": "clamp"})
    );
    assert_eq!(
        to_json("customResistance"),
        json!({"type": "customResistance", "k": 1.0, "area": 0.001})
    );
    assert_eq!(
        to_json("userComponent"),
        json!({"type": "userComponent", "component": "", "params": {}, "area": 0.001})
    );
}

#[test]
fn every_registered_component_and_conductor_has_a_default_that_round_trips() {
    for def in openflume_app::state::component_registry::BRANCH_COMPONENTS {
        let c = default_component(def.id).unwrap_or_else(|| panic!("no default for {}", def.id));
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["type"], def.id);
        let back: openflume_core::schema::BranchComponent = serde_json::from_value(v).unwrap();
        assert_eq!(back, c, "{}", def.id);
    }
    for kind in ["conduction", "convection", "radiation"] {
        assert!(default_conductor(kind).is_some(), "{kind}");
    }
}

// ── command palette ────────────────────────────────────────────────────

#[test]
fn the_palette_lists_static_actions_then_one_jump_per_element() {
    let cfg = common::cfg("Palette");
    let cmds = build_commands(&cfg, false);
    assert_eq!(cmds[0].action, CommandAction::Run);
    assert!(
        cmds.iter()
            .any(|c| c.action == CommandAction::Jump(Selection::Node("A".into())))
    );
    assert!(
        cmds.iter()
            .any(|c| c.action == CommandAction::Jump(Selection::Branch("b1".into())))
    );
    let running = build_commands(&cfg, true);
    assert_eq!(running[0].action, CommandAction::CancelRun);
}

#[test]
fn the_desktop_palette_offers_the_command_line_tool() {
    use openflume_app::state::cli_tool::CliToolAction;
    let cmds = build_commands(&common::cfg("Palette"), false);
    let hits = filter_commands(&cmds, "command-line tool");
    assert_eq!(
        hits[0].action,
        CommandAction::CliTool(CliToolAction::Install)
    );
    assert_eq!(
        hits.iter()
            .any(|c| c.action == CommandAction::CliTool(CliToolAction::Uninstall)),
        cfg!(target_os = "macos"),
        "Uninstall is a macOS command; the installers own the PATH elsewhere"
    );
}

#[test]
fn palette_filtering_matches_label_and_keywords_case_insensitively() {
    let cmds = build_commands(&common::cfg("Palette"), false);
    let hits = filter_commands(&cmds, "  SETTINGS ");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].action, CommandAction::OpenSetup);
    let by_label = filter_commands(&cmds, "go to node a");
    assert_eq!(by_label.len(), 1);
    assert!(filter_commands(&cmds, "zzzz").is_empty());
    assert!(filter_commands(&cmds, "").len() <= MAX_PALETTE_ROWS);
}

mod common;

#[test]
fn show_grid_defaults_to_shown_and_round_trips() {
    let storage = MemoryStorage::default();
    assert!(Prefs::load(&storage).show_grid);
    let mut p = Prefs::load(&storage);
    p.show_grid = false;
    p.save_show_grid(&storage);
    assert!(!Prefs::load(&storage).show_grid);
    p.show_grid = true;
    p.save_show_grid(&storage);
    assert!(Prefs::load(&storage).show_grid);
}
