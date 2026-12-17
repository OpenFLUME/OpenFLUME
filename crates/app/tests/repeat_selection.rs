//! Port of the UI half of `repeatGuardParity.test.ts` (the rows listed in
//! docs/dev/porting-record.md "Pending tests"), plus the pure parts of `repeatStore.test.ts`,
//! `repeatDialog.test.tsx` and `splitPipeDialog.test.tsx`: selection →
//! members/seam derivation, `can_repeat` / `reason`, count parsing, dialog
//! defaults, summaries, the uncloned-record warnings and the store actions.

mod common;

use common::*;
use openflume_app::state::repeat_selection::*;
use openflume_app::state::selection::{MultiItem, Selection};
use openflume_core::repeat::{
    CrossingConductors, RepeatMembers, RepeatOptions, repeat_unit, split_pipe_branch,
    validate_repeat_unit,
};
use openflume_core::schema::{NetworkConfig, NodeId};
use serde_json::{Value, json};

// ── fixtures ────────────────────────────────────────────────────────────

fn pipe_json() -> Value {
    json!({ "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 })
}
fn boundary(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": x, "y": 0, "pressure": 2e5, "temperature": 300 })
}
fn internal(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "internal", "x": x, "y": 0, "volume": 1e-3 })
}
fn pipe(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": pipe_json() })
}
fn doc(nodes: Vec<Value>, branches: Vec<Value>) -> Value {
    json!({
        "meta": { "name": "g", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "branches": branches,
    })
}
fn cfg_of(v: Value) -> NetworkConfig {
    decode(v)
}

/// a --seg1--> n1 --seg2--> b : the minimal chainable unit {n1}.
fn chain() -> NetworkConfig {
    cfg_of(doc(
        vec![boundary("a", 0.0), internal("n1", 1.0), boundary("b", 2.0)],
        vec![pipe("seg1", "a", "n1"), pipe("seg2", "n1", "b")],
    ))
}
fn boundary_unit() -> NetworkConfig {
    cfg_of(doc(
        vec![
            boundary("src", 0.0),
            internal("n1", 1.0),
            boundary("out2", 2.0),
        ],
        vec![pipe("feed", "src", "n1"), pipe("out", "n1", "out2")],
    ))
}
fn colliding() -> NetworkConfig {
    cfg_of(doc(
        vec![
            boundary("a", 0.0),
            internal("x", 1.0),
            internal("y", 2.0),
            boundary("b", 3.0),
        ],
        vec![
            pipe("in1", "a", "x"),
            pipe("x", "x", "y"),
            pipe("out1", "y", "b"),
        ],
    ))
}
fn crossing_collision() -> NetworkConfig {
    let mut v = doc(
        vec![boundary("a", 0.0), internal("n1", 1.0), boundary("b", 2.0)],
        vec![pipe("in", "a", "n1"), pipe("out", "n1", "b")],
    );
    v["solidNodes"] = json!([
        { "id": "w1", "type": "solid", "x": 1, "y": 60, "temperature": 350, "mass": 2, "cp": 385 },
        { "id": "amb", "type": "ambient", "x": 0, "y": 60, "temperature": 290 }
    ]);
    v["conductors"] = json!([
        { "id": "n1", "from": "w1", "to": "amb", "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } }
    ]);
    cfg_of(v)
}
fn backfed() -> NetworkConfig {
    cfg_of(doc(
        vec![
            boundary("src", 0.0),
            internal("x", 1.0),
            internal("y", 2.0),
            boundary("sink", 3.0),
        ],
        vec![
            pipe("seam", "src", "y"),
            pipe("xy", "x", "y"),
            pipe("exit", "x", "sink"),
        ],
    ))
}
fn ambiguous_exit() -> NetworkConfig {
    cfg_of(doc(
        vec![
            boundary("a", 0.0),
            internal("n1", 1.0),
            internal("n2", 2.0),
            boundary("b1", 3.0),
            boundary("b2", 4.0),
        ],
        vec![
            pipe("entry", "a", "n1"),
            pipe("o1", "n1", "b1"),
            pipe("o2", "n2", "b2"),
        ],
    ))
}
fn cyclic() -> NetworkConfig {
    cfg_of(doc(
        vec![boundary("a", 0.0), internal("n1", 1.0), internal("n2", 2.0)],
        vec![
            pipe("entry", "a", "n1"),
            pipe("f", "n1", "n2"),
            pipe("g", "n2", "n1"),
        ],
    ))
}
fn isolated() -> NetworkConfig {
    cfg_of(doc(vec![internal("n1", 0.0)], vec![]))
}
/// a --seg1--> n1 <--segB-- c (merge): two branches enter the unit.
fn merge() -> NetworkConfig {
    cfg_of(doc(
        vec![
            boundary("a", 0.0),
            internal("n1", 1.0),
            boundary("b", 2.0),
            boundary("c", 0.0),
        ],
        vec![
            pipe("seg1", "a", "n1"),
            pipe("seg2", "n1", "b"),
            pipe("segB", "c", "n1"),
        ],
    ))
}

/// The chain plus a wall node tied to n1 (induced) and ambient (crossing).
fn chain_with_wall() -> NetworkConfig {
    let mut v = doc(
        vec![
            boundary("a", 0.0),
            internal("n1", 100.0),
            boundary("b", 200.0),
        ],
        vec![pipe("seg1", "a", "n1"), pipe("seg2", "n1", "b")],
    );
    v["solidNodes"] = json!([
        { "id": "wall1", "type": "solid", "x": 100, "y": 60, "temperature": 350, "mass": 2, "cp": 385 },
        { "id": "amb", "type": "ambient", "x": 0, "y": 60, "temperature": 290 }
    ]);
    v["conductors"] = json!([
        { "id": "conv1", "from": "wall1", "to": "n1", "type": { "kind": "convection", "h": 100, "area": 0.01 } },
        { "id": "cx", "from": "wall1", "to": "amb", "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } }
    ]);
    cfg_of(v)
}

/// A 3-column chain at 100 px pitch (the store-test fixture).
fn store_chain() -> NetworkConfig {
    let mut v = doc(
        vec![
            boundary("a", 0.0),
            json!({ "id": "n1", "type": "internal", "x": 100, "y": 0, "volume": 1e-3, "pressure": 1.5e5, "temperature": 300 }),
            boundary("b", 200.0),
        ],
        vec![pipe("seg1", "a", "n1"), pipe("seg2", "n1", "b")],
    );
    for b in v["branches"].as_array_mut().unwrap() {
        b["component"] =
            json!({ "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 });
    }
    cfg_of(v)
}

fn members(nodes: &[&str], solids: &[&str]) -> RepeatMembers {
    RepeatMembers {
        nodes: nodes.iter().map(|s| s.to_string()).collect(),
        solid_nodes: solids.iter().map(|s| s.to_string()).collect(),
    }
}
fn canvas(ids: &[&str]) -> Vec<NodeId> {
    ids.iter().map(|&s| NodeId::from(s)).collect()
}
fn multi(items: Vec<MultiItem>) -> Selection {
    Selection::Multi(items)
}

fn exec(config: &NetworkConfig, m: &RepeatMembers, seam: Option<&str>) -> Result<(), String> {
    // The store action's execution mode, mirrored exactly.
    let mut opts = RepeatOptions::new(m.clone(), seam.map(str::to_string), 2);
    opts.crossing_conductors = CrossingConductors::Share;
    repeat_unit(config, &opts).map(|_| ()).map_err(|e| e.0)
}

// ── guard parity (UI half) ──────────────────────────────────────────────

struct Row {
    name: &'static str,
    config: NetworkConfig,
    selection: Selection,
    canvas: Vec<NodeId>,
    /// `Some(seam)` ⇒ the UI must report `can_repeat` with that seam.
    ui_ok: Option<&'static str>,
    ui_reason: &'static str,
    ui_seam: Option<Option<&'static str>>,
    exec_members: RepeatMembers,
    exec_seam: Option<&'static str>,
    /// `None` ⇒ execution must succeed.
    exec_error: Option<&'static str>,
    verbatim: bool,
    ui_only: bool,
}

#[allow(clippy::too_many_arguments)]
fn row(
    name: &'static str,
    config: NetworkConfig,
    selection: Selection,
    canvas_ids: &[&str],
) -> Row {
    Row {
        name,
        config,
        selection,
        canvas: canvas(canvas_ids),
        ui_ok: None,
        ui_reason: "",
        ui_seam: None,
        exec_members: members(canvas_ids, &[]),
        exec_seam: None,
        exec_error: None,
        verbatim: false,
        ui_only: false,
    }
}

fn parity_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    // ── Happy paths: can_repeat ⇒ repeat_unit MUST succeed ──
    let mut r = row(
        "happy path: single-node unit with derived seam",
        chain(),
        Selection::None,
        &["n1"],
    );
    r.ui_ok = Some("seg1");
    r.exec_seam = Some("seg1");
    rows.push(r);
    let mut r = row(
        "happy path: multi selection disambiguates an ambiguous seam",
        merge(),
        multi(vec![
            MultiItem::Node("n1".into()),
            MultiItem::Branch("segB".into()),
        ]),
        &["n1"],
    );
    r.ui_ok = Some("segB");
    r.exec_seam = Some("segB");
    rows.push(r);
    // ── The guards added in the review pass ──
    let mut r = row(
        "B2: unit containing a boundary node",
        boundary_unit(),
        Selection::None,
        &["n1", "out2"],
    );
    r.ui_reason = "boundary node(s) out2";
    r.ui_seam = Some(Some("feed"));
    r.exec_seam = Some("feed");
    r.exec_error = Some("boundary node(s) out2");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "S1: cross-namespace id collision among unit entities",
        colliding(),
        Selection::None,
        &["x", "y"],
    );
    r.ui_reason = "share the id 'x'";
    r.exec_seam = Some("in1");
    r.exec_error = Some("share the id 'x'");
    r.verbatim = true;
    rows.push(r);
    let mut c = colliding();
    c.branches[0].id = "x".into(); // the ENTRY branch now shares node x's id
    c.branches[1].id = "p1".into(); // the induced branch no longer collides
    let mut r = row(
        "S1 (seam): the seam branch's id collides with a member node",
        c,
        Selection::None,
        &["x", "y"],
    );
    r.ui_reason = "the seam branch 'x' shares its id";
    r.ui_seam = Some(Some("x"));
    r.exec_seam = Some("x");
    r.exec_error = Some("the seam branch 'x' shares its id");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "S1 (share): a shared crossing conductor's id collides with a member",
        crossing_collision(),
        Selection::None,
        &["n1", "w1"],
    );
    r.ui_reason = "the crossing conductor 'n1' shares its id";
    r.ui_seam = Some(Some("in"));
    r.exec_members = members(&["n1"], &["w1"]);
    r.exec_seam = Some("in");
    r.exec_error = Some("the crossing conductor 'n1' shares its id");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "S2: a member node is not reachable from the seam's target",
        backfed(),
        Selection::None,
        &["x", "y"],
    );
    r.ui_reason = "not reachable from the seam's target 'y'";
    r.ui_seam = Some(Some("seam"));
    r.exec_seam = Some("seam");
    r.exec_error = Some("'x'");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "ambiguous exit node (multiple sinks)",
        ambiguous_exit(),
        Selection::None,
        &["n1", "n2"],
    );
    r.ui_reason = "ambiguous candidates";
    r.ui_seam = Some(Some("entry"));
    r.exec_seam = Some("entry");
    r.exec_error = Some("ambiguous candidates");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "no exit node (induced cycle)",
        cyclic(),
        Selection::None,
        &["n1", "n2"],
    );
    r.ui_reason = "cannot determine the unit's exit node";
    r.ui_seam = Some(Some("entry"));
    r.exec_seam = Some("entry");
    r.exec_error = Some("cannot determine the unit's exit node");
    r.verbatim = true;
    rows.push(r);
    let mut r = row(
        "explicit seam pick that does NOT enter the unit",
        chain(),
        multi(vec![
            MultiItem::Node("n1".into()),
            MultiItem::Branch("seg2".into()),
        ]),
        &["n1"],
    );
    r.ui_reason = "seam branch 'seg2' is not a branch entering the unit (entry crossings: seg1)";
    r.exec_seam = Some("seg2");
    r.exec_error = Some("is not a branch entering the unit");
    r.verbatim = true;
    rows.push(r);
    // ── Member-set guards ──
    let mut r = row(
        "duplicate member id",
        chain(),
        Selection::None,
        &["n1", "n1"],
    );
    r.ui_reason = "duplicate member id 'n1'";
    r.exec_seam = Some("seg1");
    r.exec_error = Some("duplicate member id 'n1'");
    r.verbatim = true;
    rows.push(r);
    // ── UI-originated rejections ──
    let mut r = row("empty selection (uiOnly)", chain(), Selection::None, &[]);
    r.ui_reason = "select the nodes of the unit to repeat";
    r.exec_error = Some("the unit is empty");
    r.ui_only = true;
    rows.push(r);
    let mut r = row(
        "unknown member ids are filtered out before analysis (uiOnly)",
        chain(),
        Selection::None,
        &["ghost"],
    );
    r.ui_reason = "select the nodes of the unit to repeat";
    r.exec_error = Some("unknown fluid node member id(s): ghost");
    r.ui_only = true;
    rows.push(r);
    let mut r = row(
        "zero entry crossings: no seam can be derived (uiOnly)",
        isolated(),
        Selection::None,
        &["n1"],
    );
    r.ui_reason = "no branch enters the unit";
    r.ui_seam = Some(None);
    r.exec_seam = Some("anything");
    r.exec_error = Some("not a branch entering the unit");
    r.ui_only = true;
    rows.push(r);
    let mut r = row(
        "multiple entry crossings: the seam is ambiguous (uiOnly)",
        merge(),
        Selection::None,
        &["n1"],
    );
    r.ui_reason = "multiple branches enter the unit: seg1, segB";
    r.ui_seam = Some(None);
    // With an explicit valid seam the unit WOULD execute: the ambiguity is a
    // selection-level problem, resolved by the multi-selection row.
    r.exec_seam = Some("seg1");
    r.ui_only = true;
    rows.push(r);
    let mut r = row(
        "multiple SELECTED entry branches contradict each other (uiOnly)",
        merge(),
        multi(vec![
            MultiItem::Node("n1".into()),
            MultiItem::Branch("seg1".into()),
            MultiItem::Branch("segB".into()),
        ]),
        &["n1"],
    );
    r.ui_reason = "multiple selected branches enter the unit: seg1, segB";
    r.exec_seam = Some("seg1");
    r.ui_only = true;
    rows.push(r);
    rows
}

