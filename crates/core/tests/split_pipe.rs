//! `split_pipe_branch` — split one pipe/heatedPipe branch into N series
//! segments of equal length with N−1 new internal nodes, preserving total
//! length (and total elevationChange, and total heatedPipe ua — all
//! EXTENSIVE). A thin wrapper over `repeat_unit`: one mid-node + seam pipe are
//! inserted by hand, then the {mid-node} unit is repeated N−1 times. There is
//! deliberately no second algorithm — these tests pin the wrapper's structural
//! contract and its error surface.
//!
//! The physics-equivalence (headline) cases run `solve_steady` before and after
//! the split.
//!
//! Headline physics (for the pending cases): a single pipe between two
//! pressure boundaries is solved, split into 10 segments, and solved again.
//! ΔP = f·(L/D)·ρ·v|v|/2 + ρ·g·Δz is LINEAR in L and Δz at fixed (f, ρ, v, D);
//! with incompressible water at fixed boundary pressures the series chain
//! enforces one mdot, so the sum of segment drops telescopes to exactly the
//! one-pipe drop. The asserted relative tolerance is 1e-9: equal to the
//! solver's own convergence tolerance, ~7 orders above the observed
//! roundoff-level discrepancy (~1e-16), yet ~9 orders tighter than any genuine
//! per-segment-loss bug would be.

use openflume_core::config::decode_network_config;
use openflume_core::math::DetMath;
use openflume_core::param_bindings::resolve_network_parameters;
use openflume_core::repeat::{RepeatOutput, split_pipe_branch};
use openflume_core::schema::{Branch, Conductor, FluidNode, NetworkConfig};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

const P_IN: f64 = 2e5;
const P_OUT: f64 = 1e5;
const LENGTH: f64 = 1.0;
const DIAMETER: f64 = 0.05;

fn cfg(v: &Value) -> NetworkConfig {
    decode_network_config(v).expect("fixture decodes")
}

fn branch_by_id<'a>(config: &'a NetworkConfig, id: &str) -> &'a Branch {
    config.branches.iter().find(|b| b.id == id).unwrap()
}

fn node_by_id<'a>(config: &'a NetworkConfig, id: &str) -> &'a FluidNode {
    config.nodes.iter().find(|n| n.id == id).unwrap()
}

fn conductor_by_id<'a>(config: &'a NetworkConfig, id: &str) -> &'a Conductor {
    config
        .conductors
        .iter()
        .flatten()
        .find(|c| c.id == id)
        .unwrap()
}

/// Component fields of a branch as a plain JSON record (pipe or heatedPipe).
fn component_fields(config: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(&branch_by_id(config, id).component).unwrap()
}

fn node_json(config: &NetworkConfig, id: &str) -> Value {
    serde_json::to_value(node_by_id(config, id)).unwrap()
}

fn rel_diff(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

fn assert_validates(config: &NetworkConfig) {
    assert_eq!(validate_network(config), Vec::<String>::new());
}

fn pipe_json(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to,
            "component": { "type": "pipe", "length": 1, "diameter": 0.05, "roughness": 1e-5 } })
}

/// The headline fixture: boundary inlet (fixed P, T) → ONE pipe → boundary
/// outlet (fixed P, T), incompressible water.
fn pressure_line_json() -> Value {
    json!({
        "meta": { "name": "line", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1.0 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300 },
            { "id": "outlet", "type": "boundary", "x": 100, "y": 0, "pressure": P_OUT, "temperature": 300 },
        ],
        "branches": [{ "id": "main", "from": "inlet", "to": "outlet",
            "component": { "type": "pipe", "length": LENGTH, "diameter": DIAMETER, "roughness": 1e-5 } }],
    })
}

fn pressure_line() -> NetworkConfig {
    cfg(&pressure_line_json())
}

