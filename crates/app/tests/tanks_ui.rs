//! Two-zone tanks in the editor: creation from Parts through the New
//! two-zone tank dialog, the tank glyph, selection, the property panel,
//! wall-band picks, delete and its cascade, duplicate, copy / paste, search,
//! the model table data, sweeps, results channels and the `.fn` text round
//! trip.
mod common;

use common::*;
use egui::{Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::channels::{ChannelEntity, ChannelField, list_channels};
use openflume_app::state::entity_summary::{GlyphSpec, summarize_entity};
use openflume_app::state::palette::{CommandAction, build_commands};
use openflume_app::state::selection::{EntityKind, MultiItem, Selection};
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::solver_runner::{RunEvent, SolverRunner};
use openflume_app::state::store::{ClipPayload, Placement, Store};
use openflume_app::state::sweep::targets::{
    apply_sweep_value, list_sweep_targets, resolve_sweep_target,
};
use openflume_app::state::sweep::types::{SweepTarget, SweepValue};
use openflume_app::state::tank_ui::{BandSlot, TankEntry, side_h, tank_level};
use openflume_app::state::validation::match_selection_from_error;
use openflume_app::ui::StudioApp;
use openflume_core::schema::{NetworkConfig, Tank};
use openflume_core::text::{parse_text, serialize_text};

type H = Harness<'static, StudioApp>;

const LH2: &str = "lh2-tank-no-vent-fill-two-zone-tank";
const N2O: &str = "n2o-self-pressurizing-feed-two-zone-tank";

fn example(slug: &str) -> NetworkConfig {
    openflume_app::state::examples::example_by_slug(slug)
        .unwrap()
        .load()
        .unwrap()
}

fn store_with(config: NetworkConfig) -> Store {
    let mut store = Store::in_memory();
    store.new_network_from(config);
    store
}

fn ready(config: NetworkConfig) -> H {
    let app = StudioApp::with_store(Box::new(TestPlatform::default()), store_with(config));
    let mut h = Harness::builder()
        .with_size(egui::vec2(1360.0, 860.0))
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|_cc| app);
    h.run_steps(4);
    h
}

fn tank<'a>(cfg: &'a NetworkConfig, id: &str) -> Option<&'a Tank> {
    cfg.tanks.iter().flatten().find(|t| t.id == id)
}

fn tanks(store: &Store) -> Vec<Tank> {
    store.config().tanks.clone().unwrap_or_default()
}

/// The entry the tests type: fill limits 0.05 / 0.95, h 10 and 2 W/(m²·K),
/// standard gravity.
const ENTRY: TankEntry = TankEntry {
    fill_limits: [0.05, 0.95],
    liquid_h: 10.0,
    vapor_h: 2.0,
    acceleration: 9.80665,
};