#[test]
fn repeat_guard_parity_the_ui_predicts_every_execution_rejection() {
    for r in parity_rows() {
        let ui = analyze_repeat_selection(&r.config, &r.selection, &r.canvas);

        // 1. The UI prediction.
        assert_eq!(
            ui.can_repeat,
            r.ui_ok.is_some(),
            "UI can_repeat for: {}",
            r.name
        );
        if let Some(seam) = r.ui_ok {
            assert_eq!(ui.seam_branch.as_deref(), Some(seam), "{}", r.name);
        } else {
            let reason = ui
                .reason
                .as_deref()
                .unwrap_or_else(|| panic!("reason for {}", r.name));
            assert!(
                reason.contains(r.ui_reason),
                "{}: {reason:?} should contain {:?}",
                r.name,
                r.ui_reason
            );
        }
        if let Some(seam) = r.ui_seam {
            assert_eq!(ui.seam_branch.as_deref(), seam, "seam for {}", r.name);
        }

        // 2. Execution agrees, called the way the store action calls it.
        let run = exec(&r.config, &r.exec_members, r.exec_seam);
        match r.exec_error {
            None => assert!(
                run.is_ok(),
                "execution must succeed for: {} ({run:?})",
                r.name
            ),
            Some(fragment) => {
                let err = run.expect_err(&format!("execution must reject for: {}", r.name));
                assert!(
                    err.contains(fragment),
                    "{}: {err:?} should contain {fragment:?}",
                    r.name
                );
                // 3. Verbatim rows: the UI reason IS the execution error.
                if r.verbatim {
                    assert_eq!(
                        ui.reason.as_deref(),
                        Some(err.as_str()),
                        "UI reason must equal the error: {}",
                        r.name
                    );
                }
            }
        }

        // 4. The invariant proper: whatever the UI decided, executing ITS
        //    derived members + seam agrees with it.
        if ui.can_repeat {
            let run = exec(&r.config, &ui.members, ui.seam_branch.as_deref());
            assert!(
                run.is_ok(),
                "can_repeat but repeat_unit rejected: {run:?} ({})",
                r.name
            );
        } else if ui.seam_branch.is_some() && !r.ui_only {
            let run = exec(&r.config, &ui.members, ui.seam_branch.as_deref());
            assert!(
                run.is_err(),
                "!can_repeat but repeat_unit accepted the UI's members/seam ({})",
                r.name
            );
        }
    }
}

