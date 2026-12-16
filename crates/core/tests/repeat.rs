//! `repeat_unit` — the primitive that clones a subgraph "unit" into a chain of
//! per-instance copies (Repeat-N with a seam branch; no seam gives
//! Duplicate). Two composing parameter rules are under test:
//!
//! * Rule 1 (always): cloned `{ expr }` values are rewritten so references
//!   point at the instance's OWN members; non-member and `reg('…')`
//!   references are untouched.
//! * Rule 2 (`link_params`): cloned plain-number fields on allowlist fields
//!   become `{ expr: "<accessor>('<templateId>').<field>" }`, binding the copy
//!   back to instance 1. Canvas x/y, physical `position.*` and fields already
//!   holding `{ expr }` are skipped.
//!
//! Port of the core-logic parts of `src/ui/tests/repeat.test.ts`. The headline
//! test rebuilds the shipped 20-segment cryogenic-line example
//! (`examples/cryogenic-line-cooldown.fn`) from a ONE-segment template and
//! compares structure + RESOLVED physics against it. Conductor labels match
//! exactly (`instance_label` remaps the member ids inside them); only
//! physical position.x — i·segLen shipped vs x+(i−1)·offset here — is compared
//! to summation-order precision rather than exactly.
//!
//! Not ported here (app port): nothing in that file is UI-only — it imports
//! only core functions — but the TypeScript non-integer / NaN `count` cases
//! are unrepresentable with a signed-integer `count`.
//!
//! `validate_network` assertions run against the stub until the `validate`
//! port lands (see docs/dev/porting-record.md).

use openflume_core::math::DetMath;
use std::collections::HashSet;

use openflume_core::config::decode_network_config;
use openflume_core::param_bindings::resolve_network_parameters;
use openflume_core::repeat::{
    CanvasOffset, CrossingConductors, IdStrategy, PhysicalOffset, RepeatMembers, RepeatOptions,
    RepeatOutput, analyze_repeat_unit, repeat_unit,
};
use openflume_core::schema::{
    Branch, Conductor, FluidNode, NetworkConfig, NodeKind, Param, SolidNode,
};
use openflume_core::text::parse_text;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

use CrossingConductors::{Drop, Share};

/* ------------------------------------------------------------------ */
/* Fixture helpers                                                     */
/* ------------------------------------------------------------------ */

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).expect("fixture decodes")
}

fn pipe_component() -> Value {
    json!({ "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 })
}

fn pipe(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": pipe_component() })
}

fn boundary(id: &str, x: f64, p: f64) -> Value {
    json!({ "id": id, "type": "boundary", "x": x, "y": 0, "pressure": p, "temperature": 300 })
}

fn internal(id: &str, x: f64) -> Value {
    json!({ "id": id, "type": "internal", "x": x, "y": 0, "volume": 1e-3 })
}

/// A steady incompressible-water document around the given parts.
fn doc(nodes: Vec<Value>, branches: Vec<Value>) -> Value {
    json!({
        "meta": { "name": "t", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    })
}

fn branch_by_id<'a>(c: &'a NetworkConfig, id: &str) -> &'a Branch {
    c.branches
        .iter()
        .find(|b| b.id == id)
        .unwrap_or_else(|| panic!("branch {id}"))
}
fn node_by_id<'a>(c: &'a NetworkConfig, id: &str) -> &'a FluidNode {
    c.nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| panic!("node {id}"))
}
fn solid_by_id<'a>(c: &'a NetworkConfig, id: &str) -> &'a SolidNode {
    c.solid_nodes
        .iter()
        .flatten()
        .find(|s| s.id == id)
        .unwrap_or_else(|| panic!("solid {id}"))
}
fn conductor_by_id<'a>(c: &'a NetworkConfig, id: &str) -> &'a Conductor {
    c.conductors
        .iter()
        .flatten()
        .find(|k| k.id == id)
        .unwrap_or_else(|| panic!("conductor {id}"))
}

fn ends(b: &Branch) -> (&str, &str) {
    (b.from.as_str(), b.to.as_str())
}
fn cends(c: &Conductor) -> (&str, &str) {
    (c.from.as_str(), c.to.as_str())
}

/// The persisted JSON of a branch's component / a conductor's type / a node.
fn comp(c: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(&branch_by_id(c, id).component).unwrap()
}
fn ctype(c: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(&conductor_by_id(c, id).spec).unwrap()
}
fn njson(c: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(node_by_id(c, id)).unwrap()
}
fn sjson(c: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(solid_by_id(c, id)).unwrap()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

fn members(nodes: &[&str], solids: &[&str]) -> RepeatMembers {
    RepeatMembers {
        nodes: s(nodes),
        solid_nodes: s(solids),
    }
}

/// Options in the style of the TS tests (explicit link/offset/crossing).
fn opts(
    nodes: &[&str],
    solids: &[&str],
    seam: Option<&str>,
    count: i64,
    link: bool,
    canvas: (f64, f64),
    crossing: CrossingConductors,
) -> RepeatOptions {
    RepeatOptions {
        members: members(nodes, solids),
        seam_branch: seam.map(String::from),
        count,
        link_params: link,
        canvas_offset: Some(CanvasOffset {
            x: canvas.0,
            y: canvas.1,
        }),
        physical_offset: None,
        crossing_conductors: crossing,
        id_strategy: None,
    }
}

fn ok(r: Result<RepeatOutput, openflume_core::repeat::RepeatError>) -> RepeatOutput {
    r.unwrap_or_else(|e| panic!("repeat_unit failed: {e}"))
}

fn err_of(r: Result<RepeatOutput, openflume_core::repeat::RepeatError>) -> String {
    r.expect_err("expected a rejection").to_string()
}

fn assert_validates(config: &NetworkConfig) {
    assert_eq!(validate_network(config), Vec::<String>::new());
}

/// Global repeat invariant: after a successful repeat, NO member fluid node of
/// ANY instance — the template included — may have zero inflow. Every
/// non-boundary member node keeps at least one incoming branch. This guards
/// against orphaned clones (exit-crossing rewiring and seam-reachability
/// bugs). `instances` is `RepeatOutput::instances`: per the documented order
/// each entry leads with that generated instance's fluid node ids, so
/// `[..|members.nodes|]` recovers them.
fn expect_all_instances_fed(
    config: &NetworkConfig,
    opts: &RepeatOptions,
    instances: &[Vec<String>],
) {
    let mut per_instance: Vec<Vec<String>> = vec![opts.members.nodes.clone()];
    for created in instances {
        per_instance.push(created[..opts.members.nodes.len()].to_vec());
    }
    for (k, node_ids) in per_instance.iter().enumerate() {
        for id in node_ids {
            let node = config
                .nodes
                .iter()
                .find(|n| &n.id == id)
                .unwrap_or_else(|| panic!("instance {} member '{id}' missing", k + 1));
            if node.node_type == NodeKind::Boundary {
                continue;
            }
            assert!(
                config.branches.iter().any(|b| &b.to == id),
                "instance {} node '{id}' must have an incoming branch",
                k + 1
            );
        }
    }
}

/* ------------------------------------------------------------------ */
/* Cryo golden fixtures                                                */
/* ------------------------------------------------------------------ */

const N: i64 = 20;
const SEG_LEN: f64 = 61.0 / 20.0; // 3.05 m per segment
const DIAMETER: f64 = 0.0159; // 15.9 mm ID
const OUTER_DIAMETER: f64 = 0.019;
const ROUGHNESS: f64 = 1.5e-6;
const P_IN: f64 = 517000.0; // 75 psia
const P_OUT: f64 = 83000.0; // 0.82 atm

fn wall_mass() -> f64 {
    8960.0 * (std::f64::consts::PI / 4.0) * (OUTER_DIAMETER.dpowi(2) - DIAMETER.dpowi(2)) * SEG_LEN
}

fn metres(x: f64, y: f64, z: f64) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

/// One segment of the cryogenic cooldown line, as a repeatable unit. The
/// member node/wall/conductor fields that the shipped model binds by hand in
/// its post-pass are written as the SAME expressions here (volume ← feeding
/// pipe, conductor geometry ← pipe geometry), so Rule 1 alone reproduces the
/// per-instance bindings and Rule 2 reproduces the link-to-instance-1 ones.
fn cryo_template() -> NetworkConfig {
    cfg(&json!({
        "meta": { "name": "Cryogenic line cooldown", "version": 2 },
        "settings": { "mode": "transient", "dt": 1, "endTime": 80, "timeStepping": "fixed",
                      "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Hydrogen" } },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 2, "y": 2, "position": metres(0.0, 0.0, 0.0),
              "pressure": P_IN, "quality": 0, "label": "LH₂ supply (75 psia)" },
            { "id": "n1", "type": "internal", "x": 4 + 45, "y": 4, "position": metres(SEG_LEN, 0.0, 0.0),
              "volume": { "expr": "pipe('seg1').volume" }, "temperature": 300, "pressure": P_OUT,
              "label": "Segment 1" },
            { "id": "outlet", "type": "boundary", "x": 947, "y": 2,
              "position": metres(f64::from(N as i32 + 1) * SEG_LEN, 0.0, 0.0),
              "pressure": P_OUT, "temperature": 300, "label": "Outlet (atm)" },
        ],
        "branches": [
            { "id": "seg1", "from": "inlet", "to": "n1",
              "component": { "type": "pipe", "length": SEG_LEN, "diameter": DIAMETER, "roughness": ROUGHNESS },
              "label": "Segment 1" },
            // Named seg21 (not seg2) so instances 2..20 allocate seg2..seg20
            // without colliding with the exit branch.
            { "id": "seg21", "from": "n1", "to": "outlet",
              "component": { "type": "pipe", "length": SEG_LEN, "diameter": DIAMETER, "roughness": ROUGHNESS },
              "label": "Segment 21" },
        ],
        "solidNodes": [
            { "id": "wall1", "type": "solid", "x": 2 + 45, "y": -73,
              "position": metres(SEG_LEN, 0.0, (DIAMETER + OUTER_DIAMETER) / 4.0),
              "temperature": 300, "mass": wall_mass(), "cp": { "material": "ofhc-copper" },
              "label": "Wall 1" },
        ],
        "conductors": [
            { "id": "conv1", "from": "wall1", "to": "n1",
              "type": { "kind": "convection", "area": { "expr": "pipe('seg1').surfaceArea" },
                        "correlation": { "model": "miropolskii",
                                         "diameter": { "expr": "pipe('seg1').diameter" },
                                         "flowArea": { "expr": "pipe('seg1').area" } } },
              "label": "Conv wall1-n1" },
        ],
    }))
}

