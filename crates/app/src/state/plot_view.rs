//! One plot of the Results tab, resolved to drawable data (the composition half
//! of `ResultPlots.tsx`): the plot's channels against the displayed run, every
//! overlay run resampled onto the primary x grid, units converted to the user's
//! display units, colours assigned, and the notes the panel shows ("N channels
//! not on this axis", "No flow path to plot along…").
//!
//! Series sharing a quantity share a y axis (one stacked chart per quantity, all
//! sharing the x axis).  An overlay (the pinned baseline, then each compared run
//! up to [`PLOT_COMPARE_CAP`]) keeps the colour of the channel it mirrors and is
//! drawn dashed; each resolves against its OWN captured config.

use openflume_core::schema::NetworkConfig;

use super::channel_views::{AGGREGATE_SERIES_CAP, presets_for_inventory};
use super::channels::{ChannelDescriptor, ResultMode, list_channels};
use super::chart_export::{ChartGroup, ChartReference, ChartSeries, ChartSpec};
use super::chart_math::{SeriesColorInput, SeriesSlots, assign_series_colors_in};
use super::flow_path::{FlowPath, list_flow_paths, resolve_flow_path};
use super::format::{ScaleChoice, resolve_scale};
use super::plot_series::{BuildPlotDataArgs, PlotData, build_plot_data, resample_onto};
use super::result_plots::{
    PLOT_CHANNEL_CAP, PLOT_COMPARE_CAP, PlotXAxis, ResultPlot, coerce_plot_axis, is_spatial_axis,
    plot_channels,
};
use super::selection::Selection;
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences};

/// A run that can be overlaid (its captured config and result).
#[derive(Debug, Clone)]
pub struct ComparableRun<'a> {
    pub id: String,
    pub name: String,
    pub config: &'a NetworkConfig,
    pub result: &'a SolveOutput,
}

pub struct PlotViewInputs<'a> {
    pub config: &'a NetworkConfig,
    pub result: &'a SolveOutput,
    pub plot: &'a ResultPlot,
    pub inventory: &'a [ChannelDescriptor],
    pub time_index: Option<usize>,
    pub units: &'a UnitPreferences,
    /// The pinned baseline, overlaid on every plot.
    pub baseline: Option<ComparableRun<'a>>,
    /// Other recorded runs offered as overlays.
    pub comparable: &'a [ComparableRun<'a>],
    /// Name of the displayed run (labels series only when overlays exist).
    pub primary_run_name: Option<&'a str>,
    /// The session's series colour slots (`None`: this chart alone).
    pub slots: Option<&'a std::cell::RefCell<SeriesSlots>>,
    /// Channels drawn as boundary references, not series (a quantity
    /// view's constant boundaries): they take no colour slot and land in
    /// their group's `references`.
    pub references: &'a [String],
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlotView {
    /// The plot after coercing its axis to the result's mode.
    pub plot: ResultPlot,
    pub paths: Vec<FlowPath>,
    pub path_id: Option<String>,
    /// Channels actually drawn (plot order, capped).
    pub drawn: Vec<ChannelDescriptor>,
    pub chart: Option<ChartSpec>,
    /// Shown instead of a chart: the plot is empty, or nothing resolves.
    pub empty_message: Option<String>,
    pub skipped_note: Option<String>,
    pub cap_note: Option<String>,
    pub ordinal_note: Option<String>,
    /// Compared runs that landed nothing on this plot.
    pub empty_overlays: Vec<String>,
    pub mode: ResultMode,
}

fn result_mode(r: &SolveOutput) -> ResultMode {
    match r {
        SolveOutput::Steady(_) => ResultMode::Steady,
        SolveOutput::Transient(_) => ResultMode::Transient,
    }
}

fn scale_for(values: &[f64], kind: QuantityKind, units: &UnitPreferences) -> ScaleChoice {
    resolve_scale(values, kind, Some(units.get(kind)))
}

fn unit_suffix(scale: &ScaleChoice) -> String {
    if scale.unit_label() == "-" {
        String::new()
    } else {
        format!(" ({})", scale.unit_label())
    }
}

struct Overlay<'a> {
    key: String,
    name: String,
    data: PlotData,
    _run: &'a ComparableRun<'a>,
}

/// The line pattern of the `k`-th overlaid run (the baseline first): a
/// different dash for each, so compared runs of one element (one colour)
/// stay apart.  1 dashed, 2 dotted, 3 short dashes, 4 long dashes.
pub fn overlay_pattern(k: usize) -> u8 {
    (k % 4) as u8 + 1
}