#[test]
fn each_exec_rejecting_row_trips_a_distinct_guard() {
    let mut errors = Vec::new();
    for r in parity_rows() {
        if r.exec_error.is_none() {
            continue;
        }
        let run = exec(&r.config, &r.exec_members, r.exec_seam);
        errors.push(run.expect_err(&format!("row stopped rejecting: {}", r.name)));
    }
    let unique: std::collections::HashSet<&String> = errors.iter().collect();
    assert_eq!(
        unique.len(),
        errors.len(),
        "two rows collapsed onto one guard: {errors:#?}"
    );
    assert!(errors.len() >= 9);
}

#[test]
fn the_user_reported_case_selecting_a_boundary_node_disables_repeat() {
    let config = boundary_unit();
    let ui = analyze_repeat_selection(&config, &Selection::None, &canvas(&["out2"]));
    assert!(!ui.can_repeat);
    assert_eq!(ui.seam_branch.as_deref(), Some("out"));
    let reason = ui.reason.as_deref().unwrap();
    assert!(reason.contains("boundary node(s) out2") && reason.contains("use Duplicate instead"));
    let run = exec(&config, &ui.members, ui.seam_branch.as_deref());
    assert_eq!(run.unwrap_err(), reason);
}

#[test]
fn duplicate_mode_stays_legal_for_boundary_units_and_share_collisions_are_mode_dependent() {
    assert!(
        validate_repeat_unit(
            &boundary_unit(),
            &members(&["n1", "out2"], &[]),
            None,
            CrossingConductors::Share
        )
        .is_ok()
    );
    let mut opts = RepeatOptions::new(members(&["n1"], &["w1"]), Some("in".into()), 2);
    opts.crossing_conductors = CrossingConductors::Drop;
    assert!(repeat_unit(&crossing_collision(), &opts).is_ok());
}

// ── split parity ────────────────────────────────────────────────────────

fn split_cfg(component: Value) -> NetworkConfig {
    cfg_of(doc(
        vec![boundary("A", 0.0), boundary("B", 1.0)],
        vec![json!({ "id": "p1", "from": "A", "to": "B", "component": component })],
    ))
}

#[test]
fn split_guard_parity_the_ui_predicts_every_execution_rejection() {
    let mut dangling = split_cfg(pipe_json());
    dangling.branches[0].to = "ghost".into();
    let cases: Vec<(&str, NetworkConfig, &str, bool)> = vec![
        ("pipe branch", split_cfg(pipe_json()), "p1", true),
        (
            "non-pipe component",
            split_cfg(json!({ "type": "orifice", "area": 1e-3, "cd": 0.6 })),
            "p1",
            false,
        ),
        ("dangling endpoint", dangling, "p1", false),
        ("unknown branch id", split_cfg(pipe_json()), "ghost", false),
    ];
    for (name, config, id, enabled) in cases {
        let ui = analyze_split_selection(&config, &Selection::Branch(id.into()), &[]);
        let run = split_pipe_branch(&config, id, 2, false);
        if enabled {
            assert_eq!(ui.branch_id.as_deref(), Some(id), "{name}");
            assert!(run.is_ok(), "{name}: enabled but split rejected");
        } else {
            assert_eq!(ui.branch_id, None, "{name}");
            // One predicate: the tooltip reason IS the execution error.
            assert_eq!(
                ui.reason.as_deref(),
                Some(run.unwrap_err().0.as_str()),
                "{name}"
            );
        }
    }
}