fn split(config: &NetworkConfig, branch_id: &str, segments: i64) -> RepeatOutput {
    split_pipe_branch(config, branch_id, segments, false)
        .unwrap_or_else(|e| panic!("split_pipe_branch failed: {e}"))
}

/// Justified headline tolerance — see the file header.
const EQUIV_TOL: f64 = 1e-9;

fn solve(config: &NetworkConfig) -> openflume_core::schema::SteadyResult {
    let r = openflume_core::solver::solve_steady(config, Default::default()).unwrap();
    assert!(r.converged);
    r
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(ToString::to_string).collect()
}

/* ------------------------------------------------------------------ */
/* HEADLINE — physics equivalence under 10-way split                   */
/* ------------------------------------------------------------------ */

mod physics_equivalence_one_pipe_vs_ten_segments {
    use super::*;

    /// Structural half of the headline, runnable now: 10 pipes, 9 internal
    /// nodes, the new ids, validation, and total length preserved.
    #[test]
    fn structure_and_total_length_of_the_ten_way_split() {
        let base = pressure_line();
        let out = split(&base, "main", 10);
        let got = &out.config;
        assert_validates(got);
        assert_eq!(
            got.branches
                .iter()
                .filter(|b| b.component.type_name() == "pipe")
                .count(),
            10
        );
        assert_eq!(
            got.nodes
                .iter()
                .filter(|n| n.node_type == openflume_core::schema::NodeKind::Internal)
                .count(),
            9
        );
        let ms: Vec<String> = (1..=9).map(|k| format!("m{k}")).collect();
        let segs: Vec<String> = (1..=9).map(|k| format!("main_seg{k}")).collect();
        assert_eq!(out.created.nodes, ms);
        assert_eq!(out.created.branches, segs);

        // Total length is preserved: the ten resolved segments sum to LENGTH.
        let resolved = resolve_network_parameters(got).unwrap();
        let total: f64 = resolved
            .config
            .branches
            .iter()
            .map(|b| component_len(&serde_json::to_value(&b.component).unwrap()))
            .sum();
        assert!((total - LENGTH).abs() < 1e-12);
    }

    #[test]
    fn mass_flow_and_total_pressure_drop_agree_to_solver_tolerance() {
        let base = pressure_line();
        let unsplit = solve(&base);
        let got = split(&base, "main", 10).config;
        assert_validates(&got);
        let resplit = solve(&got);
        let m0 = unsplit.branches["main"].mdot;
        assert!(rel_diff(resplit.branches["main"].mdot, m0) < EQUIV_TOL);
        for b in &got.branches {
            // Series chain: every segment carries the same mass flow.
            assert!(rel_diff(resplit.branches[&b.id].mdot, m0) < EQUIV_TOL);
        }
        // Σ segment drops telescopes to the one-pipe drop and to P_IN − P_OUT.
        let sum_dp: f64 = got
            .branches
            .iter()
            .map(|b| resplit.branches[&b.id].d_p)
            .sum();
        assert!(rel_diff(sum_dp, unsplit.branches["main"].d_p) < EQUIV_TOL);
        assert!(rel_diff(unsplit.branches["main"].d_p, P_IN - P_OUT) < EQUIV_TOL);
        // The drop divides uniformly: node pressures lie on the linear profile.
        for b in &got.branches {
            assert!(rel_diff(resplit.branches[&b.id].d_p, (P_IN - P_OUT) / 10.0) < EQUIV_TOL);
        }
        for k in 1..=9 {
            let want = P_IN - ((P_IN - P_OUT) / 10.0) * k as f64;
            assert!(rel_diff(resplit.nodes[format!("m{k}").as_str()].pressure, want) < EQUIV_TOL);
        }
    }
}

fn component_len(c: &Value) -> f64 {
    c["length"].as_f64().unwrap()
}

/* ------------------------------------------------------------------ */
/* Structure                                                           */
/* ------------------------------------------------------------------ */

mod structure_and_id_allocation {
    use super::*;

