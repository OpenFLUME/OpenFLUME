//! The composition of a plot (inventory → drawn channels → resampled overlays →
//! display units → colours), against real solves of the shipped examples.
mod common;

use common::store_with;
use openflume_app::state::channels::*;
use openflume_app::state::plot_view::*;
use openflume_app::state::result_plots::*;
use openflume_app::state::run_controller::RunController;
use openflume_app::state::solve::SolveOutput;
use openflume_app::state::store::Store;
use openflume_app::state::units::{QuantityKind, si_preset};

fn solved(slug: &str) -> Store {
    let mut s = store_with(
        openflume_app::state::examples::example_by_slug(slug)
            .unwrap()
            .load()
            .unwrap(),
    );
    RunController::inline().start(&mut s);
    assert!(s.results().result.is_some(), "{slug} must produce a result");
    s
}

fn plot_of(
    store: &Store,
    axis: PlotXAxis,
    fields: &[(ChannelEntity, ChannelField)],
) -> (ResultPlot, Vec<ChannelDescriptor>) {
    let r = store.results();
    let inv = list_channels(r.result_config.as_ref().unwrap(), r.result.as_deref());
    let keys: Vec<String> = fields
        .iter()
        .flat_map(|(e, f)| {
            inv.iter()
                .filter(move |c| c.channel.entity == *e && c.channel.field == *f)
                .map(|c| c.key.clone())
        })
        .collect();
    let mut p = new_plot("p".into(), ResultMode::Steady);
    p.x_axis = axis;
    p.channels = keys;
    (p, inv)
}

fn view<'a>(
    store: &'a Store,
    plot: &'a ResultPlot,
    inv: &'a [ChannelDescriptor],
    baseline: Option<ComparableRun<'a>>,
    comparable: &'a [ComparableRun<'a>],
) -> PlotView {
    let r = store.results();
    let units = si_preset();
    let units: &'static _ = Box::leak(Box::new(units));
    build_plot_view(&PlotViewInputs {
        config: r.result_config.as_ref().unwrap(),
        result: r.result.as_deref().unwrap(),
        plot,
        inventory: inv,
        time_index: r.time_index,
        units,
        baseline,
        comparable,
        primary_run_name: Some("Run 1"),
        slots: None,
        references: &[],
    })
}

#[test]
fn an_empty_plot_says_so() {
    let s = solved("three-pipe-junction");
    let (p, inv) = plot_of(&s, PlotXAxis::Station, &[]);
    let v = view(&s, &p, &inv, None, &[]);
    assert!(v.chart.is_none());
    assert_eq!(
        v.empty_message.as_deref(),
        Some(openflume_app::state::plot_view::EMPTY_VIEW)
    );
}

#[test]
fn station_plot_of_a_steady_example_is_one_pressure_line_in_display_units() {
    let s = solved("three-pipe-junction");
    let (p, inv) = plot_of(
        &s,
        PlotXAxis::Station,
        &[(ChannelEntity::Node, ChannelField::Pressure)],
    );
    let v = view(&s, &p, &inv, None, &[]);
    let chart = v.chart.expect("chart");
    assert_eq!(chart.groups.len(), 1);
    assert_eq!(chart.groups[0].series.len(), 1);
    assert!(
        chart.groups[0].y_label.starts_with("Pressure ("),
        "{}",
        chart.groups[0].y_label
    );
    assert!(
        chart.x_label.starts_with("Distance along path"),
        "{}",
        chart.x_label
    );
    assert!(!chart.x_is_time);
    assert!(v.paths.len() == 2 && v.path_id.is_some());
    // stations are ascending and the pressure falls along the path
    assert!(chart.x.windows(2).all(|w| w[0] < w[1]));
    let y: Vec<f64> = chart.groups[0].series[0]
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    assert!(y.len() >= 3 && y[0] > *y.last().unwrap());
    // channels off the chosen path are reported, not drawn at zero
    assert!(
        v.skipped_note
            .as_deref()
            .unwrap_or("")
            .contains("not on this axis"),
        "{:?}",
        v.skipped_note
    );
}

#[test]
fn a_time_axis_plot_of_a_steady_result_falls_back_to_station() {
    let s = solved("three-pipe-junction");
    let (mut p, inv) = plot_of(
        &s,
        PlotXAxis::Station,
        &[(ChannelEntity::Node, ChannelField::Pressure)],
    );
    p.x_axis = PlotXAxis::Time;
    let v = view(&s, &p, &inv, None, &[]);
    assert_eq!(v.plot.x_axis, PlotXAxis::Station);
    assert!(v.chart.is_some());
}

