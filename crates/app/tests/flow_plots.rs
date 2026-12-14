//! Ports of `flowPath.test.ts`, `plotSeries.test.ts` and `resultPlots.test.ts`.
mod common;

use common::decode;
use openflume_app::state::channels::*;
use openflume_app::state::flow_path::*;
use openflume_app::state::plot_series::*;
use openflume_app::state::result_plots::*;
use openflume_app::state::solve::SolveOutput;
use openflume_core::graph::StationAxisKind;
use openflume_core::schema::NetworkConfig;
use serde_json::{Value, json};

// ── fixtures ────────────────────────────────────────────────────────────

fn node(id: &str, ty: &str) -> Value {
    json!({ "id": id, "type": ty, "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 })
}
fn pipe(id: &str, from: &str, to: &str, length: f64) -> Value {
    json!({ "id": id, "from": from, "to": to,
            "component": { "type": "pipe", "length": length, "diameter": 0.02, "roughness": 1e-5 } })
}
fn orifice(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } })
}
fn cfg(nodes: Vec<Value>, branches: Vec<Value>) -> NetworkConfig {
    decode(json!({
        "meta": { "name": "fixture", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes, "branches": branches
    }))
}
/// Minimal steady result carrying only the flows and pressures a test needs.
fn steady(mdot: &[(&str, f64)], pressure: &[(&str, f64)], extra: &[(&str, Value)]) -> SolveOutput {
    let nodes: serde_json::Map<String, Value> = pressure
        .iter()
        .map(|(id, p)| {
            (
                id.to_string(),
                json!({ "pressure": p, "temperature": 300, "density": 1000 }),
            )
        })
        .collect();
    let branches: serde_json::Map<String, Value> = mdot
        .iter()
        .map(|(id, m)| {
            let mut b = json!({ "mdot": m, "velocity": 1, "dP": 1000, "reynolds": 9000 });
            if let Some((_, e)) = extra.iter().find(|(k, _)| k == id) {
                for (k, v) in e.as_object().unwrap() {
                    b[k] = v.clone();
                }
            }
            (id.to_string(), b)
        })
        .collect();
    SolveOutput::Steady(Box::new(
        serde_json::from_value(
            json!({ "converged": true, "iterations": 3, "residual": 1e-10,
            "nodes": nodes, "branches": branches }),
        )
        .unwrap(),
    ))
}
fn paths(c: &NetworkConfig, r: &SolveOutput) -> Vec<FlowPath> {
    list_flow_paths(Some(c), Some(r), None, None)
}
fn labels(p: &[FlowPath]) -> Vec<&str> {
    p.iter().map(|p| p.label.as_str()).collect()
}
fn chain() -> NetworkConfig {
    cfg(
        vec![
            node("in", "boundary"),
            node("m", "internal"),
            node("out", "boundary"),
        ],
        vec![pipe("b1", "in", "m", 2.0), pipe("b2", "m", "out", 3.0)],
    )
}
fn tee() -> NetworkConfig {
    cfg(
        vec![
            node("in", "boundary"),
            node("j", "internal"),
            node("out1", "boundary"),
            node("out2", "boundary"),
        ],
        vec![
            pipe("b1", "in", "j", 1.0),
            pipe("b2", "j", "out1", 1.0),
            pipe("b3", "j", "out2", 1.0),
        ],
    )
}
fn ids(p: &FlowPath) -> Vec<&str> {
    p.stations.iter().map(|s| s.node_id.as_str()).collect()
}

// ── flowPath ────────────────────────────────────────────────────────────

#[test]
fn walks_a_chain_inlet_to_outlet_on_positive_flow() {
    let p = paths(&chain(), &steady(&[("b1", 0.5), ("b2", 0.5)], &[], &[]));
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].kind, FlowPathKind::Through);
    assert_eq!(ids(&p[0]), ["in", "m", "out"]);
    assert_eq!(p[0].label, "in → out");
}