#[test]
fn split_is_offered_only_for_exactly_one_branch() {
    let config = split_cfg(pipe_json());
    let ok_sel = analyze_split_selection(&config, &Selection::Branch("p1".into()), &[]);
    assert_eq!(ok_sel.branch_id.as_deref(), Some("p1"));
    for sel in [
        Selection::None,
        Selection::Node("A".into()),
        Selection::Multi(vec![MultiItem::Branch("p1".into())]),
    ] {
        let r = analyze_split_selection(&config, &sel, &[]);
        assert_eq!(r.branch_id, None);
        assert_eq!(
            r.reason.as_deref(),
            Some("select a single pipe or heated pipe branch")
        );
    }
    // A stale canvas node selection owns the menu, so the split is ambiguous.
    let stale = analyze_split_selection(&config, &Selection::Branch("p1".into()), &canvas(&["A"]));
    assert_eq!(stale.branch_id, None);
}

// ── repeat dialog logic ─────────────────────────────────────────────────

#[test]
fn parse_repeat_count_rejects_bad_input_and_accepts_the_boundaries() {
    assert!(
        parse_repeat_count("")
            .unwrap_err()
            .contains("total number of instances")
    );
    assert!(parse_repeat_count("   ").is_err());
    for raw in ["abc", "2.5", "1e0.5", "NaN"] {
        assert!(
            parse_repeat_count(raw).unwrap_err().contains("integer"),
            "{raw}"
        );
    }
    for raw in ["1", "0", "-3"] {
        assert!(
            parse_repeat_count(raw).unwrap_err().contains("at least 2"),
            "{raw}"
        );
    }
    assert!(
        parse_repeat_count(&(REPEAT_COUNT_MAX + 1).to_string())
            .unwrap_err()
            .contains("200")
    );
    assert_eq!(parse_repeat_count(&REPEAT_COUNT_MIN.to_string()), Ok(2));
    assert_eq!(parse_repeat_count(&REPEAT_COUNT_MAX.to_string()), Ok(200));
    assert_eq!(parse_repeat_count(" 3 "), Ok(3));
}

#[test]
fn parse_split_count_keeps_repeat_wording_out_of_split_messages() {
    assert!(
        parse_split_count("")
            .unwrap_err()
            .contains("number of segments")
    );
    assert!(parse_split_count("2.5").unwrap_err().contains("integer"));
    let low = parse_split_count("1").unwrap_err();
    assert!(low.contains("at least 2") && low.contains("segments") && !low.contains("instance"));
    assert!(parse_split_count("201").unwrap_err().contains("200"));
    assert_eq!(parse_split_count(" 10 "), Ok(10));
}

fn ok_chain() -> Repeatability {
    analyze_repeat_selection(&chain(), &Selection::None, &canvas(&["n1"]))
}

#[test]
fn derive_repeat_defaults_uses_the_seam_pitch_snapped_to_the_grid() {
    // Seam a→n1 enters at the exit node itself: pitch = (1, 0) in a unit-scaled
    // chain, so use the store chain whose pitch is (100, 0) → 105 on the grid.
    let config = store_chain();
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1"]));
    let d = derive_repeat_defaults(&config, &r);
    assert_eq!(d.canvas_offset, (105.0, 0.0));
    assert_eq!(d.physical_offset, (1.0, 0.0, 0.0));
}

#[test]
fn derive_repeat_defaults_resolves_an_expr_seam_length() {
    let mut config = chain();
    let mut v = serde_json::to_value(&config).unwrap();
    v["branches"][0]["component"]["length"] = json!({ "expr": "2 * 0.5" });
    config = decode(v);
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1"]));
    assert!(r.can_repeat);
    assert_eq!(
        derive_repeat_defaults(&config, &r).physical_offset,
        (1.0, 0.0, 0.0)
    );
}

#[test]
fn derive_repeat_defaults_non_pipe_seam_has_zero_physical_spacing() {
    let mut v = serde_json::to_value(chain()).unwrap();
    v["branches"][0]["component"] = json!({ "type": "orifice", "area": 3e-4, "cd": 0.62 });
    let config = decode(v);
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1"]));
    assert!(r.can_repeat);
    assert_eq!(
        derive_repeat_defaults(&config, &r).physical_offset,
        (0.0, 0.0, 0.0)
    );
}

#[test]
fn derive_repeat_defaults_falls_back_to_the_member_bounding_box() {
    let mut config = chain();
    config.nodes[0].x = config.nodes[1].x; // a sits on top of n1: no pitch
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1"]));
    assert!(r.can_repeat);
    // Member n1 renders 22 px wide; width + a two-cell gap (52 px) snapped to the
    // 15 px grid → 45 px of horizontal tiling, no overlap.
    assert_eq!(
        derive_repeat_defaults(&config, &r).canvas_offset,
        (45.0, 0.0)
    );
}

#[test]
fn derive_repeat_defaults_is_inert_when_the_selection_cannot_repeat() {
    let nothing = analyze_repeat_selection(&chain(), &Selection::None, &[]);
    assert!(!nothing.can_repeat);
    let d = derive_repeat_defaults(&chain(), &nothing);
    assert_eq!(
        (d.canvas_offset, d.physical_offset),
        ((30.0, 0.0), (0.0, 0.0, 0.0))
    );
}

#[test]
fn live_summary_counts_one_instance_seam_clone_included() {
    let per = per_instance_repeat_counts(&chain(), &ok_chain()).unwrap();
    assert_eq!(
        per,
        RepeatCounts {
            nodes: 1,
            solid_nodes: 0,
            branches: 1,
            conductors: 0
        }
    );
    assert_eq!(
        repeat_summary_text(2, &per),
        "Creates 1 more instance: 1 node, 1 branch."
    );
    assert_eq!(
        repeat_summary_text(20, &per),
        "Creates 19 more instances: 19 nodes, 19 branches."
    );
}

#[test]
fn live_summary_counts_solid_nodes_and_induced_plus_crossing_conductors() {
    let config = chain_with_wall();
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1", "wall1"]));
    assert_eq!(
        per_instance_repeat_counts(&config, &r),
        Some(RepeatCounts {
            nodes: 1,
            solid_nodes: 1,
            branches: 1,
            conductors: 2
        })
    );
    let blocked = analyze_repeat_selection(&merge(), &Selection::None, &canvas(&["n1"]));
    assert_eq!(per_instance_repeat_counts(&merge(), &blocked), None);
}

fn default_draft(config: &NetworkConfig) -> RepeatDraft {
    let r = analyze_repeat_selection(config, &Selection::None, &canvas(&["n1"]));
    let d = derive_repeat_defaults(config, &r);
    RepeatDraft {
        count: REPEAT_COUNT_MIN.to_string(),
        link_params: true,
        canvas_x: d.canvas_offset.0.to_string(),
        canvas_y: d.canvas_offset.1.to_string(),
        phys_x: d.physical_offset.0.to_string(),
        phys_y: d.physical_offset.1.to_string(),
        phys_z: d.physical_offset.2.to_string(),
    }
}