    #[test]
    fn segments_2_minimum_inserts_exactly_one_node_and_one_seam_pipe() {
        let out = split(&pressure_line(), "main", 2);
        let got = &out.config;
        assert_eq!(out.created.nodes, strings(&["m1"]));
        assert!(out.created.solid_nodes.is_empty());
        assert_eq!(out.created.branches, strings(&["main_seg1"]));
        assert!(out.created.conductors.is_empty());
        // count = segments−1 = 1 is repeat_unit's strict no-op: nothing chained.
        assert!(out.instances.is_empty());

        // The seam covers inlet → m1; the ORIGINAL branch keeps its id and
        // becomes the last segment m1 → outlet.
        let seam = branch_by_id(got, "main_seg1");
        assert_eq!((seam.from.as_str(), seam.to.as_str()), ("inlet", "m1"));
        let main = branch_by_id(got, "main");
        assert_eq!((main.from.as_str(), main.to.as_str()), ("m1", "outlet"));
        assert_eq!(component_fields(got, "main")["length"], json!(0.5));
        assert_eq!(component_fields(got, "main_seg1")["length"], json!(0.5));
        assert_validates(got);
    }

    #[test]
    fn skips_taken_ids_an_existing_m1_and_main_seg1_shift_the_new_ids() {
        let mut raw = pressure_line_json();
        raw["nodes"].as_array_mut().unwrap().push(json!(
            { "id": "m1", "type": "internal", "x": 0, "y": 50, "volume": 1e-3,
              "pressure": 1e5, "temperature": 300 }));
        raw["branches"]
            .as_array_mut()
            .unwrap()
            .push(pipe_json("main_seg1", "m1", "outlet"));
        let out = split(&cfg(&raw), "main", 2);
        assert_eq!(out.created.nodes, strings(&["m2"]));
        assert_eq!(out.created.branches, strings(&["main_seg2"]));
        let b = branch_by_id(&out.config, "main_seg2");
        assert_eq!((b.from.as_str(), b.to.as_str()), ("inlet", "m2"));
        assert_validates(&out.config);
    }

    #[test]
    fn splits_a_pipe_whose_length_is_an_expr_and_resolves_correctly() {
        let mut raw = pressure_line_json();
        raw["branches"][0]["component"]["length"] = json!({ "expr": "2 + 1" });
        let out = split(&cfg(&raw), "main", 3);
        for id in ["main", "main_seg1", "main_seg2"] {
            assert_eq!(
                component_fields(&out.config, id)["length"],
                json!({ "expr": "(2 + 1) / 3" })
            );
        }
        let resolved = resolve_network_parameters(&out.config).unwrap();
        for b in &resolved.config.branches {
            let len = component_len(&serde_json::to_value(&b.component).unwrap());
            assert!((len - 1.0).abs() < 0.5e-12, "{len}");
        }
    }

    #[test]
    fn divides_elevation_change_by_segments_the_split_values_sum_to_the_original() {
        let mut raw = pressure_line_json();
        raw["branches"][0]["component"]["elevationChange"] = json!(0.6);
        let out = split(&cfg(&raw), "main", 4);
        let mut sum = 0.0;
        for b in &out.config.branches {
            let dz = component_fields(&out.config, b.id.as_str())["elevationChange"]
                .as_f64()
                .unwrap();
            assert_eq!(dz, 0.6 / 4.0);
            sum += dz;
        }
        assert!((sum - 0.6).abs() < 1e-12);
    }

    #[test]
    fn elevation_split_leaves_the_steady_mass_flow_unchanged() {
        // Elevation drop is linear in Δz too.
        let mut raw = pressure_line_json();
        raw["branches"][0]["component"]["elevationChange"] = json!(0.6);
        let config = cfg(&raw);
        let got = split(&config, "main", 4).config;
        let (unsplit, resplit) = (solve(&config), solve(&got));
        assert!(rel_diff(resplit.branches["main"].mdot, unsplit.branches["main"].mdot) < EQUIV_TOL);
    }
}