#[test]
fn walks_the_same_chain_the_other_way_on_negative_flow() {
    let p = paths(&chain(), &steady(&[("b1", -0.5), ("b2", -0.5)], &[], &[]));
    assert_eq!(p.len(), 1);
    assert_eq!(ids(&p[0]), ["out", "m", "in"]);
    assert!(p[0].segments.iter().all(|s| s.reversed));
    assert_eq!(
        p[0].segments.iter().map(|s| s.mdot).collect::<Vec<_>>(),
        [0.5, 0.5]
    );
}

#[test]
fn no_flow_means_no_paths_and_garbage_never_panics() {
    assert!(paths(&chain(), &steady(&[("b1", 0.0), ("b2", 0.0)], &[], &[])).is_empty());
    assert!(list_flow_paths(Some(&chain()), None, None, None).is_empty());
    assert!(list_flow_paths(None, None, None, None).is_empty());
    let empty = cfg(vec![], vec![]);
    assert!(paths(&empty, &steady(&[], &[], &[])).is_empty());
}

#[test]
fn stations_accumulate_pipe_length() {
    let p = &paths(&chain(), &steady(&[("b1", 1.0), ("b2", 1.0)], &[], &[]))[0];
    assert_eq!(p.axis, StationAxisKind::Length);
    assert_eq!(
        p.stations.iter().map(|s| s.station).collect::<Vec<_>>(),
        [0.0, 2.0, 5.0]
    );
    assert_eq!(p.total, 5.0);
    assert_eq!(
        p.stations.iter().map(|s| s.boundary).collect::<Vec<_>>(),
        [true, false, true]
    );
}

#[test]
fn falls_back_to_station_index_when_a_component_has_no_length() {
    let mixed = cfg(
        vec![
            node("in", "boundary"),
            node("m", "internal"),
            node("out", "boundary"),
        ],
        vec![pipe("b1", "in", "m", 2.0), orifice("b2", "m", "out")],
    );
    let p = &paths(&mixed, &steady(&[("b1", 1.0), ("b2", 1.0)], &[], &[]))[0];
    assert_eq!(p.axis, StationAxisKind::Ordinal);
    assert_eq!(
        p.stations.iter().map(|s| s.station).collect::<Vec<_>>(),
        [0.0, 1.0, 2.0]
    );
}

#[test]
fn a_tee_offers_one_path_per_outlet_biggest_flow_first() {
    let r = steady(&[("b1", 1.0), ("b2", 0.4), ("b3", 0.6)], &[], &[]);
    let p = paths(&tee(), &r);
    assert_eq!(labels(&p), ["in → out2", "in → out1"]);
    assert_eq!(ids(&p[0]), ["in", "j", "out2"]);
    assert_eq!(
        list_flow_paths(Some(&tee()), Some(&r), None, Some(1)).len(),
        1
    );
}

#[test]
fn does_not_walk_into_a_leg_that_flows_back_toward_the_junction() {
    let p = paths(
        &tee(),
        &steady(&[("b1", 1.0), ("b2", 1.6), ("b3", -0.6)], &[], &[]),
    );
    let mut l = labels(&p);
    l.sort();
    assert_eq!(l, ["in → out1", "out2 → out1"]);
}

#[test]
fn finds_the_closed_circuit_of_a_loop_with_one_boundary() {
    let loop_ = cfg(
        vec![
            node("cc", "boundary"),
            node("a", "internal"),
            node("b", "internal"),
            node("c", "internal"),
        ],
        vec![
            pipe("b1", "cc", "a", 1.0),
            pipe("b2", "a", "b", 1.0),
            pipe("b3", "b", "c", 1.0),
            pipe("b4", "c", "cc", 1.0),
        ],
    );
    let p = paths(
        &loop_,
        &steady(
            &[("b1", 1.0), ("b2", 1.0), ("b3", 1.0), ("b4", 1.0)],
            &[],
            &[],
        ),
    );
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].kind, FlowPathKind::Circuit);
    assert_eq!(p[0].label, "Loop from cc");
    let i = ids(&p[0]);
    assert_eq!(i[0], i[i.len() - 1]);
}

