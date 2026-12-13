//! Repeat/Split guard parity — the EXECUTION half.
//!
//! Port of the core-logic part of `src/ui/tests/repeatGuardParity.test.ts`.
//!
//! The TypeScript suite proves that the UI enablement predicate
//! (`analyzeRepeatSelection` / `analyzeSplitSelection`, in `src/ui/repeatSelection.ts`)
//! can never disagree with execution: `canRepeat: true` for exactly the
//! (members, seam) pairs `validate_repeat_unit` accepts, with the UI reason
//! being the execution error character for character. This file ports the
//! half that lives in core: one trigger config per `validate_repeat_unit`
//! guard, the execution outcome each row must produce, the "no rotted rows"
//! distinct-guard meta-test, Duplicate-mode and share-vs-drop behaviour, and
//! the split rejections.
//!
//! **For the app port:** the UI half (selection → members/seam derivation,
//! `can_repeat`/`reason`, `analyze_split_selection`) still has to be ported
//! with these same rows: every row below carries the `canvas_selection` /
//! `selection` the UI was fed (kept in comments) and whether the UI reason must
//! be the execution error verbatim (`verbatim`).
//!
//! COVERAGE DISCIPLINE (read this when adding a guard): every topology-level
//! rejection `validate_repeat_unit` can produce MUST have a row here whose
//! config trips it. The "each row trips a distinct guard" meta-test fails when
//! two rows collapse onto the same rejection — i.e. when a row has rotted and
//! no longer exercises anything.

use openflume_core::config::decode_network_config;
use openflume_core::repeat::{
    CrossingConductors, RepeatMembers, RepeatOptions, repeat_unit, split_pipe_branch,
    validate_repeat_unit,
};
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).expect("fixture decodes")
}

fn boundary(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": x, "y": 0, "pressure": 2e5, "temperature": 300 })
}

fn internal(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "internal", "x": x, "y": 0, "volume": 1e-3 })
}

fn pipe(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to,
            "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } })
}