/* ------------------------------------------------------------------ */
/* New internal nodes                                                  */
/* ------------------------------------------------------------------ */

mod inserted_internal_nodes {
    use super::*;

    #[test]
    fn bind_each_nodes_volume_to_its_own_upstream_segment_and_inherit_initial_p_t() {
        let out = split(&pressure_line(), "main", 10);
        let got = &out.config;
        for k in 1..=9 {
            let node = node_json(got, &format!("m{k}"));
            // m{k}'s upstream pipe is main_seg{k} (the original 'main' is the
            // LAST segment, downstream of m9 — never an upstream pipe here).
            assert_eq!(
                node["volume"],
                json!({ "expr": format!("pipe('main_seg{k}').volume") })
            );
            // Both endpoints are boundary nodes, so the initial state falls
            // back to the upstream (from) endpoint: the inlet's P and T.
            assert_eq!(node["pressure"], json!(P_IN));
            assert_eq!(node["temperature"], json!(300.0));
        }

        // The volume binding resolves to the segment's geometric volume.
        let resolved = resolve_network_parameters(got).unwrap();
        let want = (LENGTH / 10.0) * (std::f64::consts::PI / 4.0) * DIAMETER.dpowi(2);
        for k in 1..=9 {
            let v = node_by_id(&resolved.config, &format!("m{k}"))
                .volume
                .as_ref()
                .unwrap()
                .value()
                .expect("resolved to a number");
            assert!(rel_diff(v, want) < 1e-12);
        }
    }

    #[test]
    fn prefers_an_internal_endpoint_for_the_initial_state_over_a_boundary_one() {
        let mut raw = pressure_line_json();
        raw["nodes"] = json!([
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300 },
            { "id": "hub", "type": "internal", "x": 50, "y": 0, "volume": 1e-3,
              "pressure": 1.6e5, "temperature": 295 },
            { "id": "outlet", "type": "boundary", "x": 100, "y": 0, "pressure": P_OUT, "temperature": 300 },
        ]);
        raw["branches"] = json!([
            pipe_json("feed", "inlet", "hub"),
            pipe_json("main", "hub", "outlet"),
        ]);
        let out = split(&cfg(&raw), "main", 3);
        for id in ["m1", "m2"] {
            // 'main' runs hub → outlet: the internal hub is the IC source.
            let n = node_json(&out.config, id);
            assert_eq!(n["pressure"], json!(1.6e5));
            assert_eq!(n["temperature"], json!(295.0));
        }
    }

    #[test]
    fn takes_the_composition_of_its_initial_state_from_the_same_endpoint() {
        // A node without massFractions is the first species alone, so a seam
        // node that dropped the map would start as pure N2 between two O2-rich
        // nodes.
        let mut raw = pressure_line_json();
        raw["fluid"] = json!({ "model": "idealGas", "preset": "air" });
        raw["species"] = json!({ "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032] });
        let y = json!({ "N2": 0.2, "O2": 0.8 });
        raw["nodes"] = json!([
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300, "massFractions": y },
            { "id": "hub", "type": "internal", "x": 50, "y": 0, "volume": 1e-3,
              "pressure": 1.6e5, "temperature": 295, "massFractions": y },
            { "id": "outlet", "type": "boundary", "x": 100, "y": 0, "pressure": P_OUT, "temperature": 300, "massFractions": y },
        ]);
        raw["branches"] = json!([
            pipe_json("feed", "inlet", "hub"),
            pipe_json("main", "hub", "outlet"),
        ]);
        let out = split(&cfg(&raw), "main", 3);
        assert_validates(&out.config);
        for id in ["m1", "m2"] {
            assert_eq!(node_json(&out.config, id)["massFractions"], y, "{id}");
        }
    }
}

/* ------------------------------------------------------------------ */
/* heatedPipe                                                          */
/* ------------------------------------------------------------------ */