#[test]
fn build_repeat_args_folds_the_default_draft_into_exact_store_arguments() {
    let built = build_repeat_args(&default_draft(&store_chain())).unwrap();
    assert_eq!(
        built,
        RepeatArgs {
            count: 2,
            link_params: true,
            canvas_offset: (105.0, 0.0),
            physical_offset: (1.0, 0.0, 0.0)
        }
    );
    let bad_count = build_repeat_args(&RepeatDraft {
        count: "1".into(),
        ..default_draft(&store_chain())
    });
    assert!(bad_count.unwrap_err().contains("at least 2"));
    assert!(
        build_repeat_args(&RepeatDraft {
            canvas_x: "".into(),
            ..default_draft(&store_chain())
        })
        .is_err()
    );
    let blank = build_repeat_args(&RepeatDraft {
        phys_x: "".into(),
        phys_y: "".into(),
        phys_z: "".into(),
        ..default_draft(&store_chain())
    })
    .unwrap();
    assert_eq!(blank.physical_offset, (0.0, 0.0, 0.0));
    assert!(
        build_repeat_args(&RepeatDraft {
            phys_y: "soon".into(),
            ..default_draft(&store_chain())
        })
        .is_err()
    );
}

#[test]
fn build_split_args_folds_the_draft() {
    assert_eq!(
        build_split_args(&SplitDraft {
            segments: "10".into(),
            link_params: true
        }),
        Ok(SplitArgs {
            segments: 10,
            link_params: true
        })
    );
    assert!(
        build_split_args(&SplitDraft {
            segments: "1".into(),
            link_params: true
        })
        .unwrap_err()
        .contains("at least 2")
    );
}

#[test]
fn split_summary_and_length_resolution() {
    assert_eq!(
        split_summary_text(2, Some(1.0)),
        "Creates 1 new node and 1 new pipe; each segment 0.5 m."
    );
    assert_eq!(
        split_summary_text(10, Some(3.05)),
        "Creates 9 new nodes and 9 new pipes; each segment 0.305 m."
    );
    assert_eq!(
        split_summary_text(3, Some(1.0)),
        "Creates 2 new nodes and 2 new pipes; each segment 0.3333 m."
    );
    assert_eq!(
        split_summary_text(2, None),
        "Creates 1 new node and 1 new pipe."
    );

    assert!(is_splittable_component_type("pipe") && is_splittable_component_type("heatedPipe"));
    for t in ["orifice", "valve", "pump", "bend", "regulator"] {
        assert!(!is_splittable_component_type(t), "{t}");
    }
    let literal = split_cfg(pipe_json());
    assert_eq!(resolved_branch_length(&literal, "p1"), Some(1.0));
    let expr = split_cfg(
        json!({ "type": "pipe", "length": { "expr": "2 * 0.5" }, "diameter": 0.05, "roughness": 1e-5 }),
    );
    assert_eq!(resolved_branch_length(&expr, "p1"), Some(1.0));
    let broken = split_cfg(
        json!({ "type": "pipe", "length": { "expr": "pipe('ghost').length" }, "diameter": 0.05, "roughness": 1e-5 }),
    );
    assert_eq!(resolved_branch_length(&broken, "p1"), None, "never a NaN");
    let orifice = split_cfg(json!({ "type": "orifice", "area": 1e-3, "cd": 0.6 }));
    assert_eq!(resolved_branch_length(&orifice, "p1"), None);
    assert_eq!(resolved_branch_length(&literal, "ghost"), None);
}

// ── uncloned records ────────────────────────────────────────────────────

fn with(config: &NetworkConfig, extra: Value) -> NetworkConfig {
    let mut v = serde_json::to_value(config).unwrap();
    for (k, val) in extra.as_object().unwrap() {
        v[k] = val.clone();
    }
    decode(v)
}

fn unit(nodes: &[&str], branches: &[&str]) -> UnitReferenceIds {
    UnitReferenceIds {
        nodes: nodes.iter().map(|s| s.to_string()).collect(),
        branches: branches.iter().map(|s| s.to_string()).collect(),
        conductors: vec![],
    }
}

fn controlled() -> NetworkConfig {
    let mut v = serde_json::to_value(chain()).unwrap();
    v["branches"][0]["label"] = json!("Segment 1");
    with(
        &decode(v),
        json!({ "controllers": [{
            "id": "pid1", "type": "pid",
            "sense": { "kind": "node", "id": "n1", "quantity": "pressure" },
            "setpoint": 1e5, "gains": { "kp": 1, "ki": 0, "kd": 0 },
            "output": { "kind": "valvePosition", "id": "seg1" }
        }] }),
    )
}

#[test]
fn uncloned_references_find_controllers_junctions_and_logic_rules() {
    let refs = uncloned_unit_references(&controlled(), &unit(&["n1"], &[]));
    assert_eq!(refs.len(), 1);
    assert_eq!(
        (refs[0].source, refs[0].id.as_str(), refs[0].targets.clone()),
        (UnclonedSource::Controller, "pid1", vec!["n1".to_string()])
    );

    let reg = with(
        &chain(),
        json!({ "controllers": [{ "id": "reg1", "type": "register", "register": "r",
                 "output": { "kind": "valvePosition", "id": "seg1" } }] }),
    );
    let refs = uncloned_unit_references(&reg, &unit(&[], &["seg1"]));
    assert_eq!(refs[0].targets, ["seg1"]);

    let junction = with(
        &chain(),
        json!({ "junctions": [{ "id": "j1", "node": "n1", "inlets": [{ "branch": "seg1", "role": "fuel" }],
                 "model": { "type": "ceaTable", "propellants": "lox-rp1" }, "productFluid": "exhaust" }] }),
    );
    let refs = uncloned_unit_references(&junction, &unit(&["n1"], &["seg1"]));
    assert_eq!(
        (refs[0].source, refs[0].targets.clone()),
        (
            UnclonedSource::Junction,
            vec!["n1".to_string(), "seg1".to_string()]
        )
    );
    let refs = uncloned_unit_references(&junction, &unit(&[], &["seg1"]));
    assert_eq!(refs[0].targets, ["seg1"]);

    let logic = with(
        &chain(),
        json!({ "logic": [{ "id": "r1", "when": "node('n1').pressure > 1e5", "set": { "reg1": "pipe('seg1').length" } }] }),
    );
    let refs = uncloned_unit_references(&logic, &unit(&["n1"], &["seg1"]));
    assert_eq!(
        (refs[0].source, refs[0].targets.clone()),
        (
            UnclonedSource::LogicRule,
            vec!["n1".to_string(), "seg1".to_string()]
        )
    );
}