fn cryo_options() -> RepeatOptions {
    RepeatOptions {
        members: members(&["n1"], &["wall1"]),
        seam_branch: Some("seg1".into()),
        count: 20,
        link_params: true,
        canvas_offset: Some(CanvasOffset { x: 45.0, y: 0.0 }),
        physical_offset: Some(PhysicalOffset {
            x: SEG_LEN,
            y: 0.0,
            z: 0.0,
        }),
        crossing_conductors: Share,
        id_strategy: None,
    }
}

fn cryo_result() -> RepeatOutput {
    ok(repeat_unit(&cryo_template(), &cryo_options()))
}

/// The shipped example (`examples/cryogenic-line-cooldown.fn`).
fn shipped_cryo() -> NetworkConfig {
    let text = include_str!("../../../examples/cryogenic-line-cooldown.fn");
    let parsed = parse_text(text);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    parsed.document.expect("shipped example parses")
}

fn range_ids(prefix: &str, from: i64, to: i64) -> Vec<String> {
    (from..=to).map(|k| format!("{prefix}{k}")).collect()
}

mod cryo_golden {
    use super::*;

    #[test]
    fn repeats_the_one_segment_template_into_the_shipped_20_segment_counts() {
        let out = cryo_result();
        let got = &out.config;
        assert_eq!(
            got.nodes
                .iter()
                .filter(|n| n.node_type == NodeKind::Internal)
                .count(),
            20
        );
        assert_eq!(got.solid_nodes.as_ref().unwrap().len(), 20);
        assert_eq!(got.conductors.as_ref().unwrap().len(), 20);
        assert_eq!(got.branches.len(), 21);

        // Bookkeeping: every created id, in instance order (fluid, solid, seam
        // clone, induced conductor — the template has no induced branches).
        assert_eq!(out.created.nodes, range_ids("n", 2, 20));
        assert_eq!(out.created.solid_nodes, range_ids("wall", 2, 20));
        assert_eq!(out.created.branches, range_ids("seg", 2, 20));
        assert_eq!(out.created.conductors, range_ids("conv", 2, 20));
        assert_eq!(out.instances.len(), 19);
        assert_eq!(out.instances[0], s(&["n2", "wall2", "seg2", "conv2"]));
        assert_eq!(out.instances[18], s(&["n20", "wall20", "seg20", "conv20"]));
    }

    #[test]
    fn chains_inlet_through_n20_to_outlet_with_conv_i_wall_i_to_n_i() {
        let out = cryo_result();
        let got = &out.config;
        for i in 1..=20 {
            let seg = branch_by_id(got, &format!("seg{i}"));
            let from = if i == 1 {
                "inlet".to_string()
            } else {
                format!("n{}", i - 1)
            };
            assert_eq!(seg.from, from, "seg{i}.from");
            assert_eq!(seg.to, format!("n{i}"), "seg{i}.to");
            let conv = conductor_by_id(got, &format!("conv{i}"));
            assert_eq!(
                (conv.from.to_string(), conv.to.to_string()),
                (format!("wall{i}"), format!("n{i}")),
                "conv{i}"
            );
        }
        // The exit crossing is rewired to the LAST instance's exit node.
        assert_eq!(ends(branch_by_id(got, "seg21")), ("n20", "outlet"));
        // The template (instance 1) is left in place.
        assert_eq!(branch_by_id(got, "seg1").from, "inlet");
        // Global invariant: no member node of any instance is starved of inflow.
        expect_all_instances_fed(got, &cryo_options(), &out.instances);
    }

    #[test]
    fn matches_the_shipped_models_resolved_physics_exactly() {
        let got = resolve_network_parameters(&cryo_result().config)
            .unwrap()
            .config;
        let want = resolve_network_parameters(&shipped_cryo()).unwrap().config;
        for i in 1..=21 {
            let (gb, wb) = (
                comp(&got, &format!("seg{i}")),
                comp(&want, &format!("seg{i}")),
            );
            for field in ["length", "diameter", "roughness"] {
                assert_eq!(gb[field], wb[field], "seg{i}.{field}");
            }
        }
        for i in 1..=20 {
            let (gn, wn) = (
                node_by_id(&got, &format!("n{i}")),
                node_by_id(&want, &format!("n{i}")),
            );
            assert_eq!(gn.volume, wn.volume, "n{i}.volume");
            assert_eq!(gn.pressure, wn.pressure, "n{i}.pressure");
            assert_eq!(gn.temperature, wn.temperature, "n{i}.temperature");

            let (gs, ws) = (
                solid_by_id(&got, &format!("wall{i}")),
                solid_by_id(&want, &format!("wall{i}")),
            );
            assert_eq!(gs.mass, ws.mass, "wall{i}.mass");
            assert_eq!(gs.temperature, ws.temperature, "wall{i}.temperature");

            let (gc, wc) = (
                ctype(&got, &format!("conv{i}")),
                ctype(&want, &format!("conv{i}")),
            );
            assert_eq!(gc["area"], wc["area"], "conv{i}.area");
            assert_eq!(
                gc["correlation"]["diameter"], wc["correlation"]["diameter"],
                "conv{i} corr diameter"
            );
            assert_eq!(
                gc["correlation"]["flowArea"], wc["correlation"]["flowArea"],
                "conv{i} corr flowArea"
            );
        }
    }

    #[test]
    fn matches_the_shipped_model_structurally_raw_entity_identity() {
        let got = cryo_result().config;
        let want = shipped_cryo();

        // Seam clones seg2..seg20 are identical to the hand-built+post-passed
        // model: Rule 2 produces exactly `pipe('seg1').<field>` for i ≥ 2.
        for i in 2..=20 {
            assert_eq!(
                branch_by_id(&got, &format!("seg{i}")),
                branch_by_id(&want, &format!("seg{i}")),
                "seg{i}"
            );
        }
        // Walls: identical except physical position (see the layout test).
        for i in 2..=20 {
            let mut gs = solid_by_id(&got, &format!("wall{i}")).clone();
            let mut ws = solid_by_id(&want, &format!("wall{i}")).clone();
            gs.position = None;
            ws.position = None;
            assert_eq!(gs, ws, "wall{i}");
        }
        // Conductors: identical INCLUDING the label — instance_label remaps the
        // member ids inside "Conv wall1-n1" through the instance id map,
        // landing exactly on the shipped "Conv wall{i}-n{i}".
        for i in 2..=20 {
            let id = format!("conv{i}");
            assert_eq!(
                conductor_by_id(&got, &id),
                conductor_by_id(&want, &id),
                "{id}"
            );
            assert_eq!(
                conductor_by_id(&got, &id).label.as_deref(),
                Some(format!("Conv wall{i}-n{i}").as_str())
            );
        }
        // Nodes: volume matches the shipped `pipe('seg{i}').volume` (Rule 1);
        // pressure/temperature are linked to instance 1 (Rule 2) where the
        // shipped model keeps literals — resolved physics is identical.
        for i in [2, 10, 20] {
            let id = format!("n{i}");
            let (gn, wn) = (node_by_id(&got, &id), node_by_id(&want, &id));
            assert_eq!(gn.volume, wn.volume);
            assert_eq!(gn.pressure, Some(Param::expr("node('n1').pressure")));
            assert_eq!(gn.temperature, Some(Param::expr("node('n1').temperature")));
            assert_eq!(gn.label, wn.label);
        }
        // The exit branch is REWIRED, never cloned: it stays literal where the
        // shipped post-pass bound it to pipe('seg1') — resolved-equal,
        // raw-differs.
        let seg21 = comp(&got, "seg21");
        assert_eq!(seg21["length"], json!(SEG_LEN));
        assert_eq!(seg21["diameter"], json!(DIAMETER));
        assert_eq!(seg21["roughness"], json!(ROUGHNESS));
        assert!(comp(&want, "seg21")["length"].get("expr").is_some());
    }