#[test]
fn starts_from_a_draining_internal_node_when_no_boundary_supplies_flow() {
    let blowdown = cfg(
        vec![node("tank", "internal"), node("ambient", "boundary")],
        vec![orifice("o", "tank", "ambient")],
    );
    let p = paths(&blowdown, &steady(&[("o", 0.8)], &[], &[]));
    assert_eq!(labels(&p), ["tank → ambient"]);
    assert_eq!(p[0].kind, FlowPathKind::Through);
}

#[test]
fn keeps_two_uncoupled_chains_as_separate_paths() {
    let pair = cfg(
        vec![
            node("hIn", "boundary"),
            node("hOut", "boundary"),
            node("cIn", "boundary"),
            node("cOut", "boundary"),
        ],
        vec![
            pipe("h1", "hIn", "hOut", 1.0),
            pipe("c1", "cOut", "cIn", 1.0),
        ],
    );
    let p = paths(&pair, &steady(&[("h1", 2.0), ("c1", 1.0)], &[], &[]));
    assert_eq!(labels(&p), ["hIn → hOut", "cOut → cIn"]);
}

#[test]
fn default_and_resolve_flow_path() {
    let p = paths(
        &tee(),
        &steady(&[("b1", 1.0), ("b2", 0.4), ("b3", 0.6)], &[], &[]),
    );
    assert_eq!(default_flow_path(&p).unwrap().label, "in → out2");
    assert_eq!(
        resolve_flow_path(&p, Some(&p[1].id)).unwrap().label,
        p[1].label
    );
    assert_eq!(
        resolve_flow_path(&p, Some("through:stale")).unwrap().label,
        "in → out2"
    );
    assert!(resolve_flow_path(&[], Some("anything")).is_none());
}

#[test]
fn samples_node_fields_as_a_line_and_branch_fields_as_stairs() {
    let r = steady(
        &[("b1", 0.5), ("b2", 0.5)],
        &[("in", 3e5), ("m", 2e5), ("out", 1e5)],
        &[
            ("b1", json!({ "mdot": 0.5 })),
            ("b2", json!({ "mdot": 0.5 })),
        ],
    );
    let p = &paths(&chain(), &r)[0];
    let s = sample_path_field(Some(p), Some(&r), ChannelField::Pressure, None).unwrap();
    assert_eq!((s.entity, s.step), (ChannelEntity::Node, false));
    assert_eq!(s.values, [Some(3e5), Some(2e5), Some(1e5)]);
    assert_eq!(s.ids, ["in", "m", "out"]);
    let s = sample_path_field(Some(p), Some(&r), ChannelField::Mdot, None).unwrap();
    assert_eq!((s.entity, s.step), (ChannelEntity::Branch, true));
    assert_eq!(s.values, [Some(0.5), Some(0.5), Some(0.5)]);
    assert_eq!(s.ids, ["b1", "b2", "b2"]);
    let partial = steady(
        &[("b1", 0.5), ("b2", 0.5)],
        &[("in", 3e5), ("out", 1e5)],
        &[],
    );
    let s = sample_path_field(Some(p), Some(&partial), ChannelField::Pressure, None).unwrap();
    assert_eq!(s.values, [Some(3e5), None, Some(1e5)]);
    assert!(sample_path_field(Some(p), Some(&r), ChannelField::HeatRate, None).is_none());
    assert!(sample_path_field(None, Some(&r), ChannelField::Pressure, None).is_none());
}