#[test]
fn uncloned_references_ignore_reg_reads_malformed_references_and_non_unit_ids() {
    let cfg = with(
        &chain(),
        json!({ "logic": [
            { "id": "r-reg", "when": "reg('n1') > 1" },
            { "id": "r-broken", "when": "pipe('n1'" },
            { "id": "r-outside", "when": "pipe('seg2').length > 0.5" }
        ] }),
    );
    assert!(uncloned_unit_references(&cfg, &unit(&["n1"], &["seg1"])).is_empty());
    let refs = uncloned_unit_references(&cfg, &unit(&[], &["seg2"]));
    assert_eq!(
        (refs[0].id.as_str(), refs[0].targets.clone()),
        ("r-outside", vec!["seg2".to_string()])
    );
    assert!(
        uncloned_unit_references(&chain(), &unit(&["n1"], &["seg1"])).is_empty(),
        "no noise"
    );
}

#[test]
fn repeat_unit_reference_ids_cover_members_conductors_and_the_seam() {
    let config = chain_with_wall();
    let r = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1", "wall1"]));
    assert_eq!(
        repeat_unit_reference_ids(&config, &r),
        UnitReferenceIds {
            nodes: vec!["n1".into(), "wall1".into()],
            branches: vec!["seg1".into()],
            conductors: vec!["conv1".into(), "cx".into()],
        }
    );
    let blocked = analyze_repeat_selection(&merge(), &Selection::None, &canvas(&["n1"]));
    assert_eq!(
        repeat_unit_reference_ids(&merge(), &blocked),
        UnitReferenceIds::default()
    );
}

#[test]
fn uncloned_warnings_use_plain_wording_and_entity_labels() {
    let cfg = controlled();
    let r = analyze_repeat_selection(&cfg, &Selection::None, &canvas(&["n1"]));
    assert_eq!(
        repeat_uncloned_warnings(&cfg, &r),
        [
            "Controller pid1 references n1, Segment 1 and will not be copied — the new instances will be uncontrolled."
        ]
    );
    let j = with(
        &chain(),
        json!({ "junctions": [{ "id": "j1", "node": "n1", "inlets": [{ "branch": "seg1", "role": "fuel" }],
                 "model": { "type": "ceaTable", "propellants": "lox-rp1" }, "productFluid": "exhaust" }] }),
    );
    let jr = analyze_repeat_selection(&j, &Selection::None, &canvas(&["n1"]));
    assert_eq!(
        repeat_uncloned_warnings(&j, &jr),
        [
            "Junction j1 references n1, seg1 and will not be copied — the copies will be plain internal nodes."
        ]
    );
    let l = with(
        &chain(),
        json!({ "logic": [{ "id": "r1", "when": "node('n1').pressure > 1e5", "set": { "reg1": "pipe('seg1').length" } }] }),
    );
    let lr = analyze_repeat_selection(&l, &Selection::None, &canvas(&["n1"]));
    assert_eq!(
        repeat_uncloned_warnings(&l, &lr),
        [
            "Logic rule r1 references n1, seg1 and will not be copied — it keeps referencing the original instance only."
        ]
    );
    assert!(repeat_uncloned_warnings(&chain(), &ok_chain()).is_empty());
    let split = split_uncloned_warnings(&controlled(), "seg1");
    assert_eq!(split.len(), 1);
    assert!(split[0].starts_with("Controller pid1 references this branch"));
    assert!(split_uncloned_warnings(&chain(), "seg1").is_empty());
}

// ── store actions ───────────────────────────────────────────────────────

fn wiring(c: &NetworkConfig) -> std::collections::BTreeMap<String, (String, String)> {
    c.branches
        .iter()
        .map(|b| (b.id.to_string(), (b.from.to_string(), b.to.to_string())))
        .collect()
}
fn w(pairs: &[(&str, &str, &str)]) -> std::collections::BTreeMap<String, (String, String)> {
    pairs
        .iter()
        .map(|(id, a, b)| (id.to_string(), (a.to_string(), b.to_string())))
        .collect()
}

#[test]
fn repeats_a_one_node_unit_three_times_with_the_right_counts_and_wiring() {
    let mut s = store_with(store_chain());
    s.set_canvas_selection(canvas(&["n1"]));
    let res = s.repeat_selection(3, false, None, None);
    ok(&s);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 2,
            solid_nodes: 0,
            branches: 2,
            conductors: 0
        })
    );
    assert_eq!(s.config().nodes.len(), 5);
    assert_eq!(s.config().branches.len(), 4);
    // seg2 (the exit crossing) keeps its id, so the seam clones allocate
    // seg3 / seg4; the exit crossing rewires to the LAST instance.
    assert_eq!(
        wiring(s.config()),
        w(&[
            ("seg1", "a", "n1"),
            ("seg2", "n3", "b"),
            ("seg3", "n1", "n2"),
            ("seg4", "n2", "n3")
        ])
    );
    assert_eq!(s.canvas_selection(), ["n2", "n3"]);
    assert_eq!(s.notice(), "Repeated unit 3×: 2 nodes, 2 branches");
    assert!(s.dirty() && s.result_stale());
}

#[test]
fn a_twenty_fold_repeat_is_exactly_one_undo_step() {
    let mut s = store_with(store_chain());
    s.set_canvas_selection(canvas(&["n1"]));
    let res = s.repeat_selection(20, false, None, None);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 19,
            solid_nodes: 0,
            branches: 19,
            conductors: 0
        })
    );
    assert_eq!(
        (s.config().nodes.len(), s.config().branches.len()),
        (22, 21)
    );
    assert_eq!(s.undo_depth(), 1);
    s.undo();
    assert_eq!((s.config().nodes.len(), s.config().branches.len()), (3, 2));
    assert_eq!(s.redo_depth(), 1);
    s.redo();
    ok(&s);
    assert_eq!(
        (s.config().nodes.len(), s.config().branches.len()),
        (22, 21)
    );
}

#[test]
fn a_failed_repeat_announces_mutates_nothing_and_burns_no_undo_entry() {
    let mut merged = serde_json::to_value(merge()).unwrap();
    merged["nodes"][1]["y"] = json!(0);
    let mut s = store_with(decode(merged));
    let before = s.config().clone();
    s.set_canvas_selection(canvas(&["n1"]));
    assert_eq!(s.repeat_selection(2, false, None, None), None);
    assert!(s.notice().contains("multiple branches enter the unit"));
    s.set_canvas_selection(canvas(&["a"]));
    assert_eq!(s.repeat_selection(2, false, None, None), None);
    assert!(s.notice().contains("no branch enters the unit"));
    assert_eq!(s.repeat_selection(1, false, None, None), None);
    assert!(s.notice().contains("at least 2"));
    assert_eq!(s.config(), &before);
    assert_eq!(s.undo_depth(), 0);
    assert!(!s.dirty());
}