    #[test]
    fn matches_the_shipped_physical_layout_to_summation_order_precision() {
        let got = cryo_result().config;
        let want = shipped_cryo();
        // The shipped model computes position.x = i * segLen; repeat_unit adds
        // x + (i-1)·offset. Both are 3.05·i up to one ulp of summation order
        // (e.g. 18.3 vs 18.299999999999997) — physically irrelevant, so compare
        // to 12 decimal digits rather than exactly.
        let axis =
            |p: &Option<Param>| -> f64 { p.as_ref().and_then(Param::value).expect("literal axis") };
        for i in 1..=20 {
            let id = format!("n{i}");
            let (gp, wp) = (
                node_by_id(&got, &id).position.clone().unwrap(),
                node_by_id(&want, &id).position.clone().unwrap(),
            );
            assert!(
                (axis(&gp.x) - axis(&wp.x)).abs() < 0.5e-12,
                "{id}.position.x"
            );
            assert_eq!(gp.y, wp.y, "{id}.position.y");
            assert_eq!(gp.z, wp.z, "{id}.position.z");
            let id = format!("wall{i}");
            let (gs, ws) = (
                solid_by_id(&got, &id).position.clone().unwrap(),
                solid_by_id(&want, &id).position.clone().unwrap(),
            );
            assert!(
                (axis(&gs.x) - axis(&ws.x)).abs() < 0.5e-12,
                "{id}.position.x"
            );
            assert_eq!(gs.z, ws.z, "{id}.position.z");
        }
        // Canvas offsets land exactly (integers): n{i} at 4+45i, wall{i} at 2+45i.
        for i in [2, 20] {
            assert_eq!(
                node_by_id(&got, &format!("n{i}")).x,
                node_by_id(&want, &format!("n{i}")).x
            );
            let (gs, ws) = (
                solid_by_id(&got, &format!("wall{i}")),
                solid_by_id(&want, &format!("wall{i}")),
            );
            assert_eq!(gs.x, ws.x);
            assert_eq!(gs.y, ws.y);
        }
    }

    #[test]
    fn produces_a_config_that_validate_network_accepts_with_zero_errors() {
        assert_validates(&cryo_result().config);
        // Guard the cross-import itself: the shipped model is healthy too.
        assert_validates(&shipped_cryo());
    }

    #[test]
    fn classifies_the_cryo_template_via_analyze_repeat_unit() {
        let a = analyze_repeat_unit(&cryo_template(), &cryo_options().members).unwrap();
        assert!(a.induced_branches.is_empty());
        assert_eq!(a.induced_conductors, s(&["conv1"]));
        assert_eq!(a.entry_crossings, s(&["seg1"]));
        assert_eq!(a.exit_crossings, s(&["seg21"]));
        assert!(a.crossing_conductors.is_empty());
        assert_eq!(a.seam_branch.as_deref(), Some("seg1"));
        assert_eq!(a.seam_error, None);
        assert_eq!(a.exit_node.as_deref(), Some("n1"));
        assert_eq!(a.exit_error, None);
    }
}

mod purity {
    use super::*;

    #[test]
    fn never_mutates_the_input_config_and_returns_an_independent_clone() {
        let template = cryo_template();
        let snapshot = template.clone();
        let mut o = cryo_options();
        o.count = 3;
        let r = ok(repeat_unit(&template, &o));
        assert_eq!(template, snapshot);
        assert_ne!(r.config, template);
    }
}

/* ------------------------------------------------------------------ */
/* Small fixtures                                                      */
/* ------------------------------------------------------------------ */