#[test]
fn breakdown_reports_each_components_loss_in_path_order() {
    let c = cfg(
        vec![
            node("in", "boundary"),
            node("m", "internal"),
            node("out", "boundary"),
        ],
        vec![pipe("b1", "in", "m", 1.0), pipe("b2", "m", "out", 1.0)],
    );
    let r = steady(
        &[("b1", 1.0), ("b2", 1.0)],
        &[],
        &[("b1", json!({ "dP": 3000 })), ("b2", json!({ "dP": 1000 }))],
    );
    let p = &paths(&c, &r)[0];
    let b = path_breakdown(Some(p), Some(&r), ChannelField::DP, None).unwrap();
    assert_eq!(
        b.rows
            .iter()
            .map(|r| r.branch_id.as_str())
            .collect::<Vec<_>>(),
        ["b1", "b2"]
    );
    assert_eq!(b.total, 4000.0);
    assert_eq!(
        b.rows.iter().map(|r| r.share).collect::<Vec<_>>(),
        [0.75, 0.25]
    );
}

#[test]
fn breakdown_flips_the_sign_against_the_declared_sense_and_is_none_without_data() {
    let c = cfg(
        vec![node("in", "boundary"), node("out", "boundary")],
        vec![pipe("b1", "in", "out", 1.0)],
    );
    let r = steady(&[("b1", -1.0)], &[], &[("b1", json!({ "dP": -2000 }))]);
    let p = &paths(&c, &r)[0];
    assert_eq!(
        path_breakdown(Some(p), Some(&r), ChannelField::DP, None)
            .unwrap()
            .total,
        2000.0
    );
    let r2 = steady(&[("b1", 1.0)], &[], &[]);
    let p2 = &paths(&c, &r2)[0];
    assert!(path_breakdown(Some(p2), Some(&r2), ChannelField::Mach, None).is_none());
    assert!(path_breakdown(None, Some(&r2), ChannelField::DP, None).is_none());
}

mod shipped {
    use super::*;
    use openflume_app::state::examples::example_by_slug;
    use openflume_app::state::solver_runner::SolverRunner;

    fn solve(slug: &str) -> (NetworkConfig, SolveOutput) {
        let c = example_by_slug(slug).unwrap().load().unwrap();
        let mut runner = SolverRunner::inline();
        runner.submit(c.clone(), c.settings.mode).unwrap();
        for ev in runner.poll() {
            if let openflume_app::state::solver_runner::RunEvent::Done(out) = ev.event {
                return (c, out);
            }
        }
        panic!("solve of {slug} did not finish")
    }

    #[test]
    fn three_pipe_junction_has_one_path_per_outlet_and_falling_pressure() {
        let (c, r) = solve("three-pipe-junction");
        let p = paths(&c, &r);
        assert_eq!(p.len(), 2);
        for path in &p {
            assert_eq!(path.stations[0].node_id, "in");
            assert_eq!(path.stations.len(), 3);
            assert_eq!(path.axis, StationAxisKind::Length);
            let s = sample_path_field(Some(path), Some(&r), ChannelField::Pressure, None).unwrap();
            let v: Vec<f64> = s.values.iter().map(|v| v.unwrap()).collect();
            assert!(v[0] > v[1] && v[1] > v[2], "{v:?}");
        }
    }