fn doc(nodes: Vec<Value>, branches: Vec<Value>) -> Value {
    json!({
        "meta": { "name": "g", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    })
}

/// a --seg1--> n1 --seg2--> b : the minimal chainable unit {n1}.
fn chain_cfg() -> Value {
    doc(
        vec![boundary("a", 0.0), internal("n1", 1.0), boundary("b", 2.0)],
        vec![pipe("seg1", "a", "n1"), pipe("seg2", "n1", "b")],
    )
}

/// src --feed--> n1 --out--> out2(boundary): the unit {n1, out2}.
fn boundary_unit_cfg() -> Value {
    doc(
        vec![
            boundary("src", 0.0),
            internal("n1", 1.0),
            boundary("out2", 2.0),
        ],
        vec![pipe("feed", "src", "n1"), pipe("out", "n1", "out2")],
    )
}

/// a --in1--> x --x--> y --out1--> b : induced branch 'x' meets node 'x'.
fn colliding_cfg() -> Value {
    doc(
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
    )
}

/// a --in--> n1 --out--> b with wall node w1 (member) tied to ambient by the
/// CROSSING conductor 'n1' — its id collides with the member node n1, which
/// only matters once the conductor enters the id map ("share" mode).
fn crossing_collision_cfg() -> Value {
    let mut d = chain_cfg();
    d["branches"] = json!([pipe("in", "a", "n1"), pipe("out", "n1", "b")]);
    d["solidNodes"] = json!([
        { "id": "w1", "type": "solid", "x": 1, "y": 60, "temperature": 350, "mass": 2, "cp": 385 },
        { "id": "amb", "type": "ambient", "x": 0, "y": 60, "temperature": 290 },
    ]);
    d["conductors"] = json!([{ "id": "n1", "from": "w1", "to": "amb",
        "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } }]);
    d
}

/// src --seam--> y, x --xy--> y, x --exit--> sink : x is backfed.
fn backfed_cfg() -> Value {
    doc(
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
    )
}

/// a --entry--> n1 --o1--> b1 and n2 --o2--> b2 : two sinks, no unique exit.
fn ambiguous_exit_cfg() -> Value {
    doc(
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
    )
}

/// a --entry--> n1 <--> n2 : an induced cycle, so NO exit node exists.
fn cyclic_cfg() -> Value {
    doc(
        vec![boundary("a", 0.0), internal("n1", 1.0), internal("n2", 2.0)],
        vec![
            pipe("entry", "a", "n1"),
            pipe("f", "n1", "n2"),
            pipe("g", "n2", "n1"),
        ],
    )
}

/// n1 alone, no branches at all: nothing enters the unit.
fn isolated_cfg() -> Value {
    doc(vec![internal("n1", 1.0)], vec![])
}

/// a --seg1--> n1 <--segB-- c (merge): two branches enter the unit.
fn merge_cfg() -> Value {
    let mut d = chain_cfg();
    d["nodes"].as_array_mut().unwrap().push(boundary("c", 5.0));
    d["branches"]
        .as_array_mut()
        .unwrap()
        .push(pipe("segB", "c", "n1"));
    d
}

/// The store action's execution mode, mirrored exactly.
fn exec_options(nodes: &[&str], solids: &[&str], seam: Option<&str>) -> RepeatOptions {
    RepeatOptions {
        members: RepeatMembers {
            nodes: nodes.iter().map(ToString::to_string).collect(),
            solid_nodes: solids.iter().map(ToString::to_string).collect(),
        },
        seam_branch: seam.map(String::from),
        count: 2,
        link_params: false,
        canvas_offset: None,
        physical_offset: None,
        crossing_conductors: CrossingConductors::Share,
        id_strategy: None,
    }
}

struct Row {
    name: &'static str,
    config: fn() -> Value,
    /// What the UI is fed (`canvasSelection`); kept for the app port.
    canvas_selection: &'static [&'static str],
    nodes: &'static [&'static str],
    solids: &'static [&'static str],
    seam: Option<&'static str>,
    /// `Some(fragment)`: `repeat_unit` must reject with it; `None`: must succeed.
    error_contains: Option<&'static str>,
    /// UI reason must BE the execution error (single-predicate proof).
    verbatim: bool,
    /// UI-originated rejection execution cannot reproduce as-is.
    ui_only: bool,
}

fn rows() -> Vec<Row> {
    vec![
        // ── Happy paths: canRepeat ⇒ repeat_unit MUST succeed ──────────────
        Row {
            name: "happy path: single-node unit with derived seam",
            config: chain_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("seg1"),
            error_contains: None,
            verbatim: false,
            ui_only: false,
        },
        Row {
            // selection: multi [node n1, branch segB]
            name: "happy path: multi selection disambiguates an ambiguous seam",
            config: merge_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("segB"),
            error_contains: None,
            verbatim: false,
            ui_only: false,
        },
        // ── The guards added in the review pass (B2, S1, S2 + id-map extents)
        Row {
            name: "B2: unit containing a boundary node",
            config: boundary_unit_cfg,
            canvas_selection: &["n1", "out2"],
            nodes: &["n1", "out2"],
            solids: &[],
            seam: Some("feed"),
            error_contains: Some("boundary node(s) out2"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            name: "S1: cross-namespace id collision among unit entities",
            config: colliding_cfg,
            canvas_selection: &["x", "y"],
            nodes: &["x", "y"],
            solids: &[],
            seam: Some("in1"),
            error_contains: Some("share the id 'x'"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            // the ENTRY branch is renamed to 'x'; the induced branch to 'p1'
            name: "S1 (seam): the seam branch's id collides with a member node",
            config: || {
                let mut d = colliding_cfg();
                d["branches"][0]["id"] = json!("x");
                d["branches"][1]["id"] = json!("p1");
                d
            },
            canvas_selection: &["x", "y"],
            nodes: &["x", "y"],
            solids: &[],
            seam: Some("x"),
            error_contains: Some("the seam branch 'x' shares its id"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            name: "S1 (share): a shared crossing conductor's id collides with a member",
            config: crossing_collision_cfg,
            canvas_selection: &["n1", "w1"],
            nodes: &["n1"],
            solids: &["w1"],
            seam: Some("in"),
            error_contains: Some("the crossing conductor 'n1' shares its id"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            name: "S2: a member node is not reachable from the seam's target",
            config: backfed_cfg,
            canvas_selection: &["x", "y"],
            nodes: &["x", "y"],
            solids: &[],
            seam: Some("seam"),
            error_contains: Some("'x'"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            name: "ambiguous exit node (multiple sinks, divergent exit crossings)",
            config: ambiguous_exit_cfg,
            canvas_selection: &["n1", "n2"],
            nodes: &["n1", "n2"],
            solids: &[],
            seam: Some("entry"),
            error_contains: Some("ambiguous candidates"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            name: "no exit node (induced cycle: every member has an outgoing branch)",
            config: cyclic_cfg,
            canvas_selection: &["n1", "n2"],
            nodes: &["n1", "n2"],
            solids: &[],
            seam: Some("entry"),
            error_contains: Some("cannot determine the unit's exit node"),
            verbatim: true,
            ui_only: false,
        },
        Row {
            // selection: multi [node n1, branch seg2 (the EXIT branch)]
            name: "explicit seam pick that does NOT enter the unit",
            config: chain_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("seg2"),
            error_contains: Some("is not a branch entering the unit"),
            verbatim: true,
            ui_only: false,
        },
        // ── Member-set guards ──────────────────────────────────────────────
        Row {
            name: "duplicate member id",
            config: chain_cfg,
            canvas_selection: &["n1", "n1"],
            nodes: &["n1", "n1"],
            solids: &[],
            seam: Some("seg1"),
            error_contains: Some("duplicate member id 'n1'"),
            verbatim: true,
            ui_only: false,
        },
        // ── UI-originated rejections (no verbatim execution equivalent) ────
        Row {
            name: "empty selection (uiOnly — execution equivalent: the empty unit)",
            config: chain_cfg,
            canvas_selection: &[],
            nodes: &[],
            solids: &[],
            seam: None,
            error_contains: Some("the unit is empty"),
            verbatim: false,
            ui_only: true,
        },
        Row {
            name: "unknown member ids are filtered out before analysis (uiOnly)",
            config: chain_cfg,
            canvas_selection: &["ghost"],
            nodes: &["ghost"],
            solids: &[],
            seam: None,
            error_contains: Some("unknown fluid node member id(s): ghost"),
            verbatim: false,
            ui_only: true,
        },
        Row {
            name: "zero entry crossings: no seam can be derived (uiOnly)",
            config: isolated_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("anything"),
            error_contains: Some("not a branch entering the unit"),
            verbatim: false,
            ui_only: true,
        },
        Row {
            // With an explicit valid seam the unit WOULD execute — the
            // ambiguity is a selection-level problem, resolved by the
            // multi-selection row.
            name: "multiple entry crossings: the seam is ambiguous (uiOnly)",
            config: merge_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("seg1"),
            error_contains: None,
            verbatim: false,
            ui_only: true,
        },
        Row {
            // selection: multi [node n1, branch seg1, branch segB]
            name: "multiple SELECTED entry branches contradict each other (uiOnly)",
            config: merge_cfg,
            canvas_selection: &["n1"],
            nodes: &["n1"],
            solids: &[],
            seam: Some("seg1"),
            error_contains: None,
            verbatim: false,
            ui_only: true,
        },
    ]
}

mod repeat_guard_parity_execution_half {
    use super::*;

    #[test]
    fn every_row_executes_as_declared() {
        for row in rows() {
            let config = cfg(&(row.config)());
            let o = exec_options(row.nodes, row.solids, row.seam);
            let exec = repeat_unit(&config, &o);
            match row.error_contains {
                None => {
                    assert!(
                        exec.is_ok(),
                        "execution must succeed for: {} ({exec:?})",
                        row.name
                    );
                }
                Some(fragment) => {
                    let e = exec.expect_err(row.name).to_string();
                    assert!(
                        e.contains(fragment),
                        "{}: {e:?} lacks {fragment:?}",
                        row.name
                    );
                    // The same message comes from the one shared predicate.
                    if let Some(seam) = row.seam
                        && !row.ui_only
                    {
                        let v = validate_repeat_unit(
                            &config,
                            &o.members,
                            Some(seam),
                            CrossingConductors::Share,
                        )
                        .err()
                        .map(|e| e.to_string());
                        assert_eq!(v.as_deref(), Some(e.as_str()), "{}", row.name);
                    }
                }
            }
            // Unused here, but pinned so the app port sees them: the UI input
            // and whether its reason must equal the execution error.
            let _ = (row.canvas_selection, row.verbatim);
        }
    }

    #[test]
    fn each_exec_rejecting_row_trips_a_distinct_guard_no_rotted_rows() {
        let mut errors = Vec::new();
        for row in rows() {
            if row.error_contains.is_none() {
                continue;
            }
            let o = exec_options(row.nodes, row.solids, row.seam);
            let e = repeat_unit(&cfg(&(row.config)()), &o)
                .expect_err(&format!("row stopped rejecting: {}", row.name))
                .to_string();
            errors.push(e);
        }
        // If two rows produce the SAME error string, one of them no longer
        // exercises a distinct guard — or a guard was removed without removing
        // its row. Either way the table needs attention.
        let distinct: std::collections::HashSet<&String> = errors.iter().collect();
        assert_eq!(distinct.len(), errors.len(), "{errors:#?}");
        // Sanity: the table covers every chained-mode guard review added —
        // boundary (B2), the three id-collision guards (S1 × 3), reachability
        // (S2), the two exit-node failures, and the non-entry-seam guard.
        assert!(errors.len() >= 9);
    }

    #[test]
    fn the_user_reported_case_selecting_a_boundary_node_disables_repeat() {
        // The exact report: a boundary node selected on its own. The UI derives
        // members [out2] and seam 'out' (the only branch entering {out2}).
        let config = cfg(&boundary_unit_cfg());
        let e = repeat_unit(&config, &exec_options(&["out2"], &[], Some("out")))
            .unwrap_err()
            .to_string();
        assert!(e.contains("boundary node(s) out2"), "{e}");
        assert!(e.contains("use Duplicate instead"), "{e}");
    }

    #[test]
    fn duplicate_mode_stays_legal_for_boundary_units() {
        let config = cfg(&boundary_unit_cfg());
        let v = validate_repeat_unit(
            &config,
            &exec_options(&["n1", "out2"], &[], None).members,
            None,
            CrossingConductors::Share,
        );
        assert!(v.is_ok());
    }

    #[test]
    fn the_share_mode_crossing_collision_is_mode_dependent_drop_still_repeats() {
        // Documents WHY the UI validates in "share": it is the mode the store
        // action executes. In "drop" mode the same unit is legal.
        let config = cfg(&crossing_collision_cfg());
        let mut o = exec_options(&["n1"], &["w1"], Some("in"));
        o.crossing_conductors = CrossingConductors::Drop;
        assert!(repeat_unit(&config, &o).is_ok());
        o.crossing_conductors = CrossingConductors::Share;
        assert!(repeat_unit(&config, &o).is_err());
    }
}

/* ------------------------------------------------------------------ */
/* Split parity — the execution half of analyzeSplitSelection          */
/* ------------------------------------------------------------------ */

fn split_cfg(component: Value) -> Value {
    doc(
        vec![boundary("A", 0.0), boundary("B", 1.0)],
        vec![json!({ "id": "p1", "from": "A", "to": "B", "component": component })],
    )
}

mod split_guard_parity_execution_half {
    use super::*;

    fn pipe_component() -> Value {
        json!({ "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 })
    }

    #[test]
    fn pipe_branch_enabled_and_the_split_succeeds() {
        let config = cfg(&split_cfg(pipe_component()));
        assert!(split_pipe_branch(&config, "p1", 2, false).is_ok());
    }

    /// The UI tooltip reason IS the execution error (one predicate:
    /// `validate_split_branch`).
    #[test]
    fn disabled_rows_reject_with_the_verbatim_core_error() {
        use openflume_core::repeat::validate_split_branch;
        let non_pipe = cfg(&split_cfg(
            json!({ "type": "orifice", "area": 1e-3, "cd": 0.6 }),
        ));
        let mut dangling_raw = split_cfg(pipe_component());
        dangling_raw["branches"][0]["to"] = json!("ghost");
        let dangling = cfg(&dangling_raw);
        let ok_cfg = cfg(&split_cfg(pipe_component()));
        for (config, id) in [(&non_pipe, "p1"), (&dangling, "p1"), (&ok_cfg, "ghost")] {
            let exec = split_pipe_branch(config, id, 2, false).unwrap_err();
            let predicate = validate_split_branch(config, id).unwrap_err();
            assert_eq!(exec, predicate);
        }
    }
}