/// Two internal nodes chained by an induced branch, with one induced and one
/// crossing conductor — the fixture for Duplicate-mode and Rule 1/2 tests.
fn duplicate_base_json() -> Value {
    let mut d = doc(
        vec![
            boundary("a", 0.0, 2e5),
            json!({ "id": "n1", "type": "internal", "x": 100, "y": 100, "volume": 1e-3,
                    "pressure": 1.5e5, "temperature": 300 }),
            json!({ "id": "n2", "type": "internal", "x": 200, "y": 100, "volume": 2e-3,
                    "pressure": 1.2e5, "temperature": 300 }),
            json!({ "id": "b", "type": "boundary", "x": 300, "y": 100, "pressure": 1e5, "temperature": 300 }),
        ],
        vec![
            pipe("seg1", "a", "n1"), // entry crossing
            pipe("p1", "n1", "n2"),  // induced
            pipe("seg2", "n2", "b"), // exit crossing
        ],
    );
    d["solidNodes"] = json!([
        { "id": "wall1", "type": "solid", "x": 150, "y": 150, "temperature": 350, "mass": 2, "cp": 385 },
        { "id": "amb", "type": "ambient", "x": 0, "y": 150, "temperature": 290 },
    ]);
    d["conductors"] = json!([
        { "id": "w1", "from": "wall1", "to": "n1", // induced
          "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
        { "id": "cx", "from": "wall1", "to": "amb", // crossing
          "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
    ]);
    d
}

/// One-segment line a → n1 → b; the exit branch keeps the given id.
fn one_segment_json(exit_branch_id: &str) -> Value {
    doc(
        vec![
            boundary("a", 0.0, 2e5),
            internal("n1", 1.0),
            boundary("b", 2.0, 1e5),
        ],
        vec![pipe("seg1", "a", "n1"), pipe(exit_branch_id, "n1", "b")],
    )
}

fn one_segment() -> NetworkConfig {
    cfg(&one_segment_json("seg2"))
}

fn dup_options() -> RepeatOptions {
    opts(
        &["n1", "n2"],
        &["wall1"],
        None,
        2,
        false,
        (30.0, 30.0),
        Drop,
    )
}

/* ------------------------------------------------------------------ */
/* Duplicate mode                                                      */
/* ------------------------------------------------------------------ */

mod duplicate_mode {
    use super::*;

    #[test]
    fn reproduces_duplicate_selection_topology_induced_edges_cloned_crossings_dropped() {
        let r = ok(repeat_unit(&cfg(&duplicate_base_json()), &dup_options()));
        let got = &r.config;

        // Mirrors the store's duplicateSelection with canvasSelection
        // [n1, n2, wall1]: members cloned at +30/+30. The store passes
        // idStrategy "firstFree" (the legacy createId naming); on this fixture
        // both strategies mint the same ids, so the default is exercised here.
        assert_eq!(
            (node_by_id(got, "n3").x, node_by_id(got, "n3").y),
            (130.0, 130.0)
        );
        assert_eq!(
            (node_by_id(got, "n4").x, node_by_id(got, "n4").y),
            (230.0, 130.0)
        );
        assert_eq!(
            (solid_by_id(got, "wall2").x, solid_by_id(got, "wall2").y),
            (180.0, 180.0)
        );

        // Induced branch and conductor cloned with remapped endpoints.
        assert_eq!(ends(branch_by_id(got, "p2")), ("n3", "n4"));
        assert_eq!(cends(conductor_by_id(got, "w2")), ("wall2", "n3"));

        // Crossing branches AND the crossing conductor are NOT cloned (the
        // store's drop behaviour), and stay attached to the template members.
        assert_eq!(got.branches.len(), 4);
        assert_eq!(got.conductors.as_ref().unwrap().len(), 3);
        assert_eq!(ends(branch_by_id(got, "seg1")), ("a", "n1"));
        assert_eq!(ends(branch_by_id(got, "seg2")), ("n2", "b"));
        assert_eq!(cends(conductor_by_id(got, "cx")), ("wall1", "amb"));

        // No exit rewiring without a seam; literal copies with link_params false.
        assert_eq!(node_by_id(got, "n3").volume, Some(Param::Value(1e-3)));
        assert_eq!(solid_by_id(got, "wall2").mass, Some(Param::Value(2.0)));
        assert_eq!(comp(got, "p2")["length"], json!(1.0));

        assert_eq!(r.created.nodes, s(&["n3", "n4"]));
        assert_eq!(r.created.solid_nodes, s(&["wall2"]));
        assert_eq!(r.created.branches, s(&["p2"]));
        assert_eq!(r.created.conductors, s(&["w2"]));
        assert_eq!(r.instances, vec![s(&["n3", "n4", "wall2", "p2", "w2"])]);
    }

    #[test]
    fn ignores_share_when_the_seam_is_none() {
        let mut o = dup_options();
        o.crossing_conductors = Share;
        let r = ok(repeat_unit(&cfg(&duplicate_base_json()), &o));
        assert_eq!(r.config.conductors.as_ref().unwrap().len(), 3); // w1, cx + w2: cx not cloned
        assert_eq!(r.created.conductors, s(&["w2"]));
    }

    #[test]
    fn copies_inherit_the_templates_subnetwork_group_membership() {
        // Membership is the member node's own `group` field, so cloning carries
        // it onto every copy — pin that so it holds by DESIGN, not by accident.
        // The group registry itself is untouched (the copies join the EXISTING
        // group), which the unknown-group validation confirms.
        let mut raw = duplicate_base_json();
        raw["groups"] = json!([{ "id": "G1", "label": "Unit", "x": 0, "y": 0 }]);
        for n in raw["nodes"].as_array_mut().unwrap() {
            if n["id"] == "n1" || n["id"] == "n2" {
                n["group"] = json!("G1");
            }
        }
        raw["solidNodes"][0]["group"] = json!("G1");
        let r = ok(repeat_unit(&cfg(&raw), &dup_options()));
        assert_eq!(node_by_id(&r.config, "n3").group.as_deref(), Some("G1"));
        assert_eq!(node_by_id(&r.config, "n4").group.as_deref(), Some("G1"));
        assert_eq!(solid_by_id(&r.config, "wall2").group.as_deref(), Some("G1"));
        let group_errors: Vec<String> = validate_network(&r.config)
            .into_iter()
            .filter(|e| e.contains("group"))
            .collect();
        assert!(group_errors.is_empty());
    }
}

/* ------------------------------------------------------------------ */
/* Rule 1                                                              */
/* ------------------------------------------------------------------ */

mod rule_1_expression_ids_are_retargeted_to_the_instances_own_members {
    use super::*;

    #[test]
    fn rewrites_member_references_leaves_external_ids_and_reg_alone() {
        let mut raw = duplicate_base_json();
        raw["registers"] = json!({ "gain": 2 });
        raw["nodes"][1]["volume"] = json!({
            "expr": "pipe('p1').volume + node('n2').volume + node('b').volume + reg('gain')"
        });
        raw["nodes"][1]["position"] = json!({ "x": { "expr": "node('n2').position.x + 1" } });
        // link_params: true on purpose — Rule 1 must still own { expr } fields.
        let mut o = dup_options();
        o.link_params = true;
        let r = ok(repeat_unit(&cfg(&raw), &o));

        let n3 = njson(&r.config, "n3");
        assert_eq!(
            n3["volume"],
            json!({ "expr": "pipe('p2').volume + node('n4').volume + node('b').volume + reg('gain')" })
        );
        assert_eq!(
            n3["position"],
            json!({ "x": { "expr": "node('n4').position.x + 1" } })
        );
    }

    #[test]
    fn retargets_expressions_on_induced_branches_and_conductors_too() {
        let mut raw = duplicate_base_json();
        raw["branches"][1]["component"]["diameter"] =
            json!({ "expr": "pipe('seg1').diameter * 2" });
        raw["conductors"][0]["type"]["area"] = json!({ "expr": "solid('wall1').mass / 100" });
        let r = ok(repeat_unit(&cfg(&raw), &dup_options()));

        // pipe('seg1') is NOT a member (entry crossing) → left alone.
        assert_eq!(
            comp(&r.config, "p2")["diameter"],
            json!({ "expr": "pipe('seg1').diameter * 2" })
        );
        // solid('wall1') IS a member → retargeted to wall2.
        assert_eq!(
            ctype(&r.config, "w2")["area"],
            json!({ "expr": "solid('wall2').mass / 100" })
        );
    }
}

/* ------------------------------------------------------------------ */
/* Rule 2                                                              */
/* ------------------------------------------------------------------ */

mod rule_2_cloned_literals_bind_to_instance_1 {
    use super::*;

    #[test]
    fn links_allowlisted_literals_skips_exprs_positions_and_non_bindable_fields() {
        let mut raw = duplicate_base_json();
        raw["nodes"][1]["volume"] = json!({ "expr": "pipe('p1').volume" });
        raw["nodes"][1]["position"] = json!({ "x": 7 });
        let mut o = dup_options();
        o.link_params = true;
        let r = ok(repeat_unit(&cfg(&raw), &o));
        let got = &r.config;

        // Plain numbers on BINDABLE fields → linked back to the template.
        assert_eq!(
            njson(got, "n3")["pressure"],
            json!({ "expr": "node('n1').pressure" })
        );
        assert_eq!(
            njson(got, "n3")["temperature"],
            json!({ "expr": "node('n1').temperature" })
        );
        assert_eq!(
            sjson(got, "wall2")["mass"],
            json!({ "expr": "solid('wall1').mass" })
        );
        assert_eq!(
            sjson(got, "wall2")["temperature"],
            json!({ "expr": "solid('wall1').temperature" })
        );
        assert_eq!(
            comp(got, "p2")["length"],
            json!({ "expr": "pipe('p1').length" })
        );
        assert_eq!(
            comp(got, "p2")["diameter"],
            json!({ "expr": "pipe('p1').diameter" })
        );
        let w2 = ctype(got, "w2");
        assert_eq!(w2["area"], json!({ "expr": "conductor('w1').area" }));
        assert_eq!(w2["length"], json!({ "expr": "conductor('w1').length" }));

        // An existing { expr } is Rule 1's job — Rule 2 never rewrites it.
        assert_eq!(
            njson(got, "n3")["volume"],
            json!({ "expr": "pipe('p2').volume" })
        );
        // Conduction k is a SolidPropertySpec: Rule 1 only, never linked.
        assert_eq!(w2["k"], json!(200.0));
        // Canvas x/y and physical position.* are offsets' business — never linked.
        assert!(njson(got, "n3")["x"].is_number());
        assert_eq!(njson(got, "n3")["position"], json!({ "x": 7.0 }));
    }

    #[test]
    fn never_touches_dp_table_points_or_a_pump_curve() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n2", 2.0),
                boundary("b", 3.0, 1e5),
            ],
            vec![
                json!({ "id": "pump1", "from": "a", "to": "n1",
                        "component": { "type": "pump", "curve": [[0, 1e5], [0.1, 0]] } }),
                json!({ "id": "dp1", "from": "n1", "to": "n2",
                        "component": { "type": "dpTable", "points": [[0, 0], [1, 1e5]] } }),
                pipe("seg2", "n2", "b"),
            ],
        );
        let r = ok(repeat_unit(
            &cfg(&raw),
            &opts(
                &["n1", "n2"],
                &[],
                Some("pump1"),
                2,
                true,
                (10.0, 0.0),
                Drop,
            ),
        ));

        // dp1 is induced, pump1 is the seam — both are cloned, both allowlists
        // are EMPTY, so tables/curves stay literal arrays.
        assert_eq!(
            comp(&r.config, "dp2"),
            json!({ "type": "dpTable", "points": [[0.0, 0.0], [1.0, 1e5]] })
        );
        assert_eq!(
            comp(&r.config, "pump2"),
            json!({ "type": "pump", "curve": [[0.0, 1e5], [0.1, 0.0]] })
        );
        // …and the chain is still wired through the new instance.
        assert_eq!(ends(branch_by_id(&r.config, "pump2")), ("n2", "n3"));
        assert_eq!(ends(branch_by_id(&r.config, "dp2")), ("n3", "n4"));
        assert_eq!(branch_by_id(&r.config, "seg2").from, "n4");
    }

    #[test]
    fn link_params_false_produces_literal_copies() {
        let mut raw = duplicate_base_json();
        raw["nodes"][1]["volume"] = json!({ "expr": "pipe('p1').volume" });
        let r = ok(repeat_unit(&cfg(&raw), &dup_options())); // link_params: false
        let got = &r.config;
        assert_eq!(njson(got, "n3")["pressure"], json!(1.5e5));
        assert_eq!(njson(got, "n3")["temperature"], json!(300.0));
        assert_eq!(sjson(got, "wall2")["mass"], json!(2.0));
        assert_eq!(comp(got, "p2")["length"], json!(1.0));
        // Rule 1 still applies with link_params false.
        assert_eq!(
            njson(got, "n3")["volume"],
            json!({ "expr": "pipe('p2').volume" })
        );
    }
}

/* ------------------------------------------------------------------ */
/* Id allocation + labels                                              */
/* ------------------------------------------------------------------ */

mod id_allocation_and_labels {
    use super::*;

    #[test]
    fn falls_back_past_collisions_an_exit_branch_already_named_seg2_still_yields_unique_ids() {
        let r = ok(repeat_unit(
            &one_segment(),
            &opts(&["n1"], &[], Some("seg1"), 2, false, (10.0, 0.0), Drop),
        ));
        let got = &r.config;
        // seg2 is taken (exit branch) → the seam clone skips to seg3.
        let ids: Vec<&str> = got
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .chain(got.branches.iter().map(|b| b.id.as_str()))
            .collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        assert_eq!(ends(branch_by_id(got, "seg3")), ("n1", "n2"));
        assert_eq!(branch_by_id(got, "seg2").from, "n2"); // rewired to the clone
        assert_eq!(branch_by_id(got, "seg2").to, "b");
        assert_validates(got);
    }

    #[test]
    fn derives_underscore_style_ids_for_base_ids_without_a_trailing_integer() {
        let mut raw = doc(
            vec![
                boundary("feed", 0.0, 2e5),
                json!({ "id": "nA", "type": "internal", "x": 1, "y": 0, "volume": 1e-3, "label": "Feed" }),
                boundary("drain", 2.0, 1e5),
            ],
            vec![
                json!({ "id": "inletPipe", "from": "feed", "to": "nA", "component": pipe_component(), "label": "Feed" }),
                pipe("outletPipe", "nA", "drain"),
            ],
        );
        raw["meta"]["name"] = json!("nn");
        let r = ok(repeat_unit(
            &cfg(&raw),
            &opts(&["nA"], &[], Some("inletPipe"), 2, false, (10.0, 0.0), Drop),
        ));
        let seam = branch_by_id(&r.config, "inletPipe_2");
        assert_eq!(ends(seam), ("nA", "nA_2"));
        assert_eq!(branch_by_id(&r.config, "outletPipe").from, "nA_2");
        // Labels: trailing-int bump / append " 2"; None stays None.
        assert_eq!(
            node_by_id(&r.config, "nA_2").label.as_deref(),
            Some("Feed 2")
        );
        assert_eq!(seam.label.as_deref(), Some("Feed 2"));
        assert_eq!(branch_by_id(&r.config, "outletPipe").label, None);
        assert_eq!(node_by_id(&r.config, "drain").label, None);
    }