    #[test]
    fn orifice_hand_calc_profiles_across_a_length_less_component() {
        let (c, r) = solve("sanity-orifice-hand-calc");
        let p = paths(&c, &r);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].segments[0].component, "orifice");
        assert_eq!(p[0].axis, StationAxisKind::Length);
        assert!((p[0].total - 0.1).abs() < 1e-12);
    }

    #[test]
    fn counterflow_exchanger_profiles_as_separate_hot_and_cold_runs() {
        let (c, r) = solve("water-water-counterflow-heat-exchanger");
        let p = paths(&c, &r);
        assert!(p.len() >= 2);
        for path in &p {
            let sides: std::collections::HashSet<bool> = path
                .stations
                .iter()
                .map(|s| s.node_id.starts_with('h'))
                .collect();
            assert_eq!(sides.len(), 1);
        }
    }

    #[test]
    fn water_distribution_network_survives_its_return_loop() {
        let (c, r) = solve("water-distribution-network");
        let p = paths(&c, &r);
        assert!(!p.is_empty());
        for path in &p {
            let n = path.stations.len();
            let uniq: std::collections::HashSet<&str> =
                path.stations.iter().map(|s| s.node_id.as_str()).collect();
            assert!(uniq.len() >= n - 1);
            assert_eq!(path.segments.len(), n - 1);
        }
    }

    #[test]
    fn conjugate_heated_pipe_breakdown_partitions_the_total_magnitude() {
        let (c, r) = solve("heated-pipe-with-radiating-wall-conjugate-ht");
        let path = paths(&c, &r).remove(0);
        let b = path_breakdown(Some(&path), Some(&r), ChannelField::DP, None).unwrap();
        assert_eq!(b.rows.len(), path.segments.len());
        let sum: f64 = b.rows.iter().map(|r| r.share).sum();
        assert!((sum - 1.0).abs() < 1e-10);
    }
}

// ── plotSeries ──────────────────────────────────────────────────────────

fn plot_cfg() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "plot fixture", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "position": { "x": 0 }, "pressure": 3e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "x": 1, "y": 0, "position": { "x": 2 }, "pressure": 2e5, "temperature": 300 },
            { "id": "out", "type": "boundary", "x": 2, "y": 0, "position": { "x": 5 }, "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "mid", "component": { "type": "pipe", "length": 2, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "b2", "from": "mid", "to": "out", "component": { "type": "pipe", "length": 3, "diameter": 0.02, "roughness": 1e-5 } }
        ]
    }))
}
fn plot_steady() -> SolveOutput {
    SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 3, "residual": 1e-10,
            "nodes": {
                "in": { "pressure": 3e5, "temperature": 300, "density": 1000 },
                "mid": { "pressure": 2e5, "temperature": 310, "density": 1000 },
                "out": { "pressure": 1e5, "temperature": 320, "density": 1000 }
            },
            "branches": {
                "b1": { "mdot": 0.5, "velocity": 1, "dP": 1e5, "reynolds": 9000 },
                "b2": { "mdot": 0.5, "velocity": 1, "dP": 1e5, "reynolds": 9000 }
            }
        }))
        .unwrap(),
    ))
}
fn plot_transient() -> SolveOutput {
    SolveOutput::Transient(Box::new(serde_json::from_value(json!({
        "converged": true, "times": [0, 1, 2],
        "nodes": {
            "in": { "pressure": [3e5, 2.9e5, 2.8e5], "temperature": [300, 300, 300], "density": [1000, 1000, 1000] },
            "mid": { "pressure": [2e5, 1.9e5, 1.8e5], "temperature": [300, 300, 300], "density": [1000, 1000, 1000] },
            "out": { "pressure": [1e5, 1e5, 1e5], "temperature": [300, 300, 300], "density": [1000, 1000, 1000] }
        },
        "branches": { "b1": { "mdot": [0.5, 0.4, 0.3] }, "b2": { "mdot": [0.5, 0.4, 0.3] } }
    })).unwrap()))
}
fn pick<'a>(
    list: &'a [ChannelDescriptor],
    field: ChannelField,
    only: Option<&[&str]>,
) -> Vec<&'a ChannelDescriptor> {
    list.iter()
        .filter(|c| {
            c.channel.field == field && only.is_none_or(|o| o.contains(&c.channel.id.as_str()))
        })
        .collect()
}
fn build(
    channels: &[&ChannelDescriptor],
    axis: PlotXAxis,
    cfg: &NetworkConfig,
    result: Option<&SolveOutput>,
    path: Option<&FlowPath>,
) -> PlotData {
    build_plot_data(&BuildPlotDataArgs {
        channels,
        x_axis: axis,
        config: cfg,
        result,
        path,
        time_index: None,
    })
}