mod heated_pipe_support {
    use super::*;

    fn hp_line(ua: Value, elevation: Option<f64>) -> NetworkConfig {
        let mut raw = pressure_line_json();
        let mut component = json!({ "type": "heatedPipe", "length": 2, "diameter": 0.05,
            "roughness": 1e-5, "ua": ua, "wallTemperature": 350 });
        if let Some(e) = elevation {
            component["elevationChange"] = json!(e);
        }
        raw["branches"] =
            json!([{ "id": "hp", "from": "inlet", "to": "outlet", "component": component }]);
        cfg(&raw)
    }

    #[test]
    fn divides_the_extensive_fields_but_copies_intensive_ones_verbatim() {
        let out = split(&hp_line(json!(25), Some(0.8)), "hp", 4);
        let got = &out.config;
        assert_eq!(got.branches.len(), 4);
        for b in &got.branches {
            let c = component_fields(got, b.id.as_str());
            assert_eq!(c["type"], "heatedPipe");
            assert_eq!(c["length"], json!(0.5));
            assert_eq!(c["elevationChange"], json!(0.2));
            // ua is EXTENSIVE (U·A ∝ π·D·L): it divides like length so the
            // split preserves the model's total wall heat leak.
            // wallTemperature, diameter and roughness are intensive.
            assert_eq!(c["ua"], json!(6.25));
            assert_eq!(c["wallTemperature"], json!(350.0));
            assert_eq!(c["diameter"], json!(0.05));
            assert_eq!(c["roughness"], json!(1e-5));
        }
        // The inserted nodes bind volume through the heatedPipe accessor.
        assert_eq!(
            node_json(got, "m1")["volume"],
            json!({ "expr": "heatedPipe('hp_seg1').volume" })
        );
        assert_validates(got);
    }

    #[test]
    fn conserves_total_ua_across_the_split_for_numeric_and_expr_ua_alike() {
        let out = split(&hp_line(json!(25), None), "hp", 4);
        let sum: f64 = out
            .config
            .branches
            .iter()
            .map(|b| {
                component_fields(&out.config, b.id.as_str())["ua"]
                    .as_f64()
                    .unwrap()
            })
            .sum();
        assert!((sum - 25.0).abs() < 1e-12);

        // {expr} ua becomes "(<orig>) / N" per segment and resolves to the
        // same conserved total.
        let out = split(&hp_line(json!({ "expr": "20 + 5" }), None), "hp", 4);
        for b in &out.config.branches {
            assert_eq!(
                component_fields(&out.config, b.id.as_str())["ua"],
                json!({ "expr": "(20 + 5) / 4" })
            );
        }
        let resolved = resolve_network_parameters(&out.config).unwrap();
        let resolved_sum: f64 = resolved
            .config
            .branches
            .iter()
            .map(|b| {
                serde_json::to_value(&b.component).unwrap()["ua"]
                    .as_f64()
                    .unwrap()
            })
            .sum();
        assert!((resolved_sum - 25.0).abs() < 1e-12);
    }

    #[test]
    fn solves_to_the_same_outlet_temperature_before_and_after_a_4_way_split() {
        // ε-NTU per segment telescopes exactly.
        let mut raw = pressure_line_json();
        raw["nodes"] = json!([
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300 },
            { "id": "hub", "type": "internal", "x": 50, "y": 0, "volume": 1e-3, "pressure": 1.5e5, "temperature": 300 },
            { "id": "outlet", "type": "boundary", "x": 100, "y": 0, "pressure": P_OUT, "temperature": 300 },
        ]);
        raw["branches"] = json!([
            { "id": "hp", "from": "inlet", "to": "hub", "component": { "type": "heatedPipe", "length": 2,
                "diameter": 0.05, "roughness": 1e-5, "ua": 1e5, "wallTemperature": 350 } },
            pipe_json("tail", "hub", "outlet"),
        ]);
        let config = cfg(&raw);
        let unsplit = solve(&config);
        let got = split(&config, "hp", 4).config;
        assert_validates(&got);
        let resplit = solve(&got);
        assert!(rel_diff(resplit.branches["hp"].mdot, unsplit.branches["hp"].mdot) < EQUIV_TOL);
        let (before, after) = (
            unsplit.nodes["hub"].temperature,
            resplit.nodes["hub"].temperature,
        );
        assert!(before > 310.0 && before < 350.0, "{before}");
        assert!(rel_diff(after, before) < EQUIV_TOL);
    }
}