    #[test]
    fn bumps_a_trailing_integer_in_labels() {
        // Exit branch named segOut so the seam clones take seg2 / seg3.
        let mut raw = one_segment_json("segOut");
        raw["nodes"][1]["label"] = json!("Segment 1");
        raw["branches"][0]["label"] = json!("Segment 1");
        let r = ok(repeat_unit(
            &cfg(&raw),
            &opts(&["n1"], &[], Some("seg1"), 3, false, (10.0, 0.0), Drop),
        ));
        assert_eq!(
            node_by_id(&r.config, "n2").label.as_deref(),
            Some("Segment 2")
        );
        assert_eq!(
            node_by_id(&r.config, "n3").label.as_deref(),
            Some("Segment 3")
        );
        assert_eq!(
            branch_by_id(&r.config, "seg2").label.as_deref(),
            Some("Segment 2")
        );
        assert_eq!(
            branch_by_id(&r.config, "seg3").label.as_deref(),
            Some("Segment 3")
        );
    }
}

/* ------------------------------------------------------------------ */
/* idStrategy: "firstFree"                                             */
/* ------------------------------------------------------------------ */

mod id_strategy_first_free {
    use super::*;

    /// src → j → n12 → 9up → sink with the three internal nodes as the unit
    /// (induced branches p, p12). Chosen to distinguish the strategies: `j`
    /// has no trailing integer, `n12` has one, and `9up` starts with a digit
    /// (the "N" prefix fallback).
    fn first_free_base_json() -> Value {
        doc(
            vec![
                boundary("src", 0.0, 2e5),
                internal("j", 1.0),
                internal("n12", 2.0),
                internal("9up", 3.0),
                boundary("sink", 4.0, 1e5),
            ],
            vec![
                pipe("in", "src", "j"),
                pipe("p", "j", "n12"),
                pipe("p12", "n12", "9up"),
                pipe("out", "9up", "sink"),
            ],
        )
    }

    fn ff_base() -> RepeatOptions {
        opts(
            &["j", "n12", "9up"],
            &[],
            None,
            2,
            false,
            (30.0, 30.0),
            Drop,
        )
    }

    #[test]
    fn mints_the_first_free_id_for_the_letter_prefix() {
        let mut o = ff_base();
        o.id_strategy = Some(IdStrategy::FirstFree);
        let r = ok(repeat_unit(&cfg(&first_free_base_json()), &o));
        // j: no trailing integer → prefix "j" → j1. n12: the trailing integer
        // is DROPPED — prefix "n", first free is n1. 9up starts with a digit →
        // the "N" fallback prefix → N1. Branches take the FIXED "b" prefix the
        // pre-repeat store used (createId("b", …)): p → b1, p12 → b2 — NOT
        // p1/p2.
        assert_eq!(r.created.nodes, s(&["j1", "n1", "N1"]));
        assert_eq!(r.created.branches, s(&["b1", "b2"]));
        assert_eq!(ends(branch_by_id(&r.config, "b1")), ("j1", "n1"));
        assert_eq!(ends(branch_by_id(&r.config, "b2")), ("n1", "N1"));
        // Crossing branches stay attached to the templates.
        assert_eq!(branch_by_id(&r.config, "in").to, "j");
        assert_eq!(branch_by_id(&r.config, "out").from, "9up");
        assert_validates(&r.config);
    }

    #[test]
    fn mints_cloned_edges_with_the_fixed_b_and_c_prefixes_regardless_of_the_source_id() {
        // The merge-base duplicateSelection minted cloned branches via
        // createId("b", allIds) and conductors via createId("c", allIds) — a
        // fixed prefix, never derived from the source id. Duplicating a pair
        // joined by 'myPipe1' therefore mints 'b1', not 'myPipe2'.
        let mut raw = doc(
            vec![
                boundary("src", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n2", 2.0),
                boundary("snk", 3.0, 1e5),
            ],
            vec![
                pipe("feed", "src", "n1"),
                pipe("myPipe1", "n1", "n2"),
                pipe("drain", "n2", "snk"),
            ],
        );
        raw["solidNodes"] = json!([{ "id": "wall1", "type": "solid", "x": 1, "y": 1,
            "temperature": 350, "mass": 2, "cp": 385 }]);
        raw["conductors"] = json!([{ "id": "heatLeak1", "from": "wall1", "to": "n2",
            "type": { "kind": "convection", "h": 100, "area": 0.01 } }]);
        let mut o = opts(
            &["n1", "n2"],
            &["wall1"],
            None,
            2,
            false,
            (30.0, 30.0),
            Drop,
        );
        o.id_strategy = Some(IdStrategy::FirstFree);
        let r = ok(repeat_unit(&cfg(&raw), &o));
        // Nodes keep prefixOf(oldId) (n1 → n3 since n2 is a member, n2 → n4,
        // wall1 → wall2); the induced branch/conductor take the fixed prefixes.
        assert_eq!(r.created.nodes, s(&["n3", "n4"]));
        assert_eq!(r.created.solid_nodes, s(&["wall2"]));
        assert_eq!(r.created.branches, s(&["b1"]));
        assert_eq!(r.created.conductors, s(&["c1"]));
        assert_eq!(ends(branch_by_id(&r.config, "b1")), ("n3", "n4"));
        assert_eq!(cends(conductor_by_id(&r.config, "c1")), ("wall2", "n4"));
        assert!(!r.config.branches.iter().any(|b| b.id == "myPipe2"));
        assert_validates(&r.config);
    }

    #[test]
    fn skips_pre_existing_ids_under_the_n_fallback_prefix() {
        let mut raw = first_free_base_json();
        raw["nodes"]
            .as_array_mut()
            .unwrap()
            .push(internal("N1", 9.0));
        let mut o = ff_base();
        o.id_strategy = Some(IdStrategy::FirstFree);
        let r = ok(repeat_unit(&cfg(&raw), &o));
        assert_eq!(r.created.nodes, s(&["j1", "n1", "N2"]));
    }

    #[test]
    fn allocates_the_next_free_id_per_generated_instance_when_count_exceeds_2() {
        // Two generated instances mint j1/j2, n1/n2, N1/N2 — the same sequence
        // two successive legacy duplicate calls produced.
        let mut o = ff_base();
        o.count = 3;
        o.id_strategy = Some(IdStrategy::FirstFree);
        let r = ok(repeat_unit(&cfg(&first_free_base_json()), &o));
        assert_eq!(r.instances[0][..3], s(&["j1", "n1", "N1"])[..]);
        assert_eq!(r.instances[1][..3], s(&["j2", "n2", "N2"])[..]);
    }

    #[test]
    fn instance_stays_the_default_when_id_strategy_is_omitted() {
        let r = ok(repeat_unit(&cfg(&first_free_base_json()), &ff_base()));
        assert_eq!(r.created.nodes, s(&["j_2", "n13", "9up_2"]));
        assert_eq!(r.created.branches, s(&["p_2", "p13"]));
    }
}

/* ------------------------------------------------------------------ */
/* Labels remap member ids                                             */
/* ------------------------------------------------------------------ */

mod labels_remap_member_ids {
    use super::*;

    /// a → n1 → b with wall1 and conv1 (wall1 → n1) labelled "Conv wall1-n1" —
    /// the shipped cryo-line conductor-label shape. Instance 2 allocates
    /// n2 / wall2 / conv2 and seam seg3 (seg2 is the exit branch).
    fn label_base_json() -> Value {
        let mut d = one_segment_json("seg2");
        d["solidNodes"] = json!([{ "id": "wall1", "type": "solid", "x": 1, "y": 1,
            "temperature": 350, "mass": 2, "cp": 385 }]);
        d["conductors"] = json!([{ "id": "conv1", "from": "wall1", "to": "n1",
            "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 },
            "label": "Conv wall1-n1" }]);
        d
    }

    fn label_options() -> RepeatOptions {
        opts(
            &["n1"],
            &["wall1"],
            Some("seg1"),
            2,
            false,
            (10.0, 0.0),
            Drop,
        )
    }

    #[test]
    fn remaps_every_member_id_in_the_label() {
        let r = ok(repeat_unit(&cfg(&label_base_json()), &label_options()));
        // A trailing-int bump would give the misleading "Conv wall1-n2".
        assert_eq!(
            conductor_by_id(&r.config, "conv2").label.as_deref(),
            Some("Conv wall2-n2")
        );
        assert_eq!(
            conductor_by_id(&r.config, "conv1").label.as_deref(),
            Some("Conv wall1-n1")
        );
    }

    #[test]
    fn protects_longer_look_alike_tokens() {
        let mut raw = label_base_json();
        raw["nodes"][1]["label"] = json!("n10 wall10 n1 wall1");
        let r = ok(repeat_unit(&cfg(&raw), &label_options()));
        // Token boundaries ([A-Za-z0-9_] on either side block a match) keep the
        // n1 inside n10 and the wall1 inside wall10 untouched.
        assert_eq!(
            node_by_id(&r.config, "n2").label.as_deref(),
            Some("n10 wall10 n2 wall2")
        );
    }