#[test]
fn time_axis_gives_each_channel_its_own_series() {
    let (c, t) = (plot_cfg(), plot_transient());
    let inv = list_channels(&c, Some(&t));
    let ch = pick(&inv, ChannelField::Pressure, None);
    let d = build(&ch, PlotXAxis::Time, &c, Some(&t), None);
    assert_eq!(d.x, [0.0, 1.0, 2.0]);
    assert_eq!(d.x_label, "Time");
    assert_eq!(d.axes.len(), 1);
    assert_eq!(d.axes[0].series.len(), 3);
    assert_eq!(d.axes[0].series[0].values, [3e5, 2.9e5, 2.8e5]);
    assert!(!d.ordinal);
}

#[test]
fn time_axis_splits_quantities_and_reports_unplottable_channels() {
    let (c, t) = (plot_cfg(), plot_transient());
    let inv = list_channels(&c, Some(&t));
    let mut ch = pick(&inv, ChannelField::Pressure, Some(&["in"]));
    ch.extend(pick(&inv, ChannelField::Temperature, Some(&["in"])));
    let d = build(&ch, PlotXAxis::Time, &c, Some(&t), None);
    assert_eq!(d.axes.len(), 2);
    // a steady-mode channel against a transient result resolves to nothing
    let s_inv = list_channels(&c, Some(&plot_steady()));
    let steady_ch = pick(&s_inv, ChannelField::Pressure, Some(&["in"]));
    let d = build(&steady_ch, PlotXAxis::Time, &c, Some(&plot_steady()), None);
    assert!(d.axes.is_empty());
    assert_eq!(d.skipped.len(), 1);
}

#[test]
fn station_axis_collapses_one_field_into_one_line() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let path = paths(&c, &s).remove(0);
    let ch = pick(&inv, ChannelField::Pressure, None);
    let d = build(&ch, PlotXAxis::Station, &c, Some(&s), Some(&path));
    assert_eq!(d.x, [0.0, 2.0, 5.0]);
    assert_eq!(d.axes.len(), 1);
    assert_eq!(d.axes[0].series.len(), 1);
    assert_eq!(d.axes[0].series[0].values, [3e5, 2e5, 1e5]);
    assert_eq!(d.x_label, "Distance along path");
    assert_eq!(d.x_quantity, QuantityKindAlias::Length);
}

use openflume_app::state::units::QuantityKind as QuantityKindAlias;

#[test]
fn station_axis_keeps_two_fields_on_two_axes_and_draws_components_as_stairs() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let path = paths(&c, &s).remove(0);
    let mut ch = pick(&inv, ChannelField::Pressure, None);
    ch.extend(pick(&inv, ChannelField::Temperature, None));
    let d = build(&ch, PlotXAxis::Station, &c, Some(&s), Some(&path));
    assert_eq!(d.axes.len(), 2);
    let mdot = pick(&inv, ChannelField::Mdot, None);
    let d = build(&mdot, PlotXAxis::Station, &c, Some(&s), Some(&path));
    assert!(d.axes[0].series[0].step);
    // each branch sits at its upstream station
    assert_eq!(d.x, [0.0, 2.0]);
}

#[test]
fn station_axis_skips_channels_off_the_path_and_is_empty_without_a_path() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let ch = pick(&inv, ChannelField::Pressure, None);
    let d = build(&ch, PlotXAxis::Station, &c, Some(&s), None);
    assert!(d.x.is_empty() && d.axes.is_empty());
    assert_eq!(d.skipped.len(), 3);
}