/* ------------------------------------------------------------------ */
/* link_params                                                         */
/* ------------------------------------------------------------------ */

mod link_params {
    use super::*;

    #[test]
    fn defaults_to_false_literal_segment_copies() {
        let out = split(&pressure_line(), "main", 3);
        for b in &out.config.branches {
            let c = component_fields(&out.config, b.id.as_str());
            for field in ["length", "diameter", "roughness"] {
                assert!(c[field].is_number(), "{} {field}", b.id);
            }
        }
    }

    #[test]
    fn true_binds_all_non_first_segments_the_original_included_back_to_segment_1() {
        let config = pressure_line();
        let linked = split_pipe_branch(&config, "main", 4, true).unwrap();

        // Segment 1 (main_seg1) holds the ONLY literal. The repeat_unit clones
        // main_seg2/main_seg3 bind every BINDABLE pipe field to segment 1
        // (repeat Rule 2), and so does the original 'main' — the LAST segment
        // is never cloned, so split_pipe_branch links it explicitly.
        assert_eq!(
            component_fields(&linked.config, "main_seg1")["length"],
            json!(0.25)
        );
        for id in ["main_seg2", "main_seg3", "main"] {
            let c = component_fields(&linked.config, id);
            assert_eq!(c["length"], json!({ "expr": "pipe('main_seg1').length" }));
            assert_eq!(
                c["diameter"],
                json!({ "expr": "pipe('main_seg1').diameter" })
            );
            assert_eq!(
                c["roughness"],
                json!({ "expr": "pipe('main_seg1').roughness" })
            );
        }
        // Node Rule-2 linking rides along: m2/m3 take their initial P/T from m1.
        assert_eq!(
            node_json(&linked.config, "m2")["pressure"],
            json!({ "expr": "node('m1').pressure" })
        );
        // …but volume stays a Rule-1 binding to the node's OWN upstream pipe.
        assert_eq!(
            node_json(&linked.config, "m2")["volume"],
            json!({ "expr": "pipe('main_seg2').volume" })
        );

        // Linked and literal outputs resolve to identical physics.
        let literals = split(&config, "main", 4);
        let r_linked = resolve_network_parameters(&linked.config).unwrap();
        let r_literal = resolve_network_parameters(&literals.config).unwrap();
        let params_of = |c: &NetworkConfig| -> Vec<Value> {
            c.branches
                .iter()
                .map(|b| {
                    let v = serde_json::to_value(&b.component).unwrap();
                    json!([v["length"], v["diameter"], v["roughness"]])
                })
                .collect()
        };
        assert_eq!(params_of(&r_linked.config), params_of(&r_literal.config));
    }