#[test]
fn transient_time_plot_draws_one_series_per_channel_with_a_time_axis() {
    let s = solved("tank-blowdown");
    let (mut p, inv) = plot_of(
        &s,
        PlotXAxis::Time,
        &[
            (ChannelEntity::Node, ChannelField::Pressure),
            (ChannelEntity::Node, ChannelField::Temperature),
        ],
    );
    p.x_axis = PlotXAxis::Time;
    let v = view(&s, &p, &inv, None, &[]);
    let chart = v.chart.expect("chart");
    assert!(chart.x_is_time);
    assert!(chart.x_label.starts_with("Time ("));
    assert_eq!(
        chart.groups.len(),
        2,
        "pressure and temperature get their own y axes"
    );
    for g in &chart.groups {
        for ser in &g.series {
            assert_eq!(ser.values.len(), chart.x.len());
            assert!(ser.values.iter().all(|v| v.is_finite()));
        }
    }
    // colours are distinct within each plot (one series per element), and
    // an element keeps its colour across the quantities (the design system's
    // "same element, same colour")
    for g in &chart.groups {
        let colors: Vec<&str> = g.series.iter().map(|s| s.color.as_str()).collect();
        let uniq: std::collections::HashSet<_> = colors.iter().collect();
        assert_eq!(uniq.len(), colors.len());
    }
    if let [p, t, ..] = chart.groups.as_slice() {
        use openflume_app::state::chart_math::series_element_key;
        let mut shared = 0;
        for a in &p.series {
            let key = series_element_key(&a.id);
            if let Some(b) = t.series.iter().find(|b| series_element_key(&b.id) == key) {
                assert_eq!(a.color, b.color, "{key} keeps its colour across quantities");
                shared += 1;
            }
        }
        assert!(shared > 0, "the two plots share elements");
    }
}

#[test]
fn a_baseline_and_compared_runs_overlay_dashed_in_the_mirrored_colour() {
    let mut s = solved("tank-blowdown");
    let mut c = RunController::inline();
    c.start(&mut s);
    c.start(&mut s);
    let hist = s.results().run_history.clone();
    assert_eq!(hist.len(), 3);
    s.select_run(Some(&hist[2].id));
    let (mut p, inv) = plot_of(
        &s,
        PlotXAxis::Time,
        &[(ChannelEntity::Node, ChannelField::Pressure)],
    );
    p.compare_run_ids = vec![hist[1].id.clone()];
    let base = ComparableRun {
        id: hist[0].id.clone(),
        name: hist[0].name.clone(),
        config: &hist[0].config,
        result: &hist[0].result,
    };
    let other = [ComparableRun {
        id: hist[1].id.clone(),
        name: hist[1].name.clone(),
        config: &hist[1].config,
        result: &hist[1].result,
    }];
    let v = view(&s, &p, &inv, Some(base), &other);
    let g = &v.chart.unwrap().groups[0];
    let primaries: Vec<_> = g.series.iter().filter(|s| !s.dashed).collect();
    let overlays: Vec<_> = g.series.iter().filter(|s| s.dashed).collect();
    assert_eq!(overlays.len(), primaries.len() * 2);
    for o in &overlays {
        assert!(o.id.starts_with("baseline:") || o.id.starts_with("run:"));
        assert!(
            o.label.contains("Run 1") || o.label.contains("Run 2"),
            "{}",
            o.label
        );
        let mirrored = primaries
            .iter()
            .find(|p| o.id.ends_with(&format!(":{}", p.id)))
            .expect("a mirrored primary");
        assert_eq!(o.color, mirrored.color);
        assert_eq!(o.values.len(), mirrored.values.len());
    }
    // identical deterministic runs: the overlay equals the primary
    assert_eq!(overlays[0].values, primaries[0].values);
}

#[test]
fn the_channel_cap_is_reported() {
    let s = solved("tank-blowdown");
    let r = s.results();
    let inv = list_channels(r.result_config.as_ref().unwrap(), r.result.as_deref());
    let mut p = new_plot("p".into(), ResultMode::Transient);
    p.channels = inv.iter().map(|c| c.key.clone()).cycle().take(0).collect();
    let many = openflume_app::state::channels::list_channels(
        r.result_config.as_ref().unwrap(),
        r.result.as_deref(),
    );
    p.channels = many.iter().map(|c| c.key.clone()).collect();
    let v = view(&s, &p, &inv, None, &[]);
    if inv.len() > PLOT_CHANNEL_CAP {
        assert!(v.cap_note.as_deref().unwrap().contains("cap 40"));
        assert_eq!(v.drawn.len(), PLOT_CHANNEL_CAP);
    } else {
        assert!(v.cap_note.is_none());
    }
}

#[test]
fn a_station_plot_without_flow_explains_why() {
    // A result whose flows are all zero has no path to plot along.
    let s = solved("three-pipe-junction");
    let mut zero = match s.results().result.as_deref().cloned().unwrap() {
        SolveOutput::Steady(r) => *r,
        _ => unreachable!(),
    };
    for b in zero.branches.values_mut() {
        b.mdot = 0.0;
    }
    let cfg = s.results().result_config.clone().unwrap();
    let result = SolveOutput::Steady(Box::new(zero));
    let inv = list_channels(&cfg, Some(&result));
    let mut p = new_plot("p".into(), ResultMode::Steady);
    p.channels = inv
        .iter()
        .filter(|c| c.channel.field == ChannelField::Pressure)
        .map(|c| c.key.clone())
        .collect();
    let units = si_preset();
    let v = build_plot_view(&PlotViewInputs {
        config: &cfg,
        result: &result,
        plot: &p,
        inventory: &inv,
        time_index: None,
        units: &units,
        baseline: None,
        comparable: &[],
        primary_run_name: None,
        slots: None,
        references: &[],
    });
    assert_eq!(
        v.empty_message.as_deref(),
        Some(
            "No flow path to plot along: this result carries no mass flow. Choose another x axis."
        )
    );
    let _ = QuantityKind::Pressure;
}