#[test]
fn position_axis_places_nodes_and_branch_midpoints_and_skips_unpositioned() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let ch = pick(&inv, ChannelField::Pressure, None);
    let d = build(&ch, PlotXAxis::PositionX, &c, Some(&s), None);
    assert_eq!(d.x, [0.0, 2.0, 5.0]);
    let mdot = pick(&inv, ChannelField::Mdot, None);
    let d = build(&mdot, PlotXAxis::PositionX, &c, Some(&s), None);
    assert_eq!(d.x, [1.0, 3.5]);
    // no y positions anywhere: everything is skipped, nothing placed at zero
    let d = build(&ch, PlotXAxis::PositionY, &c, Some(&s), None);
    assert!(d.x.is_empty());
    assert_eq!(d.skipped.len(), 3);
}

#[test]
fn index_axis_orders_by_model_order_and_says_it_is_an_index() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let ch = pick(&inv, ChannelField::Pressure, None);
    let d = build(&ch, PlotXAxis::Index, &c, Some(&s), None);
    assert_eq!(d.x, [0.0, 1.0, 2.0]);
    assert!(d.ordinal);
    assert_eq!(d.x_label, "Element order");
    assert_eq!(d.x_quantity, QuantityKindAlias::Dimensionless);
}

#[test]
fn empty_for_no_channels_or_no_result() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let ch = pick(&inv, ChannelField::Pressure, None);
    assert!(
        build(&[], PlotXAxis::Index, &c, Some(&s), None)
            .axes
            .is_empty()
    );
    assert!(build(&ch, PlotXAxis::Index, &c, None, None).axes.is_empty());
}

#[test]
fn resample_onto_cases() {
    let nan = f64::NAN;
    let same = resample_onto(&[0.0, 1.0, 2.0], &[0.0, 1.0, 2.0], &[5.0, 6.0, 7.0], false);
    assert_eq!(same, [5.0, 6.0, 7.0]);
    assert_eq!(
        resample_onto(&[0.0, 0.5, 1.0], &[0.0, 1.0], &[0.0, 10.0], false),
        [0.0, 5.0, 10.0]
    );
    assert_eq!(
        resample_onto(&[0.0, 0.5, 1.0], &[0.0, 1.0], &[0.0, 10.0], true),
        [0.0, 0.0, 10.0]
    );
    let beyond = resample_onto(&[-1.0, 0.0, 3.0, 4.0], &[0.0, 3.0], &[1.0, 2.0], false);
    assert!(beyond[0].is_nan() && beyond[3].is_nan());
    assert_eq!(beyond[1], 1.0);
    assert_eq!(beyond[2], 2.0);
    assert!(
        resample_onto(&[0.0, 1.0], &[], &[], false)
            .iter()
            .all(|v| v.is_nan())
    );
    // a gap in the source is not invented
    let gap = resample_onto(&[0.0, 0.5, 1.0], &[0.0, 1.0], &[nan, 10.0], false);
    assert!(gap[0].is_nan() && gap[1].is_nan());
    // a repeated x (zero-width span) does not divide by zero
    let rep = resample_onto(&[1.0], &[0.0, 1.0, 1.0, 2.0], &[0.0, 5.0, 6.0, 7.0], false);
    assert!(rep[0].is_finite());
}

// ── resultPlots ─────────────────────────────────────────────────────────

fn plot() -> ResultPlot {
    new_plot("p1".into(), ResultMode::Steady)
}

#[test]
fn x_axes_by_mode() {
    let steady_axes: Vec<_> = x_axes_for(ResultMode::Steady)
        .iter()
        .map(|a| a.id)
        .collect();
    assert!(!steady_axes.contains(&PlotXAxis::Time));
    assert_eq!(x_axes_for(ResultMode::Transient)[0].id, PlotXAxis::Time);
    assert!(is_spatial_axis(PlotXAxis::Station) && !is_spatial_axis(PlotXAxis::Time));
    assert!(
        is_x_axis_available(PlotXAxis::Index, ResultMode::Steady)
            && is_x_axis_available(PlotXAxis::Index, ResultMode::Transient)
    );
}

