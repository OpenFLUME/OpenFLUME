//! The default-series rule (`state::default_series`) on the shipped transient
//! examples, solved for real, and the plot-config migration to views.
mod common;

use openflume_app::state::channels::ChannelEntity;
use openflume_app::state::default_series::{
    DEFAULT_SERIES_CAP, default_series, opening_view, quantity_views,
};
use openflume_app::state::examples::{example_by_slug, examples};
use openflume_app::state::result_plots::{PlotKind, PlotXAxis, QuantityView, ResultPlot};
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::solver_runner::{RunEvent, SolverRunner};
use openflume_core::schema::NetworkConfig;

fn solve(slug: &str) -> (NetworkConfig, SolveOutput) {
    let c = example_by_slug(slug).unwrap().load().unwrap();
    let mut runner = SolverRunner::inline();
    runner.submit(c.clone(), c.settings.mode).unwrap();
    for ev in runner.poll() {
        if let RunEvent::Done(out) = ev.event {
            return (c, out);
        }
    }
    panic!("solve of {slug} did not finish")
}

/// The element labels a pick resolves to, in order.
fn labels(c: &NetworkConfig, ids: &[openflume_app::state::channels::ChannelId]) -> Vec<String> {
    ids.iter()
        .map(|ch| {
            let label = match ch.entity {
                ChannelEntity::Node => c
                    .nodes
                    .iter()
                    .find(|n| n.id == ch.id)
                    .and_then(|n| n.label.clone()),
                ChannelEntity::SolidNode => c
                    .solid_nodes
                    .iter()
                    .flatten()
                    .find(|n| n.id == ch.id)
                    .and_then(|n| n.label.clone()),
                ChannelEntity::Branch => c
                    .branches
                    .iter()
                    .find(|b| b.id == ch.id)
                    .and_then(|b| b.label.clone()),
                ChannelEntity::Conductor
                | ChannelEntity::Interface
                | ChannelEntity::Shaft
                | ChannelEntity::Tank => None,
            };
            label.unwrap_or_else(|| ch.id.clone())
        })
        .collect()
}

#[test]
fn tank_blowdown_plots_the_tank_against_the_ambient_reference() {
    let (c, r) = solve("tank-blowdown");
    assert_eq!(opening_view(&c, &r), QuantityView::Pressure);
    let d = default_series(&c, &r, QuantityView::Pressure);
    assert_eq!(labels(&c, &d.series), ["Tank"]);
    assert_eq!(
        labels(&c, &d.references),
        ["Ambient"],
        "the constant boundary"
    );
    let m = default_series(&c, &r, QuantityView::MassFlow);
    assert_eq!(labels(&c, &m.series), ["Orifice"]);
}

#[test]
fn the_chilldown_samples_five_walls_evenly_along_the_line() {
    let (c, r) = solve("cryogenic-line-cooldown");
    assert_eq!(opening_view(&c, &r), QuantityView::Temperature);
    let d = default_series(&c, &r, QuantityView::Temperature);
    assert_eq!(
        labels(&c, &d.series),
        ["Wall 1", "Wall 6", "Wall 11", "Wall 15", "Wall 20"],
        "indices round(k·19/4), k = 0…4"
    );
    assert!(d.rule.contains("5 stations evenly spaced"), "{}", d.rule);
    assert!(quantity_views(&r).contains(&QuantityView::Quality));
    // pressure: the supply is a fixed boundary, drawn as a reference
    let p = default_series(&c, &r, QuantityView::Pressure);
    assert_eq!(p.series.len(), 5, "{:?}", labels(&c, &p.series));
    assert!(!p.references.is_empty());
}

/// Every transient example: the picks respect the caps, are distinct, are
/// never a constant series, and are printed (`--nocapture`) for review.
#[test]
fn every_transient_example_gets_a_small_distinct_default() {
    for ex in examples().iter().filter(|e| e.mode == "transient") {
        let (c, r) = solve(&ex.slug);
        let open = opening_view(&c, &r);
        println!("{} — opens on {open:?}", ex.slug);
        for q in quantity_views(&r) {
            let d = default_series(&c, &r, q);
            println!(
                "  {:<11} {:?}  refs {:?}\n              {}",
                q.label(),
                labels(&c, &d.series),
                labels(&c, &d.references),
                d.rule
            );
            assert!(d.series.len() <= DEFAULT_SERIES_CAP, "{} {q:?}", ex.slug);
            assert!(d.references.len() <= 2);
            let mut keys = d.series_keys();
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), d.series.len(), "{} {q:?}: duplicates", ex.slug);
            assert!(
                d.series.iter().all(|s| !d.references.contains(s)),
                "a reference is never also a series"
            );
        }
        let p = default_series(&c, &r, QuantityView::Pressure);
        assert!(
            !p.series.is_empty() || !p.references.is_empty(),
            "{}: the opening pressure view draws something",
            ex.slug
        );
    }
}