#[test]
fn repeat_clones_crossing_conductors_share_style_and_selects_created_solids_too() {
    let mut s = store_with(chain_with_wall());
    s.set_canvas_selection(canvas(&["n1", "wall1"]));
    let res = s.repeat_selection(2, false, None, None);
    ok(&s);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 1,
            solid_nodes: 1,
            branches: 1,
            conductors: 2
        })
    );
    let c = s.config();
    assert_eq!(c.solid_nodes.as_ref().unwrap().len(), 3);
    assert_eq!(c.conductors.as_ref().unwrap().len(), 4);
    let by_id = |id: &str| {
        c.conductors
            .as_ref()
            .unwrap()
            .iter()
            .find(|x| x.id == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        (by_id("conv2").from.as_str(), by_id("conv2").to.as_str()),
        ("wall2", "n2")
    );
    // The crossing clone keeps the SAME external ambient endpoint.
    assert_eq!(
        (by_id("cx_2").from.as_str(), by_id("cx_2").to.as_str()),
        ("wall2", "amb")
    );
    assert_eq!(s.canvas_selection(), ["n2", "wall2"]);
    assert_eq!(
        s.notice(),
        "Repeated unit 2×: 1 node, 1 solid node, 1 branch, 2 conductors"
    );
}

#[test]
fn a_branch_inside_a_multi_selection_is_the_explicit_seam() {
    let mut v = serde_json::to_value(store_chain()).unwrap();
    v["nodes"]
        .as_array_mut()
        .unwrap()
        .insert(1, boundary("c", 0.0));
    v["branches"]
        .as_array_mut()
        .unwrap()
        .insert(1, json!({ "id": "segB", "from": "c", "to": "n1", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }));
    let mut s = store_with(decode(v));
    s.set_canvas_selection(canvas(&["n1"]));
    s.set_selection(Selection::Multi(vec![
        MultiItem::Node("n1".into()),
        MultiItem::Branch("segB".into()),
    ]));
    let res = s.repeat_selection(2, false, None, None);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 1,
            solid_nodes: 0,
            branches: 1,
            conductors: 0
        })
    );
    // Only the selected seam chains; the other entry stays on instance 1.
    assert_eq!(
        wiring(s.config()),
        w(&[
            ("seg1", "a", "n1"),
            ("segB", "c", "n1"),
            ("seg2", "n2", "b"),
            ("segB_2", "n1", "n2")
        ])
    );
}

#[test]
fn members_come_from_a_multi_selection_even_with_an_empty_canvas_selection() {
    let mut s = store_with(store_chain());
    s.set_selection(Selection::Multi(vec![
        MultiItem::Node("n1".into()),
        MultiItem::Branch("seg1".into()),
    ]));
    let res = s.repeat_selection(2, false, None, None);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 1,
            solid_nodes: 0,
            branches: 1,
            conductors: 0
        })
    );
    assert_eq!(
        wiring(s.config())["seg3"],
        ("n1".to_string(), "n2".to_string())
    );
}

#[test]
fn a_repeat_round_trips_through_the_text_projection_exactly() {
    let mut s = store_with(store_chain());
    s.set_canvas_selection(canvas(&["n1"]));
    // link_params also exercises { expr } fields in the text format.
    s.repeat_selection(5, true, None, None);
    let parsed = openflume_core::text::parse_text(s.model_text());
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.config.as_ref(), Some(s.config()));
}

#[test]
fn with_a_variant_active_the_repeat_diffs_into_the_variant_patch_and_survives_switching() {
    let mut s = store_with(store_chain());
    let id = s.create_variant("Cold day");
    s.set_canvas_selection(canvas(&["n1"]));
    let res = s.repeat_selection(3, false, None, None);
    ok(&s);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 2,
            solid_nodes: 0,
            branches: 2,
            conductors: 0
        })
    );
    let patch = s.variant(&id).unwrap().patch.clone().unwrap();
    let added = patch.added.as_ref().unwrap();
    assert_eq!(
        added
            .nodes
            .as_ref()
            .unwrap()
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["n2", "n3"]
    );
    assert_eq!(
        added
            .branches
            .as_ref()
            .unwrap()
            .iter()
            .map(|b| b.id.as_str())
            .collect::<Vec<_>>(),
        ["seg3", "seg4"]
    );
    assert_eq!(
        serde_json::to_value(patch.branches.as_ref().unwrap()).unwrap(),
        json!({ "seg2": { "from": "n3" } })
    );
    // The file text still parses back to the same base (variants included).
    let parsed = openflume_core::text::parse_text(s.model_text());
    assert!(parsed.errors.is_empty());
    assert_eq!(parsed.config.as_ref(), Some(s.base()));
    s.set_active_variant(None);
    assert_eq!((s.config().nodes.len(), s.config().branches.len()), (3, 2));
    s.set_active_variant(Some(&id));
    assert_eq!(
        s.config()
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "n1", "b", "n2", "n3"]
    );
    assert_eq!(
        wiring(s.config()),
        w(&[
            ("seg1", "a", "n1"),
            ("seg2", "n3", "b"),
            ("seg3", "n1", "n2"),
            ("seg4", "n2", "n3")
        ])
    );
}

#[test]
fn a_single_copy_repeat_also_selects_the_copy_in_the_inspector() {
    let mut s = store_with(store_chain());
    s.set_canvas_selection(canvas(&["n1"]));
    assert_eq!(s.selection(), &Selection::None);
    s.repeat_selection(2, false, None, None);
    assert_eq!(s.selection(), &Selection::Node("n2".into()));
    assert_eq!(s.canvas_selection(), ["n2"]);
}