#[test]
fn new_plots_start_empty_on_the_natural_axis_with_distinct_ids() {
    let p = plot();
    assert!(p.channels.is_empty() && p.compare_run_ids.is_empty());
    assert_eq!(p.name, "New plot");
    assert_eq!(p.x_axis, PlotXAxis::Station);
    assert_eq!(
        new_plot("t".into(), ResultMode::Transient).x_axis,
        PlotXAxis::Time
    );
    let mut ids = PlotIds::new();
    assert_ne!(ids.next_id(), ids.next_id());
}

#[test]
fn derive_plot_name_cases() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let press = pick(&inv, ChannelField::Pressure, None);
    assert_eq!(
        derive_plot_name(PlotXAxis::Station, &press),
        "Pressure vs station along path"
    );
    let mut mixed = press.clone();
    mixed.extend(pick(&inv, ChannelField::Temperature, None));
    assert_eq!(
        derive_plot_name(PlotXAxis::Time, &mixed),
        "6 channels vs time"
    );
    assert_eq!(derive_plot_name(PlotXAxis::Time, &[]), "New plot");
}

#[test]
fn channel_editing() {
    let p = plot();
    let a = toggle_plot_channel(&toggle_plot_channel(&p, "a"), "b");
    assert_eq!(a.channels, ["a", "b"]);
    assert_eq!(toggle_plot_channel(&a, "a").channels, ["b"]);
    let added = add_plot_channels(&a, &["b".into(), "c".into(), "a".into(), "d".into()]);
    assert_eq!(added.channels, ["a", "b", "c", "d"]);
    assert_eq!(add_plot_channels(&a, &["a".into()]), a);
    assert_eq!(
        set_plot_channels(&a, &["x".into(), "y".into(), "x".into()]).channels,
        ["x", "y"]
    );
    assert!(p.channels.is_empty()); // inputs untouched
}

#[test]
fn plot_channels_resolve_in_plot_order_and_drop_missing_keys() {
    let (c, s) = (plot_cfg(), plot_steady());
    let inv = list_channels(&c, Some(&s));
    let key = |id: &str| {
        channel_key(&ChannelId::new(
            ChannelEntity::Node,
            id,
            ChannelField::Pressure,
        ))
    };
    let p = set_plot_channels(
        &plot(),
        &[key("out"), key("in"), "ch1.gone".into(), key("ghost")],
    );
    let got: Vec<&str> = plot_channels(&p, &inv)
        .iter()
        .map(|c| c.channel.id.as_str())
        .collect();
    assert_eq!(got, ["out", "in"]);
}

#[test]
fn coerce_axis() {
    let t = ResultPlot {
        x_axis: PlotXAxis::Time,
        ..plot()
    };
    assert_eq!(coerce_plot_axis(&t, ResultMode::Transient), t);
    assert_eq!(
        coerce_plot_axis(&t, ResultMode::Steady).x_axis,
        PlotXAxis::Station
    );
    let ok = ResultPlot {
        x_axis: PlotXAxis::Index,
        ..plot()
    };
    assert_eq!(coerce_plot_axis(&ok, ResultMode::Steady), ok);
}

#[test]
fn comparing_runs_on_one_plot() {
    let p = plot();
    assert!(p.compare_run_ids.is_empty());
    let a = toggle_compare_run(&toggle_compare_run(&p, "r1"), "r2");
    assert_eq!(a.compare_run_ids, ["r1", "r2"]);
    assert_eq!(toggle_compare_run(&a, "r1").compare_run_ids, ["r2"]);
    assert_eq!(toggle_compare_run(&a, "r3").name, a.name);
    // a plot stored before the field existed deserialises with no overlays
    let old: ResultPlot = serde_json::from_value(json!({
        "id": "x", "name": "old", "xAxis": "time", "channels": [], "pathId": null
    }))
    .unwrap();
    assert!(old.compare_run_ids.is_empty());
    const { assert!(PLOT_COMPARE_CAP == 4 && PLOT_CHANNEL_CAP == 40) };
}