    #[test]
    fn matches_longest_ids_first_when_both_n1_and_n10_are_members() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n10", 2.0),
                boundary("b", 3.0, 1e5),
            ],
            vec![
                pipe("seg1", "a", "n1"),
                json!({ "id": "p1", "from": "n1", "to": "n10", "component": pipe_component(),
                        "label": "Link n1-n10" }),
                pipe("seg2", "n10", "b"),
            ],
        );
        let r = ok(repeat_unit(
            &cfg(&raw),
            &opts(
                &["n1", "n10"],
                &[],
                Some("seg1"),
                2,
                false,
                (10.0, 0.0),
                Drop,
            ),
        ));
        // n1→n2 and n10→n11 — never a partial "n2…0" corruption of the n10 token.
        assert_eq!(
            branch_by_id(&r.config, "p2").label.as_deref(),
            Some("Link n2-n11")
        );
        assert_eq!(ends(branch_by_id(&r.config, "p2")), ("n2", "n11"));
    }

    #[test]
    fn falls_back_to_the_trailing_int_bump_when_no_member_id_appears_in_the_label() {
        let mut raw = label_base_json();
        raw["nodes"][1]["label"] = json!("Segment 1");
        raw["branches"][0]["label"] = json!("Segment 1");
        raw["solidNodes"][0]["label"] = json!("Wall 1");
        let r = ok(repeat_unit(&cfg(&raw), &label_options()));
        // None of n1 / wall1 / seg1 / conv1 appear as tokens in these labels.
        assert_eq!(
            node_by_id(&r.config, "n2").label.as_deref(),
            Some("Segment 2")
        );
        assert_eq!(
            branch_by_id(&r.config, "seg3").label.as_deref(),
            Some("Segment 2")
        ); // seam clone
        assert_eq!(
            solid_by_id(&r.config, "wall2").label.as_deref(),
            Some("Wall 2")
        );
    }

    #[test]
    fn keeps_absent_labels_absent() {
        let r = ok(repeat_unit(&cfg(&label_base_json()), &label_options()));
        assert_eq!(node_by_id(&r.config, "n2").label, None);
        assert_eq!(solid_by_id(&r.config, "wall2").label, None);
        assert_eq!(branch_by_id(&r.config, "seg3").label, None);
    }

    /// Edge cases of the hand-written boundary matcher that replaces the
    /// TypeScript regex (adjacent ids, ids at the string edges, ids ending in
    /// a non-word character).
    #[test]
    fn boundary_matcher_edge_cases() {
        let mut raw = label_base_json();
        raw["nodes"][1]["label"] = json!("n1");
        let r = ok(repeat_unit(&cfg(&raw), &label_options()));
        assert_eq!(node_by_id(&r.config, "n2").label.as_deref(), Some("n2"));
        raw["nodes"][1]["label"] = json!("n1,n1 (n1) n1-n1 xn1 n1x n1_ _n1");
        let r = ok(repeat_unit(&cfg(&raw), &label_options()));
        assert_eq!(
            node_by_id(&r.config, "n2").label.as_deref(),
            Some("n2,n2 (n2) n2-n2 xn1 n1x n1_ _n1")
        );
    }
}

/* ------------------------------------------------------------------ */
/* Crossing conductors                                                 */
/* ------------------------------------------------------------------ */

mod crossing_conductors_share {
    use super::*;

    #[test]
    fn clones_crossing_conductors_so_every_instance_ties_to_the_same_external_node() {
        let mut raw = one_segment_json("seg2");
        raw["solidNodes"] = json!([
            { "id": "wall1", "type": "solid", "x": 1, "y": 1, "temperature": 350, "mass": 2, "cp": 385 },
            { "id": "amb", "type": "ambient", "x": 0, "y": 1, "temperature": 290 },
        ]);
        raw["conductors"] = json!([
            { "id": "conv1", "from": "wall1", "to": "n1",
              "type": { "kind": "convection", "area": 0.01,
                        "correlation": { "model": "dittusBoelter", "diameter": 0.05 } } },
            { "id": "cx", "from": "wall1", "to": "amb",
              "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
        ]);
        let r = ok(repeat_unit(
            &cfg(&raw),
            &opts(
                &["n1"],
                &["wall1"],
                Some("seg1"),
                3,
                false,
                (10.0, 0.0),
                Share,
            ),
        ));
        let got = &r.config;

        // N tubes → ONE ambient: each instance's crossing clone keeps the
        // external endpoint; only the member endpoint is remapped.
        assert_eq!(cends(conductor_by_id(got, "cx_2")), ("wall2", "amb"));
        assert_eq!(cends(conductor_by_id(got, "cx_3")), ("wall3", "amb"));
        // The template's own crossing conductor is untouched.
        assert_eq!(cends(conductor_by_id(got, "cx")), ("wall1", "amb"));
        // Induced conductors still clone per instance with both ends remapped.
        assert_eq!(cends(conductor_by_id(got, "conv2")), ("wall2", "n2"));
        assert_eq!(cends(conductor_by_id(got, "conv3")), ("wall3", "n3"));
        assert_eq!(got.conductors.as_ref().unwrap().len(), 6);
    }
}

/* ------------------------------------------------------------------ */
/* Exit-node inference                                                 */
/* ------------------------------------------------------------------ */

mod exit_node_inference {
    use super::*;

    #[test]
    fn a_derives_the_exit_node_from_a_single_exit_crossing() {
        let a = analyze_repeat_unit(&one_segment(), &members(&["n1"], &[])).unwrap();
        assert_eq!(a.seam_branch.as_deref(), Some("seg1"));
        assert_eq!(a.exit_node.as_deref(), Some("n1"));
        assert_eq!(a.exit_error, None);
    }

    #[test]
    fn b_falls_back_to_the_unique_sink_when_there_is_no_exit_crossing() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n2", 2.0),
            ],
            vec![pipe("seg1", "a", "n1"), pipe("p1", "n1", "n2")],
        );
        let config = cfg(&raw);
        let a = analyze_repeat_unit(&config, &members(&["n1", "n2"], &[])).unwrap();
        assert_eq!(a.exit_node.as_deref(), Some("n2"));
        assert_eq!(a.exit_error, None);

        let o = opts(
            &["n1", "n2"],
            &[],
            Some("seg1"),
            3,
            false,
            (10.0, 0.0),
            Drop,
        );
        let r = ok(repeat_unit(&config, &o));
        // The chain still forms: each seam clone leaves from the previous
        // instance's sink (n2), even with nothing to rewire downstream.
        let wiring: Vec<String> = r
            .config
            .branches
            .iter()
            .map(|b| format!("{}:{}->{}", b.id, b.from, b.to))
            .collect();
        assert_eq!(
            wiring,
            [
                "seg1:a->n1",
                "p1:n1->n2",
                "p2:n3->n4",
                "seg2:n2->n3",
                "p3:n5->n6",
                "seg3:n4->n5"
            ]
        );
        expect_all_instances_fed(&r.config, &o, &r.instances);
    }

    #[test]
    fn c_errors_when_the_sink_is_ambiguous() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n2", 2.0),
            ],
            // No induced branch: n1 and n2 are both sinks.
            vec![pipe("seg1", "a", "n1")],
        );
        let config = cfg(&raw);
        let a = analyze_repeat_unit(&config, &members(&["n1", "n2"], &[])).unwrap();
        let msg = "cannot determine the unit's exit node: ambiguous candidates n1, n2";
        assert_eq!(a.exit_node, None);
        assert_eq!(a.exit_error.as_deref(), Some(msg));
        let e = err_of(repeat_unit(
            &config,
            &opts(
                &["n1", "n2"],
                &[],
                Some("seg1"),
                2,
                false,
                (10.0, 0.0),
                Drop,
            ),
        ));
        assert_eq!(e, msg);
    }
}

/* ------------------------------------------------------------------ */
/* Seam validation                                                     */
/* ------------------------------------------------------------------ */

mod seam_validation {
    use super::*;

    #[test]
    fn reports_zero_entry_crossings() {
        let raw = doc(
            vec![internal("n1", 1.0), internal("n2", 2.0)],
            vec![pipe("p1", "n1", "n2")],
        );
        let config = cfg(&raw);
        let a = analyze_repeat_unit(&config, &members(&["n1"], &[])).unwrap();
        assert_eq!(a.seam_branch, None);
        assert_eq!(a.seam_error.as_deref(), Some("no branch enters the unit"));
        // p1 is not an entry crossing (it leaves the unit).
        let e = err_of(repeat_unit(
            &config,
            &opts(&["n1"], &[], Some("p1"), 2, false, (10.0, 0.0), Drop),
        ));
        assert_eq!(
            e,
            "seam branch 'p1' is not a branch entering the unit (entry crossings: none — no branch enters the unit)"
        );
    }

    #[test]
    fn reports_multiple_entry_crossings_and_accepts_an_explicit_seam_among_them() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                json!({ "id": "c", "type": "boundary", "x": 0, "y": 2, "pressure": 2e5, "temperature": 300 }),
                internal("n1", 1.0),
                boundary("b", 3.0, 1e5),
            ],
            vec![
                pipe("seg1", "a", "n1"),
                pipe("segB", "c", "n1"),
                pipe("seg2", "n1", "b"),
            ],
        );
        let config = cfg(&raw);
        let a = analyze_repeat_unit(&config, &members(&["n1"], &[])).unwrap();
        assert_eq!(a.entry_crossings, s(&["seg1", "segB"]));
        assert_eq!(a.seam_branch, None);
        assert_eq!(
            a.seam_error.as_deref(),
            Some("multiple branches enter the unit: seg1, segB — pass seamBranch explicitly")
        );

        let r = ok(repeat_unit(
            &config,
            &opts(&["n1"], &[], Some("segB"), 2, false, (10.0, 0.0), Drop),
        ));
        // Only the seam is chained; the other entry crossing stays on instance 1.
        assert_eq!(ends(branch_by_id(&r.config, "segB_2")), ("n1", "n2"));
        assert_eq!(ends(branch_by_id(&r.config, "seg1")), ("a", "n1"));
        assert_eq!(branch_by_id(&r.config, "seg2").from, "n2");
    }

    #[test]
    fn rejects_an_explicit_seam_branch_that_is_not_an_entry_crossing() {
        let e = err_of(repeat_unit(
            &one_segment(),
            &opts(&["n1"], &[], Some("seg2"), 2, false, (10.0, 0.0), Drop), // the EXIT crossing
        ));
        assert_eq!(
            e,
            "seam branch 'seg2' is not a branch entering the unit (entry crossings: seg1)"
        );
        let e = err_of(repeat_unit(
            &one_segment(),
            &opts(&["n1"], &[], Some("ghost"), 2, false, (10.0, 0.0), Drop),
        ));
        assert!(e.contains("seam branch 'ghost'"), "{e}");
    }
}