#[test]
fn split_branch_divides_a_pipe_into_equal_segments_as_one_undo_step() {
    let mut v = doc(
        vec![
            json!({ "id": "A", "type": "boundary", "x": 100, "y": 100, "pressure": 2e5, "temperature": 300, "label": "In" }),
            json!({ "id": "B", "type": "boundary", "x": 300, "y": 100, "pressure": 1e5, "temperature": 300, "label": "Out" }),
        ],
        vec![json!({ "id": "b1", "from": "A", "to": "B", "label": "Pipe",
                     "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } })],
    );
    v["meta"]["name"] = json!("Dup");
    let mut s = store_with(decode(v));
    let res = s.split_branch("b1", 3, true);
    ok(&s);
    assert_eq!(
        res,
        Some(RepeatCounts {
            nodes: 2,
            solid_nodes: 0,
            branches: 2,
            conductors: 0
        })
    );
    assert_eq!((s.config().nodes.len(), s.config().branches.len()), (4, 3));
    assert_eq!(
        wiring(s.config()),
        w(&[
            ("b1", "m2", "B"),
            ("b1_seg1", "A", "m1"),
            ("b1_seg2", "m1", "m2")
        ])
    );
    assert_eq!(s.canvas_selection(), ["m1", "m2"]);
    assert_eq!(s.notice(), "Split b1 into 3 segments: 2 nodes, 2 branches");
    assert_eq!(s.undo_depth(), 1);
    s.undo();
    assert_eq!((s.config().nodes.len(), s.config().branches.len()), (2, 1));
    s.redo();
    assert_eq!(s.config().branches.len(), 3);
}

#[test]
fn failed_splits_announce_and_leave_no_undo_entry() {
    let mut s = store_with(split_cfg(pipe_json()));
    assert_eq!(s.split_branch("p1", 1, false), None);
    assert!(s.notice().contains("segments must be an integer"));
    assert_eq!(s.split_branch("ghost", 2, false), None);
    assert_eq!(s.notice(), "Cannot split branch: unknown branch 'ghost'");
    assert_eq!(s.undo_depth(), 0);
    assert!(!s.dirty());
}

#[test]
fn duplicate_pins_the_legacy_first_free_naming() {
    let mut v = doc(
        vec![
            json!({ "id": "A", "type": "boundary", "x": 100, "y": 100, "pressure": 2e5, "temperature": 300, "label": "In" }),
            json!({ "id": "B", "type": "boundary", "x": 300, "y": 100, "pressure": 1e5, "temperature": 300, "label": "Out" }),
        ],
        vec![
            json!({ "id": "b1", "from": "A", "to": "B", "label": "Pipe", "component": pipe_json() }),
        ],
    );
    v["meta"]["name"] = json!("Dup");
    let mut s = store_with(decode(v));
    s.set_canvas_selection(canvas(&["A", "B"]));
    let res = s.duplicate_selection().unwrap();
    assert_eq!((res.nodes, res.branches, res.conductors), (2, 1, 0));
    let c = s.config();
    let a1 = c.nodes.iter().find(|n| n.id == "A1").unwrap();
    let b1 = c.nodes.iter().find(|n| n.id == "B1").unwrap();
    assert_eq!(
        (a1.label.as_deref(), b1.label.as_deref()),
        (Some("In copy"), Some("Out copy"))
    );
    assert_eq!(
        ((a1.x, a1.y), (b1.x, b1.y)),
        ((130.0, 130.0), (330.0, 130.0))
    );
    let copy = c.branches.iter().find(|b| b.id == "b2").unwrap();
    assert_eq!(
        (copy.from.as_str(), copy.to.as_str(), copy.label.as_deref()),
        ("A1", "B1", Some("Pipe copy"))
    );
    assert_eq!(s.canvas_selection(), ["A1", "B1"]);
    assert_eq!(s.notice(), "Duplicated 2 nodes, 1 branch");
}

#[test]
fn duplicate_pins_j_to_j1_and_n12_to_the_first_free_n() {
    let v = doc(
        vec![
            boundary("a", 0.0),
            internal("j", 100.0),
            internal("n12", 200.0),
            boundary("b", 300.0),
        ],
        vec![
            pipe("in", "a", "j"),
            pipe("p9", "j", "n12"),
            pipe("out", "n12", "b"),
        ],
    );
    let mut s = store_with(decode(v));
    s.set_canvas_selection(canvas(&["j", "n12"]));
    assert!(s.duplicate_selection().is_some());
    let ids: Vec<&str> = s.config().nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["a", "j", "n12", "b", "j1", "n1"]);
    // The induced branch takes the fixed branch prefix: p9 → b1, never p1.
    let b1 = s.config().branches.iter().find(|b| b.id == "b1").unwrap();
    assert_eq!((b1.from.as_str(), b1.to.as_str()), ("j1", "n1"));
    s.set_canvas_selection(canvas(&["j"]));
    s.duplicate_selection();
    assert!(s.config().nodes.iter().any(|n| n.id == "j2"));
}

#[test]
fn duplicate_retargets_expr_references_on_copies_to_the_copied_members() {
    let mut v = doc(
        vec![
            boundary("a", 0.0),
            json!({ "id": "n1", "type": "internal", "x": 100, "y": 0, "volume": { "expr": "pipe('p1').volume" }, "pressure": 1.5e5, "temperature": 300 }),
            json!({ "id": "n2", "type": "internal", "x": 200, "y": 0, "volume": 1e-3, "pressure": 1.2e5, "temperature": 300 }),
            boundary("b", 300.0),
        ],
        vec![
            pipe("seg1", "a", "n1"),
            pipe("p1", "n1", "n2"),
            pipe("seg2", "n2", "b"),
        ],
    );
    v["meta"]["name"] = json!("Expr");
    let mut s = store_with(decode(v));
    s.set_canvas_selection(canvas(&["n1", "n2"]));
    assert!(s.duplicate_selection().is_some());
    let c = s.config();
    let copy = c.nodes.iter().find(|n| n.id == "n3").unwrap();
    assert_eq!(
        serde_json::to_value(&copy.volume).unwrap(),
        json!({ "expr": "pipe('b1').volume" })
    );
    let b1 = c.branches.iter().find(|b| b.id == "b1").unwrap();
    assert_eq!((b1.from.as_str(), b1.to.as_str()), ("n3", "n4"));
    let orig = c.nodes.iter().find(|n| n.id == "n1").unwrap();
    assert_eq!(
        serde_json::to_value(&orig.volume).unwrap(),
        json!({ "expr": "pipe('p1').volume" })
    );
}

#[test]
fn analyze_repeat_selection_reports_can_repeat_seam_and_reason() {
    let mut v = serde_json::to_value(store_chain()).unwrap();
    v["nodes"]
        .as_array_mut()
        .unwrap()
        .insert(1, boundary("c", 0.0));
    v["branches"].as_array_mut().unwrap().insert(
        1,
        json!({ "id": "segB", "from": "c", "to": "n1", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }),
    );
    let config = decode(v);
    let none = analyze_repeat_selection(&config, &Selection::None, &[]);
    assert!(!none.can_repeat && none.seam_branch.is_none() && none.reason.is_some());
    let ambiguous = analyze_repeat_selection(&config, &Selection::None, &canvas(&["n1"]));
    assert!(!ambiguous.can_repeat && ambiguous.seam_branch.is_none());
    assert!(
        ambiguous
            .reason
            .unwrap()
            .contains("multiple branches enter the unit")
    );
    assert_eq!(ambiguous.members, members(&["n1"], &[]));
    let resolved = analyze_repeat_selection(
        &config,
        &Selection::Multi(vec![
            MultiItem::Node("n1".into()),
            MultiItem::Branch("segB".into()),
        ]),
        &canvas(&["n1"]),
    );
    assert!(resolved.can_repeat);
    assert_eq!(resolved.seam_branch.as_deref(), Some("segB"));
    let derived = analyze_repeat_selection(&store_chain(), &Selection::None, &canvas(&["n1"]));
    assert_eq!(derived.seam_branch.as_deref(), Some("seg1"));
}