/// What an empty view says (its empty state holds the Add series action).
pub const EMPTY_VIEW: &str = "No series on this view yet: add channels to plot them.";

pub fn build_plot_view(inp: &PlotViewInputs<'_>) -> PlotView {
    let mode = result_mode(inp.result);
    let plot = coerce_plot_axis(inp.plot, mode);
    let all = plot_channels(&plot, inp.inventory);
    // The cap is against series wallpaper; on a spatial axis channels are
    // the points of one line per quantity (a 45-station nozzle is one line).
    let cap = if is_spatial_axis(plot.x_axis) {
        usize::MAX
    } else {
        PLOT_CHANNEL_CAP
    };
    let drawn: Vec<&ChannelDescriptor> = all.iter().copied().take(cap).collect();
    let cap_note = (all.len() > drawn.len()).then(|| {
        format!(
            "Drawing the first {} of {} channels (cap {PLOT_CHANNEL_CAP}).",
            drawn.len(),
            all.len()
        )
    });

    let paths = if plot.x_axis == PlotXAxis::Station {
        list_flow_paths(Some(inp.config), Some(inp.result), inp.time_index, None)
    } else {
        Vec::new()
    };
    let path = resolve_flow_path(&paths, plot.path_id.as_deref());
    let mut view = PlotView {
        path_id: path.map(|p| p.id.clone()),
        drawn: drawn.iter().map(|d| (*d).clone()).collect(),
        plot: plot.clone(),
        paths: paths.clone(),
        chart: None,
        empty_message: None,
        skipped_note: None,
        cap_note,
        ordinal_note: None,
        empty_overlays: Vec::new(),
        mode,
    };
    if drawn.is_empty() {
        view.empty_message = Some(EMPTY_VIEW.into());
        return view;
    }

    let data = build_plot_data(&BuildPlotDataArgs {
        channels: &drawn,
        x_axis: plot.x_axis,
        config: inp.config,
        result: Some(inp.result),
        path,
        time_index: inp.time_index,
    });
    if data.axes.is_empty() {
        view.empty_message = Some(
            if plot.x_axis == PlotXAxis::Station && paths.is_empty() {
                "No flow path to plot along: this result carries no mass flow. Choose another x axis."
            } else {
                "None of these channels resolve on this axis."
            }
            .into(),
        );
        return view;
    }
    if !data.skipped.is_empty() {
        let names: Vec<&str> = data
            .skipped
            .iter()
            .take(3)
            .map(|d| d.label.as_str())
            .collect();
        view.skipped_note = Some(format!(
            "{} channel{} not on this axis: {}{}",
            data.skipped.len(),
            if data.skipped.len() == 1 { "" } else { "s" },
            names.join(", "),
            if data.skipped.len() > 3 { "…" } else { "" }
        ));
    }
    if is_spatial_axis(plot.x_axis) && data.ordinal {
        view.ordinal_note = Some("No distance available on this axis, so it is an index.".into());
    }

    // Overlays: the pinned baseline, then each compared run.
    let compared: Vec<&ComparableRun> = plot
        .compare_run_ids
        .iter()
        .take(PLOT_COMPARE_CAP)
        .filter_map(|id| inp.comparable.iter().find(|r| &r.id == id))
        .collect();
    let mut runs: Vec<(String, &ComparableRun)> = Vec::new();
    if let Some(b) = &inp.baseline {
        runs.push(("baseline".into(), b));
    }
    runs.extend(compared.iter().map(|r| (format!("run:{}", r.id), *r)));
    let overlays: Vec<Overlay> = runs
        .iter()
        .map(|(key, run)| Overlay {
            key: key.clone(),
            name: run.name.clone(),
            data: build_plot_data(&BuildPlotDataArgs {
                channels: &drawn,
                x_axis: plot.x_axis,
                config: run.config,
                result: Some(run.result),
                path,
                time_index: inp.time_index,
            }),
            _run: run,
        })
        .collect();
    view.empty_overlays = overlays
        .iter()
        .filter(|o| o.key != "baseline" && o.data.axes.is_empty())
        .map(|o| o.name.clone())
        .collect();

    // x in display units.
    let x_scale = match data.x_quantity {
        QuantityKind::Dimensionless => None,
        q => Some(scale_for(&data.x, q, inp.units)),
    };
    let x_disp: Vec<f64> = data
        .x
        .iter()
        .map(|x| x_scale.as_ref().map_or(*x, |s| s.convert(*x)))
        .collect();
    let x_label = match &x_scale {
        Some(s) => format!("{}{}", data.x_label, unit_suffix(s)),
        None => data.x_label.clone(),
    };

    // Series colours are assigned across the whole chart set.
    let mut color_inputs: Vec<(String, Option<String>)> = Vec::new();
    for axis in &data.axes {
        for s in &axis.series {
            color_inputs.push((s.id.clone(), None));
        }
    }
    // A time series on a run comparison is named by its element (the y
    // axis names the quantity) and its run.
    let element_label = |id: &str| -> Option<&str> {
        (plot.x_axis == PlotXAxis::Time)
            .then(|| drawn.iter().find(|d| d.key == id))
            .flatten()
            .map(|d| d.element_label.as_str())
    };
    let mut groups_raw: Vec<RawGroup> = Vec::new();
    for axis in &data.axes {
        let mut series: Vec<(ChartSeriesDraft, Vec<f64>)> = Vec::new();
        for s in &axis.series {
            let label = if !overlays.is_empty() && inp.primary_run_name.is_some() {
                format!(
                    "{} · {}",
                    element_label(&s.id).unwrap_or(&s.label),
                    inp.primary_run_name.unwrap_or("")
                )
            } else {
                s.label.clone()
            };
            let locate = (s.channel_keys.len() == 1)
                .then(|| drawn.iter().find(|d| d.key == s.channel_keys[0]))
                .flatten()
                .map(|d| d.channel.entity.selection(&d.channel.id));
            series.push((
                ChartSeriesDraft {
                    id: s.id.clone(),
                    label,
                    step: s.step,
                    dashed: false,
                    pattern: 0,
                    mirrors: None,
                    locate,
                },
                s.values.clone(),
            ));
        }
        for (k, o) in overlays.iter().enumerate() {
            let Some(group) = o.data.axes.iter().find(|a| a.quantity == axis.quantity) else {
                continue;
            };
            // A constant boundary is a reference in every run: no overlay.
            for s in group
                .series
                .iter()
                .filter(|s| !(plot.x_axis == PlotXAxis::Time && inp.references.contains(&s.id)))
            {
                series.push((
                    ChartSeriesDraft {
                        id: format!("{}:{}", o.key, s.id),
                        label: format!("{} · {}", element_label(&s.id).unwrap_or(&s.label), o.name),
                        step: s.step,
                        dashed: true,
                        pattern: overlay_pattern(k),
                        mirrors: Some(s.id.clone()),
                        locate: None,
                    },
                    resample_onto(&data.x, &o.data.x, &s.values, s.step),
                ));
            }
        }
        // A dimensionless axis says what it is: vapour quality has no unit
        // to name it.
        let fields: Vec<_> = axis
            .series
            .iter()
            .flat_map(|s| s.channel_keys.iter())
            .filter_map(|k| drawn.iter().find(|d| &d.key == k))
            .map(|d| d.channel.field)
            .collect();
        let name = (axis.quantity == QuantityKind::Dimensionless
            && !fields.is_empty()
            && fields
                .iter()
                .all(|f| *f == super::channels::ChannelField::Quality))
        .then(|| "Vapour quality".to_string());
        groups_raw.push((axis.quantity, name, series));
    }
    let is_reference =
        |id: &str| plot.x_axis == PlotXAxis::Time && inp.references.iter().any(|k| k == id);
    let color_inputs = groups_raw
        .iter()
        .flat_map(|(_, _, s)| s.iter())
        .filter(|(d, _)| !is_reference(&d.id))
        .map(|(d, _)| SeriesColorInput {
            id: &d.id,
            match_color_of: d.mirrors.as_deref(),
        })
        .collect::<Vec<_>>();
    let colors = match inp.slots {
        Some(slots) => assign_series_colors_in(&color_inputs, &mut slots.borrow_mut()),
        None => assign_series_colors_in(&color_inputs, &mut SeriesSlots::default()),
    };

    let groups: Vec<ChartGroup> = groups_raw
        .into_iter()
        .map(|(q, name, series)| {
            let all_values: Vec<f64> = series.iter().flat_map(|(_, v)| v.iter().copied()).collect();
            let scale = scale_for(&all_values, q, inp.units);
            let (refs, series): (Vec<_>, Vec<_>) =
                series.into_iter().partition(|(d, _)| is_reference(&d.id));
            ChartGroup {
                y_label: format!(
                    "{}{}",
                    name.as_deref().unwrap_or(q.label()),
                    unit_suffix(&scale)
                ),
                references: refs
                    .into_iter()
                    .map(|(d, v)| ChartReference {
                        label: drawn
                            .iter()
                            .find(|c| c.key == d.id)
                            .map_or(d.label.clone(), |c| c.element_label.clone()),
                        value: v
                            .iter()
                            .copied()
                            .find(|x| x.is_finite())
                            .map_or(f64::NAN, |x| scale.convert(x)),
                        id: d.id,
                    })
                    .collect(),
                series: series
                    .into_iter()
                    .map(|(d, v)| ChartSeries {
                        color: colors.get(&d.id).map_or("#999999", |c| c).to_string(),
                        id: d.id,
                        label: d.label,
                        dashed: d.dashed,
                        pattern: d.pattern,
                        step: d.step,
                        values: v.iter().map(|x| scale.convert(*x)).collect(),
                        locate: d.locate,
                    })
                    .collect(),
            }
        })
        .collect();
    let title = plot.name.clone();
    view.chart = Some(ChartSpec {
        title,
        x_label,
        x: x_disp,
        groups,
        x_is_time: plot.x_axis == PlotXAxis::Time,
        x_names: match path {
            Some(p) if plot.x_axis == PlotXAxis::Station => p
                .stations
                .iter()
                .map(|st| {
                    (
                        x_scale
                            .as_ref()
                            .map_or(st.station, |sc| sc.convert(st.station)),
                        st.label.clone(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        },
    });
    view
}

type RawGroup = (
    QuantityKind,
    Option<String>,
    Vec<(ChartSeriesDraft, Vec<f64>)>,
);

struct ChartSeriesDraft {
    id: String,
    label: String,
    step: bool,
    dashed: bool,
    pattern: u8,
    mirrors: Option<String>,
    locate: Option<Selection>,
}

/// The presets of the picker's "or plot a whole set…" menu for this inventory.
pub fn inventory_for(config: &NetworkConfig, result: &SolveOutput) -> Vec<ChannelDescriptor> {
    list_channels(config, Some(result))
}

/// Channel keys of a preset, capped like the aggregate views.
pub fn preset_keys(
    inventory: &[ChannelDescriptor],
    preset: &super::channel_views::ChannelViewPreset,
) -> Vec<String> {
    super::channel_views::preset_channels(inventory, preset, AGGREGATE_SERIES_CAP)
        .channels
        .iter()
        .map(|c| c.key.clone())
        .collect()
}

pub fn available_presets(
    inventory: &[ChannelDescriptor],
    mode: ResultMode,
) -> Vec<&'static super::channel_views::ChannelViewPreset> {
    presets_for_inventory(inventory, mode)
}

/// How a view's series are drawn beyond their channel.
pub struct SeriesDecor<'a> {
    /// The canvas selection's series, drawn dashed until kept.
    pub preview: Option<&'a str>,
    /// Name series by their element alone (a quantity view's y axis already
    /// names the quantity).
    pub element_labels: bool,
    pub inventory: &'a [ChannelDescriptor],
}

/// Restyle the drawn series of a view: the preview dashed, white and
/// labelled "(preview)", and element-only labels on a quantity view.  Only
/// time series carry channel keys as ids, so spatial plots are left alone.
pub fn decorate_view_series(view: &mut PlotView, d: &SeriesDecor<'_>) {
    let Some(chart) = view.chart.as_mut() else {
        return;
    };
    if !chart.x_is_time {
        return;
    }
    // With runs compared, a primary keeps its run's name ("Tank · Run 3").
    let compared = chart.groups.iter().any(|g| {
        g.series
            .iter()
            .any(|s| s.id.starts_with("run:") || s.id.starts_with("baseline:"))
    });
    for g in &mut chart.groups {
        for s in &mut g.series {
            let element = d
                .inventory
                .iter()
                .find(|c| c.key == s.id)
                .map(|c| c.element_label.clone());
            if d.element_labels
                && let Some(e) = &element
                && !compared
            {
                s.label = e.clone();
            }
            if d.preview == Some(s.id.as_str()) {
                s.dashed = true;
                s.color = super::chart_math::PREVIEW_COLOR.into();
                s.label = format!("{} (preview)", s.label);
            }
        }
    }
}