/* ------------------------------------------------------------------ */
/* count + member validation                                           */
/* ------------------------------------------------------------------ */

mod count_validation {
    use super::*;

    fn o(count: i64) -> RepeatOptions {
        opts(&["n1"], &[], Some("seg1"), count, false, (0.0, 0.0), Drop)
    }

    /// The TypeScript also rejects 2.5 and NaN; `count` is an integer here.
    #[test]
    fn rejects_0_and_negative_counts() {
        for bad in [0i64, -1] {
            let e = err_of(repeat_unit(&one_segment(), &o(bad)));
            assert_eq!(e, format!("count must be a positive integer (got {bad})"));
        }
    }

    #[test]
    fn count_1_is_a_strict_no_op_and_needs_no_valid_seam() {
        let config = one_segment();
        let mut opt = o(1);
        opt.seam_branch = Some("bogus".into());
        let r = ok(repeat_unit(&config, &opt));
        assert_eq!(r.config, config); // unchanged contents (an independent clone)
        assert_eq!(r.created, Default::default());
        assert!(r.instances.is_empty());
    }

    #[test]
    fn count_1_still_validates_the_member_set() {
        let e = err_of(repeat_unit(
            &one_segment(),
            &opts(&["nope"], &[], Some("seg1"), 1, false, (0.0, 0.0), Drop),
        ));
        assert_eq!(e, "unknown fluid node member id(s): nope");
    }
}

mod member_validation {
    use super::*;

    fn run(nodes: &[&str], solids: &[&str]) -> String {
        err_of(repeat_unit(
            &one_segment(),
            &opts(nodes, solids, Some("seg1"), 2, false, (0.0, 0.0), Drop),
        ))
    }

    #[test]
    fn rejects_an_empty_unit() {
        assert_eq!(run(&[], &[]), "no member ids given — the unit is empty");
    }

    #[test]
    fn rejects_unknown_fluid_and_solid_member_ids() {
        assert_eq!(run(&["nope"], &[]), "unknown fluid node member id(s): nope");
        assert_eq!(
            run(&["n1"], &["nope"]),
            "unknown solid node member id(s): nope"
        );
    }

    #[test]
    fn rejects_duplicate_member_ids() {
        assert_eq!(run(&["n1", "n1"], &[]), "duplicate member id 'n1'");
    }
}

/* ------------------------------------------------------------------ */
/* Multi-node unit                                                     */
/* ------------------------------------------------------------------ */

mod multi_node_unit {
    use super::*;

    #[test]
    fn chains_a_two_node_unit_3x_cloning_the_induced_branch_per_instance() {
        let raw = doc(
            vec![
                boundary("a", 0.0, 2e5),
                json!({ "id": "n1", "type": "internal", "x": 1, "y": 0, "volume": 1e-3,
                        "pressure": 1.5e5, "temperature": 300 }),
                json!({ "id": "n2", "type": "internal", "x": 2, "y": 0, "volume": 1e-3,
                        "pressure": 1.2e5, "temperature": 300 }),
                boundary("b", 3.0, 1e5),
            ],
            vec![
                pipe("seg1", "a", "n1"),
                pipe("p1", "n1", "n2"),
                pipe("seg2", "n2", "b"),
            ],
        );
        let o = opts(
            &["n1", "n2"],
            &[],
            Some("seg1"),
            3,
            false,
            (10.0, 0.0),
            Drop,
        );
        let r = ok(repeat_unit(&cfg(&raw), &o));

        // Member ids n1/n2 collide with each other's bumps, so allocation walks
        // upward: instance 2 → n3/n4, instance 3 → n5/n6; the induced branch
        // p1 is cloned per instance (p2, p3) and the seam clones skip the taken
        // seg2 (seg3, seg4).
        assert_eq!(r.created.nodes, s(&["n3", "n4", "n5", "n6"]));
        assert!(r.created.solid_nodes.is_empty());
        assert_eq!(r.created.branches, s(&["p2", "seg3", "p3", "seg4"]));
        assert!(r.created.conductors.is_empty());
        assert_eq!(
            r.instances,
            vec![
                s(&["n3", "n4", "p2", "seg3"]),
                s(&["n5", "n6", "p3", "seg4"])
            ]
        );

        let wiring: Vec<(String, String, String)> = r
            .config
            .branches
            .iter()
            .map(|b| (b.id.to_string(), b.from.to_string(), b.to.to_string()))
            .collect();
        let want = [
            ("seg1", "a", "n1"),
            ("p1", "n1", "n2"),
            ("seg2", "n6", "b"), // exit crossing rewired to the last instance
            ("p2", "n3", "n4"),
            ("seg3", "n2", "n3"),
            ("p3", "n5", "n6"),
            ("seg4", "n4", "n5"),
        ];
        for (id, from, to) in want {
            let got = wiring.iter().find(|(i, _, _)| i == id).unwrap();
            assert_eq!((got.1.as_str(), got.2.as_str()), (from, to), "{id}");
        }
        assert_eq!(wiring.len(), want.len());
        expect_all_instances_fed(&r.config, &o, &r.instances);
        assert_validates(&r.config);
    }
}

/* ------------------------------------------------------------------ */
/* Solid-only unit                                                     */
/* ------------------------------------------------------------------ */

mod solid_only_unit {
    use super::*;

    fn solid_base() -> NetworkConfig {
        let mut raw = doc(
            vec![boundary("a", 0.0, 2e5), boundary("b", 2.0, 1e5)],
            vec![pipe("seg1", "a", "b")],
        );
        raw["solidNodes"] = json!([
            { "id": "wall1", "type": "solid", "x": 1, "y": 1, "temperature": 350, "mass": 2, "cp": 385 },
            { "id": "wall2", "type": "solid", "x": 1.5, "y": 1, "temperature": 340, "mass": 1, "cp": 385 },
            { "id": "amb", "type": "ambient", "x": 0, "y": 1, "temperature": 290 },
        ]);
        raw["conductors"] = json!([
            { "id": "c1", "from": "wall1", "to": "wall2",
              "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
            { "id": "c2", "from": "wall2", "to": "amb",
              "type": { "kind": "conduction", "k": 200, "area": 0.01, "length": 0.05 } },
        ]);
        cfg(&raw)
    }

    #[test]
    fn has_no_derivable_seam_or_exit_node_analysis_reports_both() {
        let a = analyze_repeat_unit(&solid_base(), &members(&[], &["wall1", "wall2"])).unwrap();
        assert!(a.induced_branches.is_empty());
        assert_eq!(a.induced_conductors, s(&["c1"]));
        assert!(a.entry_crossings.is_empty());
        assert!(a.exit_crossings.is_empty());
        assert_eq!(a.crossing_conductors, s(&["c2"]));
        assert_eq!(a.seam_branch, None);
        assert_eq!(a.seam_error.as_deref(), Some("no branch enters the unit"));
        assert_eq!(a.exit_node, None);
        assert_eq!(
            a.exit_error.as_deref(),
            Some(
                "cannot determine the unit's exit node: no exit crossing and every fluid member has an outgoing internal branch"
            )
        );
    }

    #[test]
    fn repeats_fine_in_duplicate_mode() {
        // crossing "share" is ignored without a seam: crossings drop
        let r = ok(repeat_unit(
            &solid_base(),
            &opts(
                &[],
                &["wall1", "wall2"],
                None,
                3,
                false,
                (30.0, 30.0),
                Share,
            ),
        ));
        let got = &r.config;
        // wall2 the member id collides with wall1's bump, so instance 2 lands
        // on wall3/wall4; c2 the crossing conductor blocks c1's first bump →
        // c3, c4.
        assert!(r.created.nodes.is_empty());
        assert_eq!(
            r.created.solid_nodes,
            s(&["wall3", "wall4", "wall5", "wall6"])
        );
        assert!(r.created.branches.is_empty());
        assert_eq!(r.created.conductors, s(&["c3", "c4"]));
        assert_eq!(got.solid_nodes.as_ref().unwrap().len(), 7);
        assert_eq!(solid_by_id(got, "wall3").x, 31.0);
        assert_eq!(solid_by_id(got, "wall4").x, 31.5);
        // The induced conduction conductor is cloned per instance, remapped.
        assert_eq!(cends(conductor_by_id(got, "c3")), ("wall3", "wall4"));
        assert_eq!(cends(conductor_by_id(got, "c4")), ("wall5", "wall6"));
        // The crossing conductor c2 is NOT cloned (Duplicate drops crossings).
        assert_eq!(got.conductors.as_ref().unwrap().len(), 4);
        assert_validates(got);
    }

    #[test]
    fn cannot_chain_a_solid_only_unit_no_entry_crossing_exists() {
        let e = err_of(repeat_unit(
            &solid_base(),
            &opts(
                &[],
                &["wall1", "wall2"],
                Some("seg1"),
                2,
                false,
                (30.0, 30.0),
                Drop,
            ),
        ));
        assert_eq!(
            e,
            "seam branch 'seg1' is not a branch entering the unit (entry crossings: none — no branch enters the unit)"
        );
    }
}

/* ------------------------------------------------------------------ */
/* Exit crossings leaving from DIFFERENT member nodes                  */
/* ------------------------------------------------------------------ */

mod exit_crossings_from_different_member_nodes {
    use super::*;