fn empty() -> NetworkConfig {
    decode(serde_json::json!({
        "meta": { "name": "Tank", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.1, "endTime": 1,
                      "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [],
        "branches": []
    }))
}

fn solve(config: &NetworkConfig) -> SolveOutput {
    let mut runner = SolverRunner::inline();
    runner.submit(config.clone(), config.settings.mode).unwrap();
    for ev in runner.poll() {
        if let RunEvent::Done(out) = ev.event {
            return out;
        }
    }
    panic!("the solve did not finish")
}

fn click_at(h: &mut H, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(3);
}

fn click_label(h: &mut H, label: &str) {
    let at = h
        .query_all_by_label(label)
        .map(|n| n.rect())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap_or_else(|| panic!("nothing labelled {label}"))
        .center();
    click_at(h, at);
}

/// Type `text` into the text field labelled `label` and commit with Enter.
fn type_into(h: &mut H, label: &str, text: &str) {
    let at = h
        .get_all_by(|n| {
            n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some(label)
        })
        .next()
        .unwrap_or_else(|| panic!("no field {label}"))
        .rect();
    click_at(h, at.center());
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.to_string()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

#[test]
fn a_tank_from_parts_asks_for_its_limits_and_coefficients_first() {
    let mut h = ready(empty());
    h.state_mut()
        .set_left_tab(openflume_app::ui::app::LeftTab::Parts);
    h.run_steps(3);
    click_label(&mut h, "Two-zone tank");
    let rect = h.state_mut().canvas_for_tests().rect;
    click_at(&mut h, rect.min + egui::vec2(200.0, 200.0));
    assert!(
        h.state().store.view.new_tank.is_some(),
        "the click opens the dialog"
    );
    assert!(h.query_by_label("New two-zone tank").is_some());
    assert!(tanks(&h.state().store).is_empty(), "nothing is made yet");

    // Create with empty fields keeps the dialog open with the reason.
    let depth = h.state().store.undo_depth();
    click_label(&mut h, "Create tank");
    assert!(h.state().store.view.new_tank.is_some());
    assert!(h.query_by_label("Enter the lower fill limit").is_some());
    assert_eq!(h.state().store.undo_depth(), depth);

    if let Some(p) = h.state_mut().store.view.new_tank.as_mut() {
        p.draft.min_fill = "0.05".into();
        p.draft.max_fill = "0.95".into();
        p.draft.liquid_h = "10".into();
        p.draft.vapor_h = "2".into();
        p.draft.acceleration = "9.80665".into();
    }
    h.run_steps(2);
    click_label(&mut h, "Create tank");
    assert!(h.state().store.view.new_tank.is_none());
    let store = &h.state().store;
    let made = tanks(store);
    assert_eq!(made.len(), 1);
    let t = &made[0];
    assert_eq!(t.id, "tank1");
    assert_eq!(t.fill_limits, [0.05, 0.95]);
    assert_eq!(side_h(&t.interface.liquid_side), Some(10.0));
    assert_eq!(side_h(&t.interface.vapor_side), Some(2.0));
    let node = |id: &str| store.config().nodes.iter().find(|n| n.id == id).unwrap();
    let (liq, ull) = (node(t.liquid.as_str()), node(t.ullage.as_str()));
    assert_eq!((liq.quality, ull.quality), (Some(0.0), Some(1.0)));
    assert!(ull.y < liq.y, "the ullage sits above the liquid");
    assert_eq!(store.selection(), &Selection::Tank("tank1".into()));
    assert_eq!(store.undo_depth(), depth + 1, "one undo step");
    assert!(
        openflume_core::validate::tanks::validate_tanks(store.config()).is_empty(),
        "{:?}",
        openflume_core::validate::tanks::validate_tanks(store.config())
    );
    h.run_steps(3);
    assert!(
        h.query_by_label("Lower fill limit").is_some(),
        "the tank panel"
    );
    h.state_mut().store.undo();
    assert!(tanks(&h.state().store).is_empty());
    assert_eq!(h.state().store.config().nodes.len(), 0, "the zones go too");
}

#[test]
fn canceling_the_dialog_makes_nothing() {
    let mut h = ready(empty());
    h.state_mut()
        .store
        .request_new_tank(Placement::Pointer(200.0, 200.0), None);
    h.run_steps(3);
    click_label(&mut h, "Cancel");
    assert!(h.state().store.view.new_tank.is_none());
    assert!(tanks(&h.state().store).is_empty());
    assert!(h.state().store.config().nodes.is_empty());
}

#[test]
fn panel_edits_reach_the_tank_and_round_trip_through_the_text() {
    let mut h = ready(example(N2O));
    h.state_mut()
        .store
        .set_selection(Selection::Tank("runTank".into()));
    h.run_steps(4);
    let depth = h.state().store.undo_depth();
    type_into(&mut h, "Lower fill limit", "0.05");
    let cfg = h.state().store.config().clone();
    assert_eq!(tank(&cfg, "runTank").unwrap().fill_limits, [0.05, 0.98]);
    assert_eq!(h.state().store.undo_depth(), depth + 1, "one undo step");
    let text = serialize_text(&cfg);
    assert_eq!(parse_text(&text).document.as_ref(), Some(&cfg));

    // A tank made in the editor survives the text view.
    let mut store = store_with(example(N2O));
    let id = store.place_tank(Placement::Pointer(300.0, 300.0), None, ENTRY);
    store.update_tank(id.as_str(), |t| t.label = Some("Tank \"A\"".into()));
    let text = store.model_text().to_string();
    assert!(text.contains("tank \"tank1\" twoZone data:"), "{text}");
    assert_eq!(parse_text(&text).document.as_ref(), Some(store.config()));
    assert!(store.set_model_text(&text));
    assert_eq!(
        tank(store.config(), "tank1").unwrap().label.as_deref(),
        Some("Tank \"A\"")
    );
}

#[test]
fn wall_bands_are_added_and_picked() {
    let mut store = store_with(example(LH2));
    let before = tank(store.config(), "tank").unwrap().wall_bands.len();
    assert!(store.add_tank_band("tank"));
    let band = before;
    // A fluid node is refused as the band's solid; a solid node is taken.
    assert!(
        store
            .set_tank_band_field("tank", band, BandSlot::Solid, "tankLiq")
            .is_err()
    );
    store
        .set_tank_band_field("tank", band, BandSlot::Solid, "ihxs1")
        .unwrap();
    // The pick on the canvas fills the waiting slot and keeps the tank.
    store.set_tank_pick(Some(openflume_app::state::tank_ui::BandPick {
        tank: "tank".into(),
        band,
        slot: BandSlot::LiquidConductor,
    }));
    store.tank_pick_click("ihxLiqTie1").unwrap();
    assert!(store.view.tank_pick.is_none());
    assert_eq!(store.selection(), &Selection::Tank("tank".into()));
    let t = tank(store.config(), "tank").unwrap();
    assert_eq!(t.wall_bands[band].solid, "ihxs1");
    assert_eq!(t.wall_bands[band].liquid_conductor, "ihxLiqTie1");
}

#[test]
fn deleting_a_zone_or_a_band_element_cascades() {
    // Deleting the tank keeps its zones.
    let mut store = store_with(example(N2O));
    let nodes = store.config().nodes.len();
    store.set_selection(Selection::Tank("runTank".into()));
    assert!(store.delete_selection());
    assert!(tanks(&store).is_empty());
    assert_eq!(store.config().nodes.len(), nodes);
    store.undo();
    assert_eq!(tanks(&store).len(), 1);

    // Deleting a zone deletes the tank.
    store.set_selection(Selection::Node("runUllage".into()));
    assert!(store.delete_selection());
    assert!(tanks(&store).is_empty());

    // Deleting a band's solid drops the band; a band conductor is cleared.
    let mut store = store_with(example(LH2));
    let bands = tank(store.config(), "tank").unwrap().wall_bands.clone();
    store.set_selection(Selection::SolidNode("wall1".into()));
    assert!(store.delete_selection());
    let t = tank(store.config(), "tank").unwrap();
    assert_eq!(t.wall_bands.len(), bands.len() - 1);
    assert!(t.wall_bands.iter().all(|b| b.solid != "wall1"));
    store.undo();
    store.set_selection(Selection::Conductor("wallLiq2".into()));
    assert!(store.delete_selection());
    let t = tank(store.config(), "tank").unwrap();
    assert_eq!(t.wall_bands.len(), bands.len());
    let b = t.wall_bands.iter().find(|b| b.solid == "wall2").unwrap();
    assert_eq!(b.liquid_conductor, "");
}

#[test]
fn duplicate_copy_and_paste_carry_tanks() {
    let mut store = store_with(example(N2O));
    let nodes = store.config().nodes.len();
    store.set_selection(Selection::Tank("runTank".into()));
    let counts = store.duplicate_selection().unwrap();
    assert_eq!((counts.nodes, counts.tanks), (2, 1));
    let cfg = store.config().clone();
    assert_eq!(cfg.nodes.len(), nodes + 2);
    let dup = &cfg.tanks.as_ref().unwrap()[1];
    assert_ne!(dup.id, "runTank");
    assert_eq!(
        dup.label.as_deref(),
        Some("Run tank (5 L, saturated N2O) copy")
    );
    assert!(cfg.nodes[nodes..].iter().any(|n| n.id == dup.liquid));
    assert!(cfg.nodes[nodes..].iter().any(|n| n.id == dup.ullage));
    assert_eq!(dup.fill_limits, [0.02, 0.98]);
    store.undo();

    // Copy both zones, paste: the tank comes along, one undo step.
    store.set_selection(Selection::Multi(vec![
        MultiItem::Node("runLiquid".into()),
        MultiItem::Node("runUllage".into()),
    ]));
    let clip = store.copy_selection().unwrap();
    assert_eq!(clip.tanks.len(), 1);
    let clip = ClipPayload::from_text(&clip.to_text()).unwrap();
    let depth = store.undo_depth();
    store.paste_clip(&clip).unwrap();
    assert_eq!(store.undo_depth(), depth + 1);
    let cfg = store.config().clone();
    let pasted = &cfg.tanks.as_ref().unwrap()[1];
    assert_ne!(pasted.id, "runTank");
    assert_ne!(pasted.liquid, "runLiquid");
    assert!(store.notice().contains("1 tank"), "{}", store.notice());

    // One zone alone leaves the tank behind.
    store.set_selection(Selection::Node("runLiquid".into()));
    assert!(store.copy_selection().unwrap().tanks.is_empty());

    // A copied tank keeps a wall band only with its solid and conductors.
    let mut store = store_with(example(LH2));
    store.set_selection(Selection::Tank("tank".into()));
    let clip = store.copy_selection().unwrap();
    assert_eq!(clip.tanks.len(), 1);
    store.paste_clip(&clip).unwrap();
    let cfg = store.config().clone();
    let pasted = cfg.tanks.as_ref().unwrap().last().unwrap();
    assert_ne!(pasted.id, "tank");
    assert!(pasted.wall_bands.is_empty(), "the walls were not copied");
}

#[test]
fn search_summary_validation_and_sweeps_find_tanks() {
    let cfg = example(N2O);
    let jump = build_commands(&cfg, false)
        .into_iter()
        .find(|c| c.label.contains("Go to tank runTank"))
        .expect("the palette lists the tank");
    assert_eq!(
        jump.action,
        CommandAction::Jump(Selection::Tank("runTank".into()))
    );
    let summary = summarize_entity(&cfg, EntityKind::Tank, "runTank", None).unwrap();
    assert_eq!(summary.glyph, GlyphSpec::Tank);
    assert_eq!(
        match_selection_from_error("Tank runTank needs fill limits in [0, 1]", &cfg),
        Some(Selection::Tank("runTank".into()))
    );

    let targets: Vec<SweepTarget> = list_sweep_targets(&cfg)
        .into_iter()
        .map(|d| d.target().clone())
        .filter(|t| matches!(t, SweepTarget::Tank { .. }))
        .collect();
    assert_eq!(
        targets,
        [
            "interface.liquidSide.h",
            "interface.vaporSide.h",
            "acceleration"
        ]
        .map(|f| SweepTarget::tank("runTank", f))
        .to_vec(),
        "only the fields the tank sets"
    );
    let target = SweepTarget::tank("runTank", "interface.liquidSide.h");
    assert!(resolve_sweep_target(&cfg, &target).is_ok());
    let next = apply_sweep_value(&cfg, &target, &SweepValue::Number(50.0)).unwrap();
    assert_eq!(
        side_h(&tank(&next, "runTank").unwrap().interface.liquid_side),
        Some(50.0)
    );
    assert!(resolve_sweep_target(&cfg, &SweepTarget::tank("runTank", "fillLimits")).is_err());
}

#[test]
fn a_run_lists_the_tank_histories_and_the_level() {
    let cfg = example(N2O);
    let out = solve(&cfg);
    let SolveOutput::Transient(t) = &out else {
        panic!("transient")
    };
    let hist = &t.tanks.as_ref().unwrap()["runTank"];
    let inventory = list_channels(&cfg, Some(&out));
    for field in [
        ChannelField::FillFraction,
        ChannelField::Level,
        ChannelField::EvaporationRate,
        ChannelField::GasIngestionRate,
        ChannelField::LiquidDepleted,
    ] {
        assert!(
            inventory
                .iter()
                .any(|d| d.channel.entity == ChannelEntity::Tank
                    && d.channel.id == "runTank"
                    && d.channel.field == field),
            "{field:?}"
        );
    }
    let (fill, level) = tank_level(&out, "runTank", None).unwrap();
    assert_eq!(fill, *hist.fill_fraction.last().unwrap());
    assert_eq!(level, *hist.level.last().unwrap());
    let (first, _) = tank_level(&out, "runTank", Some(0)).unwrap();
    assert!(first > fill, "the tank drains: {first} → {fill}");

    // The panel and the canvas take the result without a panic.
    let mut h = ready(cfg);
    h.state_mut()
        .store
        .set_result(Some(std::sync::Arc::new(out)));
    h.state_mut()
        .store
        .set_selection(Selection::Tank("runTank".into()));
    h.run_steps(4);
    assert!(h.query_by_label_contains("Fill fraction").is_some());
}

#[test]
fn the_examples_round_trip_and_open_with_their_tank_selected() {
    for slug in [LH2, N2O] {
        let text = openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .text;
        let cfg = parse_text(text).document.expect("the example parses");
        assert!(cfg.tanks.as_ref().is_some_and(|t| !t.is_empty()));
        let again = serialize_text(&cfg);
        assert_eq!(parse_text(&again).document.as_ref(), Some(&cfg), "{slug}");
        let id = cfg.tanks.as_ref().unwrap()[0].id.clone();
        let mut h = ready(cfg);
        h.state_mut().store.set_selection(Selection::Tank(id));
        h.run_steps(4);
        assert!(h.query_by_label("Wall bands").is_some(), "{slug}");
    }
}

#[test]
fn a_repeated_unit_with_a_zone_leaves_the_tank_behind() {
    use openflume_app::state::repeat_selection::{
        UnclonedSource, UnitReferenceIds, uncloned_unit_references,
    };
    let cfg = example(LH2);
    let unit = UnitReferenceIds {
        nodes: vec!["tankLiq".into(), "wall3".into()],
        branches: vec![],
        conductors: vec!["wallVap3".into()],
    };
    let refs = uncloned_unit_references(&cfg, &unit);
    let tank = refs
        .iter()
        .find(|r| r.source == UnclonedSource::Tank)
        .expect("the tank is reported");
    assert_eq!(tank.id, "tank");
    assert_eq!(tank.targets, ["tankLiq", "wall3", "wallVap3"]);
}

#[test]
fn a_waiting_wall_band_pick_shows_its_hint_and_escape_cancels_it() {
    let mut h = ready(example(LH2));
    h.state_mut()
        .store
        .set_selection(Selection::Tank("tank".into()));
    h.state_mut()
        .store
        .set_tank_pick(Some(openflume_app::state::tank_ui::BandPick {
            tank: "tank".into(),
            band: 0,
            slot: BandSlot::Solid,
        }));
    h.run_steps(3);
    assert!(
        h.query_by_label_contains("Tank tank, wall band 1: click the wall's solid node")
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().store.view.tank_pick.is_none());
}