    #[test]
    fn editing_segment_1_length_after_a_split_scales_the_resolved_total_by_exactly_the_segment_count()
     {
        // The panel hint promises "editing the first segment then updates them
        // all". With the last segment linked too, doubling segment 1
        // (0.25 → 0.5) doubles the resolved total to exactly 4 × 0.5 = 2; the
        // old asymmetry would have left 'main' behind at 0.25 (total 1.75).
        let linked = split_pipe_branch(&pressure_line(), "main", 4, true).unwrap();
        let mut config = linked.config;
        let seg1 = config
            .branches
            .iter_mut()
            .find(|b| b.id == "main_seg1")
            .unwrap();
        if let openflume_core::schema::BranchComponent::Pipe { length, .. } = &mut seg1.component {
            *length = openflume_core::schema::Param::Value(0.5);
        }
        let resolved = resolve_network_parameters(&config).unwrap();
        let per_segment: Vec<f64> = resolved
            .config
            .branches
            .iter()
            .map(|b| component_len(&serde_json::to_value(&b.component).unwrap()))
            .collect();
        assert_eq!(per_segment.len(), 4);
        for length in &per_segment {
            assert_eq!(*length, 0.5);
        }
        // Exactly N × the edited segment length.
        assert_eq!(per_segment.iter().sum::<f64>(), 2.0 * LENGTH);
    }
}

/* ------------------------------------------------------------------ */
/* Error surface                                                       */
/* ------------------------------------------------------------------ */

mod validation_errors {
    use super::*;

    /// The TypeScript also rejects 2.5 and NaN; `segments` is an integer here
    /// (the dialog's `parseSplitCount` owns non-integers).
    #[test]
    fn rejects_segments_1_0_and_negative() {
        for bad in [1i64, 0, -2] {
            let e = split_pipe_branch(&pressure_line(), "main", bad, false).unwrap_err();
            assert_eq!(
                e.to_string(),
                format!("segments must be an integer ≥ 2 (got {bad})")
            );
        }
    }

    #[test]
    fn rejects_an_unknown_branch_id() {
        let e = split_pipe_branch(&pressure_line(), "ghost", 2, false).unwrap_err();
        assert_eq!(e.to_string(), "unknown branch 'ghost'");
    }

    #[test]
    fn rejects_branches_that_are_not_pipe_or_heated_pipe() {
        let mut raw = pressure_line_json();
        raw["branches"] = json!([{ "id": "o1", "from": "inlet", "to": "outlet",
            "component": { "type": "orifice", "area": 1e-3, "cd": 0.6 } }]);
        let e = split_pipe_branch(&cfg(&raw), "o1", 2, false).unwrap_err();
        assert_eq!(
            e.to_string(),
            "only pipe and heatedPipe branches can be split ('o1' is a 'orifice')"
        );
        raw["branches"] = json!([{ "id": "v1", "from": "inlet", "to": "outlet",
            "component": { "type": "valve", "area": 1e-3, "cd": 0.6, "position": 1 } }]);
        let e = split_pipe_branch(&cfg(&raw), "v1", 2, false).unwrap_err();
        assert_eq!(
            e.to_string(),
            "only pipe and heatedPipe branches can be split ('v1' is a 'valve')"
        );
    }

    #[test]
    fn rejects_dangling_endpoints() {
        let mut raw = pressure_line_json();
        raw["branches"][0]["to"] = json!("nowhere");
        let e = split_pipe_branch(&cfg(&raw), "main", 2, false).unwrap_err();
        assert_eq!(e.to_string(), "branch 'main' has dangling endpoint(s)");
    }
}

/* ------------------------------------------------------------------ */
/* Purity                                                              */
/* ------------------------------------------------------------------ */

mod purity {
    use super::*;

    #[test]
    fn never_mutates_the_input_config_and_returns_an_independent_clone() {
        let config = pressure_line();
        let snapshot = config.clone();
        let out = split(&config, "main", 5);
        assert_eq!(config, snapshot);
        assert_ne!(out.config, config);
    }
}

/* ------------------------------------------------------------------ */
/* validate_network on the split output                                */
/* ------------------------------------------------------------------ */

mod validate_network_on_split_output {
    use super::*;

    #[test]
    fn steady_model_validates_with_zero_errors() {
        let out = split(&pressure_line(), "main", 4);
        assert_validates(&out.config);
    }