    /// src --feed--> n1 --p1--> n2 --out--> sink, plus a SIDE TAP tapb:
    /// n1 → tap leaving from n1. The two exit crossings leave from DIFFERENT
    /// members, so the exit node comes from the unique-sink rule (n2). Only
    /// 'out' may be rewired to the last instance; 'tapb' describes instance
    /// 1's side tap and must stay on n1 — the bug being pinned here migrated
    /// it to the end of the chain.
    fn side_tap_base() -> NetworkConfig {
        cfg(&doc(
            vec![
                boundary("src", 0.0, 2e5),
                internal("n1", 1.0),
                internal("n2", 2.0),
                json!({ "id": "tap", "type": "boundary", "x": 1, "y": 1, "pressure": 1.2e5, "temperature": 300 }),
                boundary("sink", 3.0, 1e5),
            ],
            vec![
                pipe("feed", "src", "n1"),
                pipe("p1", "n1", "n2"),
                pipe("tapb", "n1", "tap"),
                pipe("out", "n2", "sink"),
            ],
        ))
    }

    fn side_tap_options() -> RepeatOptions {
        opts(
            &["n1", "n2"],
            &[],
            Some("feed"),
            3,
            false,
            (10.0, 0.0),
            Drop,
        )
    }

    #[test]
    fn analysis_exit_node_from_the_unique_sink_rule_both_crossings_listed() {
        let a = analyze_repeat_unit(&side_tap_base(), &side_tap_options().members).unwrap();
        assert_eq!(a.seam_branch.as_deref(), Some("feed"));
        assert_eq!(a.exit_crossings, s(&["tapb", "out"]));
        assert_eq!(a.exit_node.as_deref(), Some("n2"));
        assert_eq!(a.exit_error, None);
    }

    #[test]
    fn rewires_only_the_crossing_leaving_from_the_exit_node_the_side_tap_stays_on_instance_1() {
        let o = side_tap_options();
        let r = ok(repeat_unit(&side_tap_base(), &o));
        let got = &r.config;
        // Instances: n1/n2 → n3/n4 → n5/n6 (allocation walks past collisions).
        // The outflow crossing follows the chain to the LAST instance's n2…
        assert_eq!(ends(branch_by_id(got, "out")), ("n6", "sink"));
        // …but the side tap left from n1 — a DIFFERENT member — so it stays
        // attached to instance 1, and it is still the ONLY branch feeding tap.
        assert_eq!(ends(branch_by_id(got, "tapb")), ("n1", "tap"));
        let into_tap: Vec<&str> = got
            .branches
            .iter()
            .filter(|b| b.to == "tap")
            .map(|b| b.id.as_str())
            .collect();
        assert_eq!(into_tap, ["tapb"]);
        // The seam chain itself is intact.
        assert_eq!(ends(branch_by_id(got, "feed_2")), ("n2", "n3"));
        assert_eq!(ends(branch_by_id(got, "feed_3")), ("n4", "n5"));
        expect_all_instances_fed(got, &o, &r.instances);
        assert_validates(got);
    }
}

/* ------------------------------------------------------------------ */
/* Boundary fluid members                                              */
/* ------------------------------------------------------------------ */

mod boundary_fluid_members {
    use super::*;

    /// src --feed--> n1 --out--> sink with the unit {n1, sink}: 'out' is an
    /// INDUCED branch (both endpoints members), 'feed' the entry crossing, and
    /// the unique sink — hence the exit node — is the boundary node itself.
    fn boundary_unit() -> NetworkConfig {
        cfg(&doc(
            vec![
                boundary("src", 0.0, 2e5),
                internal("n1", 1.0),
                boundary("sink", 2.0, 1e5),
            ],
            vec![pipe("feed", "src", "n1"), pipe("out", "n1", "sink")],
        ))
    }

    #[test]
    fn repeat_with_a_seam_rejects_a_unit_containing_a_boundary_node_naming_it() {
        let e = err_of(repeat_unit(
            &boundary_unit(),
            &opts(
                &["n1", "sink"],
                &[],
                Some("feed"),
                2,
                false,
                (10.0, 0.0),
                Drop,
            ),
        ));
        assert!(e.contains("boundary"), "{e}");
        assert!(e.contains("sink"), "{e}");
    }

    #[test]
    fn duplicate_still_copies_the_boundary_node() {
        let r = ok(repeat_unit(
            &boundary_unit(),
            &opts(&["n1", "sink"], &[], None, 2, false, (10.0, 10.0), Drop),
        ));
        // n1 → n2, sink → sink_2 (boundary copies are still fluid nodes), and
        // the induced branch out → out_2 remapped onto the copies; the
        // crossing 'feed' is dropped (Duplicate).
        assert_eq!(r.created.nodes, s(&["n2", "sink_2"]));
        assert!(r.created.solid_nodes.is_empty());
        assert_eq!(r.created.branches, s(&["out_2"]));
        assert!(r.created.conductors.is_empty());
        let copy = node_by_id(&r.config, "sink_2");
        assert_eq!(copy.node_type, NodeKind::Boundary);
        assert_eq!(copy.pressure, Some(Param::Value(1e5)));
        assert_eq!(ends(branch_by_id(&r.config, "out_2")), ("n2", "sink_2"));
        assert_validates(&r.config);
    }
}

/* ------------------------------------------------------------------ */
/* Cross-namespace id collisions                                       */
/* ------------------------------------------------------------------ */

mod cross_namespace_id_collisions {
    use super::*;

    /// a --in1--> x --x--> y --out1--> b: the induced branch 'x' shares its id
    /// with the member fluid node 'x'. Ids are unique only PER KIND, but the
    /// per-instance id map keys by plain id across every accessor, so one
    /// entry would overwrite the other — reject instead.
    fn colliding_base_json() -> Value {
        doc(
            vec![
                boundary("a", 0.0, 2e5),
                internal("x", 1.0),
                internal("y", 2.0),
                boundary("b", 3.0, 1e5),
            ],
            vec![
                pipe("in1", "a", "x"),
                pipe("x", "x", "y"),
                pipe("out1", "y", "b"),
            ],
        )
    }

    #[test]
    fn analyze_repeat_unit_rejects_naming_the_id_and_both_kinds() {
        let e = analyze_repeat_unit(&cfg(&colliding_base_json()), &members(&["x", "y"], &[]))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("'x'") && e.contains("fluid node") && e.contains("branch"),
            "{e}"
        );
    }

    #[test]
    fn repeat_unit_rejects_in_repeat_and_duplicate_modes() {
        let config = cfg(&colliding_base_json());
        let e = err_of(repeat_unit(
            &config,
            &opts(&["x", "y"], &[], Some("in1"), 2, false, (10.0, 0.0), Drop),
        ));
        assert!(e.contains("'x'"), "{e}");
        let e = err_of(repeat_unit(
            &config,
            &opts(&["x", "y"], &[], None, 2, false, (10.0, 0.0), Drop),
        ));
        assert!(e.contains("'x'"), "{e}");
    }

    #[test]
    fn a_seam_branch_id_colliding_with_a_member_node_id_is_rejected_too() {
        // Rename the ENTRY branch to 'x': it joins the id map as the seam
        // clone, so the same overwrite hazard applies even though 'x' the
        // branch is not induced.
        let mut raw = colliding_base_json();
        raw["branches"][0]["id"] = json!("x"); // seam candidate 'x', node 'x' a member
        raw["branches"][1]["id"] = json!("p1"); // induced branch no longer collides
        let e = err_of(repeat_unit(
            &cfg(&raw),
            &opts(&["x", "y"], &[], Some("x"), 2, false, (10.0, 0.0), Drop),
        ));
        assert!(e.contains("seam"), "{e}");
        assert!(e.contains("'x'"), "{e}");
    }
}

/* ------------------------------------------------------------------ */
/* Members unreachable from the seam target                            */
/* ------------------------------------------------------------------ */

mod members_unreachable_from_the_seam_target {
    use super::*;

    /// src --seam--> y, with the induced branch xy: x → y running
    /// UPSTREAM-to-downstream of the seam target and the exit crossing
    /// exit: x → sink leaving from x. The exit-node rule picks x (all exit
    /// crossings leave from it), but x is NOT reachable from the seam's target
    /// y, so instance copies of x would have no inflow at all — orphaned
    /// nodes.
    fn backfed_base() -> NetworkConfig {
        cfg(&doc(
            vec![
                boundary("src", 0.0, 2e5),
                internal("x", 1.0),
                internal("y", 2.0),
                boundary("sink", 3.0, 1e5),
            ],
            vec![
                pipe("seam", "src", "y"),
                pipe("xy", "x", "y"),
                pipe("exit", "x", "sink"),
            ],
        ))
    }

    #[test]
    fn rejects_naming_the_unreachable_member_and_the_seam_target() {
        let e = err_of(repeat_unit(
            &backfed_base(),
            &opts(&["x", "y"], &[], Some("seam"), 2, false, (10.0, 0.0), Drop),
        ));
        assert!(e.contains("'x'") && e.contains("'y'"), "{e}");
        assert!(e.contains("not reachable"), "{e}");
        assert!(e.contains("no inflow"), "{e}");
    }
}
