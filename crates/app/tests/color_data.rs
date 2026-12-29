//! Canvas coloring: resolution, ramps, legend math, overrides, snapshot.
mod common;

use common::decode;
use openflume_app::state::channels::*;
use openflume_app::state::color_data::*;
use openflume_app::state::colormap::ColorMap;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::units::QuantityKind;
use openflume_core::schema::NetworkConfig;
use serde_json::json;

fn base_config() -> NetworkConfig {
    decode(json!({
        "meta": { "name": "color", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "n1", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300, "label": "n1" },
            { "id": "n2", "type": "boundary", "x": 100, "y": 0, "pressure": 100000, "temperature": 350, "label": "n2" }
        ],
        "branches": [ { "id": "b1", "from": "n1", "to": "n2", "label": "b1",
            "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } } ],
        "solidNodes": [ { "id": "s1", "type": "solid", "x": 50, "y": 50, "temperature": 400, "mass": 1, "cp": 500, "label": "s1" } ],
        "conductors": [ { "id": "c1", "from": "s1", "to": "n1", "label": "c1",
            "type": { "kind": "convection", "h": 100, "area": 0.01 } } ]
    }))
}
fn steady() -> SolveOutput {
    SolveOutput::Steady(Box::new(
        serde_json::from_value(json!({
            "converged": true, "iterations": 10, "residual": 1e-8,
            "nodes": {
                "n1": { "pressure": 190000, "temperature": 310, "density": 1000 },
                "n2": { "pressure": 110000, "temperature": 320, "density": 1000 }
            },
            "branches": { "b1": { "mdot": 0.5, "velocity": 1.5, "dP": 10000, "reynolds": 10000 } },
            "solidNodes": { "s1": { "temperature": 390 } },
            "conductors": { "c1": { "heatRate": 5000 } }
        }))
        .unwrap(),
    ))
}
fn transient() -> SolveOutput {
    SolveOutput::Transient(Box::new(serde_json::from_value(json!({
        "converged": true, "times": [0, 1, 2],
        "nodes": {
            "n1": { "pressure": [200000, 195000, 190000], "temperature": [300, 305, 310], "density": [1000, 1000, 1000], "quality": [] },
            "n2": { "pressure": [100000, 105000, 110000], "temperature": [350, 345, 320], "density": [1000, 1000, 1000], "quality": [] }
        },
        "branches": { "b1": { "mdot": [0.1, 0.3, 0.5] } },
        "solidNodes": { "s1": { "temperature": [400, 395, 390] } },
        "conductors": { "c1": { "heatRate": [1000, 3000, 5000] } }
    })).unwrap()))
}

#[allow(clippy::too_many_arguments)]
fn resolve(
    cfg: &NetworkConfig,
    result: Option<&SolveOutput>,
    live: Option<&SolveOutput>,
    running: bool,
    by: Option<ChannelField>,
    time_index: Option<usize>,
    stale: bool,
    over: Option<(f64, f64)>,
) -> ColorData {
    resolve_color_data(&ColorInputs {
        config: cfg,
        result,
        live_result: live,
        running,
        color_by: by.map(Into::into),
        time_index,
        result_stale: stale,
        domain_override: over,
    })
}
const P: Option<ChannelField> = Some(ChannelField::Pressure);
const T: Option<ChannelField> = Some(ChannelField::Temperature);

#[test]
fn editing_mode_returns_initial_conditions() {
    let c = resolve(&base_config(), None, None, false, P, None, false, None);
    assert_eq!(c.node_values["n1"], 200000.0);
    assert_eq!(c.node_values["n2"], 100000.0);
    assert!(!c.branch_values.contains_key("b1") && !c.solid_values.contains_key("s1"));
    assert_eq!(c.domain, (100000.0, 200000.0));
    assert_eq!(c.data_mode, DataMode::Initial);
    let t = resolve(&base_config(), None, None, false, T, None, false, None);
    assert_eq!(t.node_values["n1"], 300.0);
    assert_eq!(t.solid_values["s1"], 400.0); // solid nodes paint under temperature
    assert_eq!(t.domain, (300.0, 400.0));
}

#[test]
fn editing_density_for_incompressible_water_and_named_fluids() {
    let d = resolve(
        &base_config(),
        None,
        None,
        false,
        Some(ChannelField::Density),
        None,
        false,
        None,
    );
    assert_eq!(d.node_values["n1"], 1000.0);
    let mut v = serde_json::to_value(base_config()).unwrap();
    v["fluids"] = json!({ "gas": { "model": "idealGas", "preset": "air" } });
    v["nodes"][1]["fluid"] = json!("gas");
    let cfg = decode(v);
    let d = resolve(
        &cfg,
        None,
        None,
        false,
        Some(ChannelField::Density),
        None,
        false,
        None,
    );
    assert_eq!(d.node_values["n1"], 1000.0);
    assert!((d.node_values["n2"] - 100000.0 / (287.0 * 350.0)).abs() < 1e-12);
}

#[test]
fn editing_mode_mutes_branches_and_missing_quality() {
    let m = resolve(
        &base_config(),
        None,
        None,
        false,
        Some(ChannelField::Mdot),
        None,
        false,
        None,
    );
    assert!(m.branch_values.is_empty() && !m.has_data);
    assert_eq!(m.data_mode, DataMode::None);
    let mut v = serde_json::to_value(base_config()).unwrap();
    v["nodes"][0]["quality"] = json!(0.3);
    let cfg = decode(v);
    let q = resolve(
        &cfg,
        None,
        None,
        false,
        Some(ChannelField::Quality),
        None,
        false,
        None,
    );
    assert_eq!(q.node_values["n1"], 0.3);
    assert!(!q.node_values.contains_key("n2"));
    assert_eq!(q.domain, (0.0, 1.0));
    let none = resolve(
        &base_config(),
        None,
        None,
        false,
        Some(ChannelField::Quality),
        None,
        false,
        None,
    );
    assert!(!none.has_data);
}

#[test]
fn steady_mode_returns_result_values_and_mutes_the_rest() {
    let s = steady();
    let c = resolve(&base_config(), Some(&s), None, false, P, None, false, None);
    assert_eq!(c.node_values["n1"], 190000.0);
    assert_eq!(c.data_mode, DataMode::Results);
    let m = resolve(
        &base_config(),
        Some(&s),
        None,
        false,
        Some(ChannelField::Mdot),
        None,
        false,
        None,
    );
    assert_eq!(m.branch_values["b1"], 0.5);
    assert!(m.node_values.is_empty() && m.solid_values.is_empty());
    assert!(m.signed);
    let q = resolve(
        &base_config(),
        Some(&s),
        None,
        false,
        Some(ChannelField::Quality),
        None,
        false,
        None,
    );
    assert!(!q.has_data);
}

#[test]
fn transient_values_follow_the_time_index_and_default_to_the_last_sample() {
    let t = transient();
    let at = |i| resolve(&base_config(), Some(&t), None, false, P, i, false, None);
    assert_eq!(at(Some(0)).node_values["n1"], 200000.0);
    assert_eq!(at(Some(1)).node_values["n1"], 195000.0);
    assert_eq!(at(None).node_values["n1"], 190000.0);
    // an empty quality series is muted
    let q = resolve(
        &base_config(),
        Some(&t),
        None,
        false,
        Some(ChannelField::Quality),
        Some(1),
        false,
        None,
    );
    assert!(!q.has_data);
}

#[test]
fn live_coloring_during_a_run_uses_the_live_trajectory() {
    let live = transient();
    let c = resolve(
        &base_config(),
        None,
        Some(&live),
        true,
        P,
        None,
        false,
        None,
    );
    assert_eq!(c.data_mode, DataMode::Results);
    assert_eq!(c.node_values["n1"], 190000.0);
    // not running and no result: editing values
    let e = resolve(
        &base_config(),
        None,
        Some(&live),
        false,
        P,
        None,
        false,
        None,
    );
    assert_eq!(e.data_mode, DataMode::Initial);
}

#[test]
fn domain_guards_and_stale_fallback() {
    let mut v = serde_json::to_value(base_config()).unwrap();
    v["nodes"][1]["pressure"] = json!(200000);
    let same = decode(v);
    let c = resolve(&same, None, None, false, P, None, false, None);
    assert_eq!(c.domain, (199999.0, 200001.0));
    // stale results fall back to editing values
    let stale = resolve(
        &base_config(),
        Some(&steady()),
        None,
        false,
        P,
        None,
        true,
        None,
    );
    assert_eq!(stale.data_mode, DataMode::Initial);
    assert_eq!(stale.node_values["n1"], 200000.0);
    let none = resolve(
        &base_config(),
        Some(&steady()),
        None,
        false,
        None,
        None,
        false,
        None,
    );
    assert!(none.node_values.is_empty() && !none.has_data && none.data_mode == DataMode::None);
}

#[test]
fn quality_domain_keeps_zero_to_one_and_expands_when_exceeded() {
    let mut v = serde_json::to_value(base_config()).unwrap();
    v["nodes"][0]["quality"] = json!(0.4);
    v["nodes"][1]["quality"] = json!(0.4);
    let cfg = decode(v);
    assert_eq!(
        resolve(
            &cfg,
            None,
            None,
            false,
            Some(ChannelField::Quality),
            None,
            false,
            None
        )
        .domain,
        (0.0, 1.0)
    );
    let mut v = serde_json::to_value(&cfg).unwrap();
    v["nodes"][0]["quality"] = json!(1.5);
    let cfg2 = decode(v);
    assert_eq!(
        resolve(
            &cfg2,
            None,
            None,
            false,
            Some(ChannelField::Quality),
            None,
            false,
            None
        )
        .domain,
        (0.0, 1.5)
    );
}

#[test]
fn domain_overrides_replace_the_domain_but_not_the_natural_extent() {
    let cfg = base_config();
    let auto = resolve(&cfg, None, None, false, P, None, false, None);
    assert!(!auto.domain_is_override && auto.domain == auto.natural_domain);
    let o = resolve(
        &cfg,
        None,
        None,
        false,
        P,
        None,
        false,
        Some((120000.0, 150000.0)),
    );
    assert!(o.domain_is_override);
    assert_eq!(o.domain, (120000.0, 150000.0));
    assert_eq!(o.natural_domain, (100000.0, 200000.0));
    assert!(o.has_data);
    for bad in [(5.0, 5.0), (9.0, 1.0)] {
        let r = resolve(&cfg, None, None, false, P, None, false, Some(bad));
        assert!(!r.domain_is_override);
        assert_eq!(r.domain, (100000.0, 200000.0));
    }
    // identical across data modes
    let t = transient();
    let r = resolve(
        &cfg,
        Some(&t),
        None,
        false,
        P,
        Some(0),
        false,
        Some((120000.0, 150000.0)),
    );
    assert_eq!(r.domain, (120000.0, 150000.0));
}

#[test]
fn metadata_label_unit_and_sign() {
    let m = resolve(
        &base_config(),
        Some(&steady()),
        None,
        false,
        Some(ChannelField::Mdot),
        None,
        false,
        None,
    );
    assert_eq!(
        (m.label.as_str(), m.unit_kind, m.signed),
        ("Mass flow", QuantityKind::MassFlow, true)
    );
    let p = resolve(
        &base_config(),
        Some(&steady()),
        None,
        false,
        P,
        None,
        false,
        None,
    );
    assert!(!p.signed);
    assert_eq!(p.unit_kind, QuantityKind::Pressure);
    let q = resolve(
        &base_config(),
        None,
        None,
        false,
        Some(ChannelField::Quality),
        None,
        false,
        None,
    );
    assert_eq!(q.unit_kind, QuantityKind::Dimensionless);
    assert!(!q.signed);
}

// ── ramps and legend math ───────────────────────────────────────────────

// The ramps are the design system's per-quantity color maps
// (`state::colormap`), so the assertions name the map's samples.
const MAG: Ramp = Ramp::new(ColorMap::Magnitude, false);
const MAG_SIGNED: Ramp = Ramp::new(ColorMap::Magnitude, true);
const TEMP: Ramp = Ramp::new(ColorMap::Temperature, false);

#[test]
fn unsigned_ramp_samples_the_quantity_map_over_min_max() {
    assert_eq!(
        color_for_value(Some(0.0), (0.0, 10.0), MAG),
        ColorMap::Magnitude.sample(0.0)
    );
    assert_eq!(
        color_for_value(Some(10.0), (0.0, 10.0), MAG),
        ColorMap::Magnitude.sample(1.0)
    );
    assert_eq!(
        color_for_value(Some(5.0), (0.0, 10.0), MAG),
        ColorMap::Magnitude.sample(0.5)
    );
    assert_eq!(
        color_for_value(Some(3.0), (3.0, 3.0), MAG),
        ColorMap::Magnitude.sample(0.5)
    );
    assert_eq!(color_for_value(None, (0.0, 1.0), MAG), RAMP_MUTED);
    assert_eq!(color_for_value(Some(f64::NAN), (0.0, 1.0), MAG), RAMP_MUTED);
    // temperature is the diverging cold → warm map: blue is cold
    let (cold, warm) = ramp_end_colors(TEMP);
    assert!(cold.2 > cold.0, "the cold end is blue: {cold:?}");
    assert!(warm.0 > warm.2, "the warm end is red: {warm:?}");
}

#[test]
fn each_quantity_has_its_map() {
    assert_eq!(
        ColorMap::for_field(ChannelField::Temperature),
        ColorMap::Temperature
    );
    assert_eq!(
        ColorMap::for_field(ChannelField::Quality),
        ColorMap::Quality
    );
    for f in [ChannelField::Pressure, ChannelField::Mdot, ChannelField::DP] {
        assert_eq!(ColorMap::for_field(f), ColorMap::Magnitude, "{f:?}");
    }
}

#[test]
fn signed_ramp_anchors_at_zero() {
    let at = |t| ColorMap::Magnitude.sample(t);
    assert_eq!(color_for_value(Some(0.0), (-5.0, 5.0), MAG_SIGNED), at(0.5));
    assert_eq!(color_for_value(Some(5.0), (-5.0, 5.0), MAG_SIGNED), at(1.0));
    assert_eq!(
        color_for_value(Some(-5.0), (-5.0, 5.0), MAG_SIGNED),
        at(0.0)
    );
    assert_eq!(color_for_value(Some(0.0), (-1.0, 3.0), MAG_SIGNED), at(0.5));
    assert_eq!(color_for_value(Some(3.0), (-1.0, 3.0), MAG_SIGNED), at(1.0));
}

#[test]
fn gradient_stops_are_the_map_and_end_colors_match_the_extremes() {
    assert_eq!(
        ramp_gradient_stops(MAG)[0].1,
        ColorMap::Magnitude.sample(0.0)
    );
    assert_eq!(
        ramp_gradient_stops(TEMP).last().unwrap().1,
        ColorMap::Temperature.sample(1.0)
    );
    let (lo, hi) = ramp_end_colors(MAG);
    assert_eq!(lo, color_for_value(Some(0.0), (0.0, 1.0), MAG));
    assert_eq!(hi, color_for_value(Some(1.0), (0.0, 1.0), MAG));
    assert_ne!(ramp_end_colors(MAG), ramp_end_colors(TEMP));
}

#[test]
fn slider_math() {
    assert_eq!(slider_value_from_fraction((0.0, 400.0), 0.0), 0.0);
    assert_eq!(slider_value_from_fraction((0.0, 400.0), 0.5), 200.0);
    assert_eq!(slider_value_from_fraction((0.0, 400.0), -1.0), 0.0);
    assert_eq!(slider_value_from_fraction((0.0, 400.0), 2.0), 400.0);
    assert_eq!(
        move_slider_edge((100.0, 300.0), true, 150.0),
        (150.0, 300.0)
    );
    assert_eq!(
        move_slider_edge((100.0, 300.0), false, 250.0),
        (100.0, 250.0)
    );
    let (min, max) = move_slider_edge((100.0, 300.0), true, 500.0);
    assert!(min < max);
    let (min, max) = move_slider_edge((100.0, 300.0), false, -500.0);
    assert!(max > min);
    let (min, max) = move_slider_edge((100.0, 300.0), true, 300.0);
    assert!(max - min > 0.0);
}

#[test]
fn fill_for_canvas_prefers_data_then_muted_then_base() {
    let base = Rgb(1, 2, 3);
    assert_eq!(
        fill_for_canvas(None, Some(1.0), Some((0.0, 2.0)), MAG, base),
        base
    );
    assert_eq!(
        fill_for_canvas(
            P.map(ColorQuantity::from).as_ref(),
            None,
            Some((0.0, 2.0)),
            MAG,
            base
        ),
        RAMP_MUTED
    );
    assert_eq!(
        fill_for_canvas(
            P.map(ColorQuantity::from).as_ref(),
            Some(0.0),
            Some((0.0, 2.0)),
            MAG,
            base
        ),
        ColorMap::Magnitude.sample(0.0)
    );
}

#[test]
fn options_are_every_registered_field_once_and_groups_use_the_first_carrying_entity() {
    let opts = color_by_options();
    let names: std::collections::HashSet<_> = opts.iter().map(|o| o.field).collect();
    assert_eq!(names.len(), opts.len());
    assert_eq!(opts.len(), 44);
    let groups = color_by_groups();
    assert_eq!(
        groups.iter().map(|g| g.0).collect::<Vec<_>>(),
        ["Fluid nodes", "Branches", "Solid nodes", "Conductors"]
    );
    // temperature is listed once, under fluid nodes
    let total: usize = groups.iter().map(|g| g.1.len()).sum();
    assert_eq!(total, opts.len());
    assert!(
        groups[0]
            .1
            .iter()
            .any(|o| o.field == ChannelField::Temperature)
    );
    assert!(
        !groups[2]
            .1
            .iter()
            .any(|o| o.field == ChannelField::Temperature)
    );
    assert!(
        !groups[3]
            .1
            .iter()
            .any(|o| o.field == ChannelField::Temperature)
    );
}

// ── snapshot ────────────────────────────────────────────────────────────

#[test]
fn snapshots() {
    let cfg = base_config();
    let empty = resolve_snapshot(&cfg, None, None, false, None);
    assert_eq!(empty.nodes["n1"], NodeSnapshot::default());
    let s = resolve_snapshot(&cfg, Some(&steady()), None, false, None);
    assert_eq!(s.nodes["n1"].pressure, Some(190000.0));
    assert_eq!(s.branches["b1"].d_p, Some(10000.0));
    assert_eq!(s.solid_nodes["s1"], Some(390.0));
    assert_eq!(s.conductors["c1"], Some(5000.0));
    let t = transient();
    assert_eq!(
        resolve_snapshot(&cfg, Some(&t), None, false, Some(1)).nodes["n1"].pressure,
        Some(195000.0)
    );
    assert_eq!(
        resolve_snapshot(&cfg, Some(&t), None, false, None).nodes["n1"].pressure,
        Some(190000.0)
    );
    let live = transient();
    let r = resolve_snapshot(&cfg, None, Some(&live), true, None);
    assert_eq!(r.branches["b1"].mdot, Some(0.5));
}

// ── the range editor's arithmetic ───────────────────────────────────────

mod range_editor {
    use openflume_app::state::color_data::{
        Ramp, commit_legend_bound, nudge_slider_edge, ramp_color_at, ramp_end_colors,
        slider_fraction,
    };
    use openflume_app::state::colormap::ColorMap;

    #[test]
    fn knob_positions_are_fractions_of_the_data_range_clamped() {
        assert_eq!(slider_fraction((100.0, 300.0), 150.0), 0.25);
        assert_eq!(slider_fraction((100.0, 300.0), 50.0), 0.0);
        assert_eq!(slider_fraction((100.0, 300.0), 900.0), 1.0);
        // a collapsed track (the denominator falls back to 1)
        assert_eq!(slider_fraction((5.0, 5.0), 5.0), 0.0);
    }

    #[test]
    fn arrow_keys_step_two_percent_of_the_track_and_clamp() {
        assert_eq!(
            nudge_slider_edge((100.0, 300.0), (0.0, 1000.0), true, 1.0),
            (120.0, 300.0)
        );
        assert_eq!(
            nudge_slider_edge((100.0, 300.0), (0.0, 1000.0), false, -1.0),
            (100.0, 280.0)
        );
        let (min, max) = nudge_slider_edge((295.0, 300.0), (0.0, 1000.0), true, 1.0);
        assert!(min < max, "clamped against the other knob");
    }

    #[test]
    fn a_typed_bound_rejects_inversion_collapse_and_non_numbers() {
        assert_eq!(
            commit_legend_bound((100.0, 300.0), true, 150.0),
            Some((150.0, 300.0))
        );
        assert_eq!(
            commit_legend_bound((100.0, 300.0), false, 500.0),
            Some((100.0, 500.0))
        );
        assert_eq!(commit_legend_bound((100.0, 300.0), true, 300.0), None);
        assert_eq!(commit_legend_bound((100.0, 300.0), false, 50.0), None);
        assert_eq!(commit_legend_bound((100.0, 300.0), true, f64::NAN), None);
        assert_eq!(
            commit_legend_bound((100.0, 300.0), true, f64::INFINITY),
            None
        );
    }

    #[test]
    fn the_track_gradient_ends_in_the_clamp_colours() {
        for map in ColorMap::ALL {
            for signed in [false, true] {
                let ramp = Ramp::new(map, signed);
                let (lo, hi) = ramp_end_colors(ramp);
                assert_eq!(ramp_color_at(ramp, 0.0), lo);
                assert_eq!(ramp_color_at(ramp, 1.0), hi);
            }
        }
    }
}

// ── mixture composition ─────────────────────────────────────────────────

/// n1 holds He–N₂ in steady state, n2 is pure: a fixture of `base_config`.
fn steady_mixture() -> SolveOutput {
    let mut v = serde_json::to_value(match steady() {
        SolveOutput::Steady(s) => *s,
        SolveOutput::Transient(_) => unreachable!(),
    })
    .unwrap();
    let n1 = &mut v["nodes"]["n1"];
    n1["massFractions"] = json!({ "he": 0.25, "n2": 0.75 });
    n1["moleFractions"] = json!({ "he": 0.7, "n2": 0.3 });
    n1["partialPressures"] = json!({ "he": 1.33e5, "n2": 0.57e5 });
    n1["condensateFractions"] = json!({ "he": 0.0, "n2": 0.0 });
    SolveOutput::Steady(Box::new(serde_json::from_value(v).unwrap()))
}

fn by(q: ColorQuantity, result: Option<&SolveOutput>) -> ColorData {
    resolve_color_data(&ColorInputs {
        config: &base_config(),
        result,
        live_result: None,
        running: false,
        color_by: Some(q),
        time_index: None,
        result_stale: false,
        domain_override: None,
    })
}

#[test]
fn a_composition_quantity_paints_the_nodes_that_carry_its_component() {
    let r = steady_mixture();
    let pp = by(
        ColorQuantity::of_component(ChannelField::PartialPressure, "he"),
        Some(&r),
    );
    assert_eq!(pp.node_values["n1"], 1.33e5);
    assert!(!pp.node_values.contains_key("n2"), "a pure node is muted");
    assert!(pp.branch_values.is_empty() && pp.solid_values.is_empty());
    assert_eq!(pp.label, "Partial pressure (he)");
    assert_eq!(pp.unit_kind, QuantityKind::Pressure);
    assert_eq!(pp.data_mode, DataMode::Results);
    // A fraction keeps its physical [0, 1] domain.
    let y = by(
        ColorQuantity::of_component(ChannelField::MassFraction, "n2"),
        Some(&r),
    );
    assert_eq!(y.node_values["n1"], 0.75);
    assert_eq!(y.domain, (0.0, 1.0));
    assert_eq!(y.unit_kind, QuantityKind::Dimensionless);
    assert_eq!(y.label, "Mass fraction (n2)");
    // A component no node carries, and the time before a run: no values.
    let none = by(
        ColorQuantity::of_component(ChannelField::MassFraction, "o2"),
        Some(&r),
    );
    assert!(!none.has_data);
    let before = by(
        ColorQuantity::of_component(ChannelField::MassFraction, "he"),
        None,
    );
    assert!(!before.has_data);
    assert_eq!(before.data_mode, DataMode::None);
}

#[test]
fn a_transient_composition_is_read_at_the_time_step() {
    let mut v = serde_json::to_value(match transient() {
        SolveOutput::Transient(t) => *t,
        SolveOutput::Steady(_) => unreachable!(),
    })
    .unwrap();
    v["nodes"]["n2"]["condensateFractions"] = json!({ "n2": [0.0, 0.2, 0.4] });
    let r = SolveOutput::Transient(Box::new(serde_json::from_value(v).unwrap()));
    let q = ColorQuantity::of_component(ChannelField::CondensateFraction, "n2");
    let at = |i| {
        resolve_color_data(&ColorInputs {
            config: &base_config(),
            result: Some(&r),
            live_result: None,
            running: false,
            color_by: Some(q.clone()),
            time_index: Some(i),
            result_stale: false,
            domain_override: None,
        })
        .node_values["n2"]
    };
    assert_eq!(at(1), 0.2);
    assert_eq!(at(2), 0.4);
}

#[test]
fn the_picker_offers_each_component_of_each_composition_field() {
    let r = steady_mixture();
    let labels: Vec<String> = composition_color_options(Some(&r))
        .iter()
        .map(ColorQuantity::label)
        .collect();
    assert_eq!(
        labels,
        [
            "Mass fraction (he)",
            "Mass fraction (n2)",
            "Mole fraction (he)",
            "Mole fraction (n2)",
            "Partial pressure (he)",
            "Partial pressure (n2)",
            "Condensate fraction (he)",
            "Condensate fraction (n2)",
        ]
    );
    assert!(composition_color_options(Some(&steady())).is_empty());
    assert!(composition_color_options(None).is_empty());
    // The per-field groups keep leaving the composition fields out.
    assert!(color_by_options().iter().all(|o| !o.field.is_composition()));
}