    #[test]
    fn transient_model_validates_with_zero_errors_the_volume_binding_is_why() {
        // Transient requires every internal node to carry a POSITIVE volume
        // plus initial pressure and temperature. The inserted nodes get all
        // three: volume bound to their upstream pipe's geometric volume, P/T
        // inherited from the (internal) upstream endpoint.
        let mut raw = pressure_line_json();
        raw["settings"] = json!({ "mode": "transient", "dt": 0.01, "endTime": 1,
            "tolerance": 1e-9, "maxIterations": 200 });
        raw["nodes"] = json!([
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300 },
            { "id": "hub", "type": "internal", "x": 50, "y": 0, "volume": 1e-3,
              "pressure": 1.6e5, "temperature": 295 },
            { "id": "outlet", "type": "boundary", "x": 100, "y": 0, "pressure": P_OUT, "temperature": 300 },
        ]);
        raw["branches"] = json!([
            pipe_json("feed", "inlet", "hub"),
            pipe_json("main", "hub", "outlet"),
        ]);
        let out = split(&cfg(&raw), "main", 4);
        assert_eq!(out.created.nodes, strings(&["m1", "m2", "m3"]));
        for k in 1..=3 {
            let node = node_json(&out.config, &format!("m{k}"));
            assert_eq!(
                node["volume"],
                json!({ "expr": format!("pipe('main_seg{k}').volume") })
            );
            assert_eq!(node["pressure"], json!(1.6e5));
            assert_eq!(node["temperature"], json!(295.0));
        }
        assert_validates(&out.config);

        // And the bound volumes resolve to positive numbers (segment volume).
        let resolved = resolve_network_parameters(&out.config).unwrap();
        for k in 1..=3 {
            let v = node_by_id(&resolved.config, &format!("m{k}"))
                .volume
                .as_ref()
                .unwrap()
                .value()
                .expect("a number");
            assert!(v > 0.0);
        }
    }
}

/* ------------------------------------------------------------------ */
/* Downstream attachments stay on the ORIGINAL node                    */
/* ------------------------------------------------------------------ */

mod downstream_node_attachments {
    use super::*;

    #[test]
    fn leaves_a_conductor_and_a_second_outgoing_branch_on_the_original_downstream_node() {
        let mut raw = pressure_line_json();
        raw["nodes"] = json!([
            { "id": "inlet", "type": "boundary", "x": 0, "y": 0, "pressure": P_IN, "temperature": 300 },
            { "id": "J", "type": "internal", "x": 100, "y": 0, "volume": 1e-3,
              "pressure": 1.5e5, "temperature": 300 },
            { "id": "outlet", "type": "boundary", "x": 200, "y": 0, "pressure": P_OUT, "temperature": 300 },
        ]);
        raw["branches"] = json!([
            pipe_json("main", "inlet", "J"),
            pipe_json("other", "J", "outlet"),
        ]);
        raw["solidNodes"] = json!([{ "id": "wall1", "type": "solid", "x": 100, "y": 50,
            "temperature": 350, "mass": 2, "cp": 385 }]);
        raw["conductors"] = json!([{ "id": "c1", "from": "wall1", "to": "J",
            "type": { "kind": "convection", "area": 0.01, "h": 100 } }]);
        let out = split(&cfg(&raw), "main", 3);
        let got = &out.config;

        // The split inserts m1/m2 between inlet and J; the original branch is
        // the last segment m2 → J. J's OTHER attachments are untouched.
        let main = branch_by_id(got, "main");
        assert_eq!((main.from.as_str(), main.to.as_str()), ("m2", "J"));
        assert_eq!(branch_by_id(got, "other").from, "J");
        assert_eq!(conductor_by_id(got, "c1").to, "J");
        // …and none of the new nodes picked up a stray attachment.
        for b in &got.branches {
            if b.id == "main" || b.id.as_str().starts_with("main_seg") {
                continue;
            }
            assert!(b.from != "m1" && b.from != "m2");
            assert!(b.to != "m1" && b.to != "m2");
        }
        assert_validates(got);
    }
}