#[test]
fn a_steady_result_has_no_default_series() {
    let (c, r) = solve("three-pipe-junction");
    assert!(
        default_series(&c, &r, QuantityView::Pressure)
            .series
            .is_empty()
    );
    assert!(quantity_views(&r).is_empty());
}

// ── migration ───────────────────────────────────────────────────────────

/// A plot saved without views: no `kind`, no `auto`.
const OLD_PLOT: &str = r#"{
    "id": "plot-3",
    "name": "Tank pressure",
    "renamed": true,
    "xAxis": "station",
    "channels": ["ch1.WyJub2RlIiwidGFuayIsInByZXNzdXJlIl0", "ch1.WyJub2RlIiwiYW1iaWVudCIsInByZXNzdXJlIl0"],
    "pathId": "path-a",
    "compareRunIds": ["run-1", "run-2"]
}"#;

#[test]
fn an_old_plot_config_migrates_to_a_custom_view_losslessly() {
    let p: ResultPlot = serde_json::from_str(OLD_PLOT).expect("an old plot still reads");
    assert_eq!(p.kind, PlotKind::Custom);
    assert!(!p.auto, "a migrated plot keeps its own channels");
    assert_eq!(p.id, "plot-3");
    assert_eq!(p.name, "Tank pressure");
    assert!(p.renamed);
    assert_eq!(p.x_axis, PlotXAxis::Station);
    assert_eq!(p.channels.len(), 2);
    assert_eq!(p.path_id.as_deref(), Some("path-a"));
    assert_eq!(p.compare_run_ids, ["run-1", "run-2"]);
    // every old field survives a round trip, and the new ones are added
    let back: serde_json::Value = serde_json::to_value(&p).unwrap();
    let old: serde_json::Value = serde_json::from_str(OLD_PLOT).unwrap();
    for (k, v) in old.as_object().unwrap() {
        assert_eq!(&back[k], v, "{k}");
    }
    assert_eq!(back["kind"], serde_json::json!({ "type": "custom" }));
    let again: ResultPlot = serde_json::from_value(back).unwrap();
    assert_eq!(again, p);
    // the minimal old shape (no optional fields) reads too
    let min: ResultPlot = serde_json::from_str(
        r#"{"id":"plot-1","name":"New plot","xAxis":"time","channels":[],"pathId":null}"#,
    )
    .unwrap();
    assert_eq!(min.kind, PlotKind::Custom);
}

#[test]
fn a_quantity_view_round_trips() {
    let v = openflume_app::state::result_plots::new_view(
        "plot-9".into(),
        PlotKind::Quantity(QuantityView::MassFlow),
    );
    let text = serde_json::to_string(&v).unwrap();
    assert!(
        text.contains(r#""kind":{"type":"quantity","quantity":"massFlow"}"#),
        "{text}"
    );
    assert_eq!(serde_json::from_str::<ResultPlot>(&text).unwrap(), v);
}

/// The thruster's three chamber volumes ("Chamber" twice and "Chamber
/// (reacting junction)") are one place: the rule draws one of them and
/// takes the next distinct anchors instead.
#[test]
fn the_thruster_anchors_are_distinct_places() {
    let (c, r) = solve("lox-rp-1-thruster-transient-startup");
    let base = |l: &str| {
        let l = l.trim();
        let l = match l.rfind(" (") {
            Some(i) if l.ends_with(')') => &l[..i],
            _ => l,
        };
        l.to_lowercase()
    };
    for q in quantity_views(&r) {
        let d = default_series(&c, &r, q);
        let names = labels(&c, &d.series);
        let anchors: Vec<String> = names.iter().take(3).map(|l| base(l)).collect();
        let mut unique = anchors.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(
            unique.len(),
            anchors.len(),
            "{q:?}: look-alike anchors {names:?}"
        );
        assert_eq!(
            names.iter().filter(|l| base(l) == "chamber").count(),
            1,
            "{q:?}: one chamber line, not three: {names:?}"
        );
    }
}

#[test]
fn piston_tank_lists_the_interface_channels() {
    use openflume_app::state::channels::{
        ChannelData, ChannelField, list_channels, resolve_channel,
    };
    let (c, r) = solve("piston-tank-blowdown");
    let chans = list_channels(&c, Some(&r));
    let piston: Vec<_> = chans
        .iter()
        .filter(|d| d.channel.entity == ChannelEntity::Interface)
        .collect();
    let fields: Vec<_> = piston.iter().map(|d| d.channel.field).collect();
    assert_eq!(
        fields,
        [
            ChannelField::Position,
            ChannelField::Velocity,
            ChannelField::VolumeFrom,
            ChannelField::VolumeTo,
            ChannelField::InterfaceForce,
            ChannelField::StopForce,
            ChannelField::BottomedOut,
        ]
    );
    assert_eq!(piston[0].label, "Free piston, 80 mm bore · Position");
    let Some(ChannelData::Series { values, .. }) = resolve_channel(Some(&r), &piston[6].channel)
    else {
        panic!("bottomedOut is a series");
    };
    assert_eq!(values.first(), Some(&0.0));
    assert_eq!(values.last(), Some(&1.0));
}
