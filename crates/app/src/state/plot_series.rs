//! Turn a plot (an x axis plus some channels) into chart data.
//!
//! * TIME: a channel is a series — three node pressures make three lines.
//! * SPATIAL (station / position / index): a channel is a POINT — three node
//!   pressures make ONE line across the network, because the thing varying along
//!   the axis is the element, not the sample.  Series are grouped by field.
//!
//! Series sharing a quantity share a y axis; different quantities get their
//! own.  Pure: reads only the captured config / result it is handed.

use std::collections::{BTreeMap, HashMap};

use openflume_core::geometry::physical_position;
use openflume_core::graph::StationAxisKind;
use openflume_core::schema::NetworkConfig;

use super::channels::{
    ChannelData, ChannelDescriptor, ChannelEntity, resolve_channel, resolve_channel_at,
};
use super::flow_path::FlowPath;
use super::result_plots::{PlotXAxis, is_spatial_axis};
use super::solve::SolveOutput;
use super::units::QuantityKind;

#[derive(Debug, Clone, PartialEq)]
pub struct PlotSeries {
    pub id: String,
    pub label: String,
    /// Aligned to the shared `x` array; NaN where this series has no point.
    pub values: Vec<f64>,
    /// Stairs rather than a line: a per-span quantity has no gradient.
    pub step: bool,
    /// Channel keys behind this series (spatial series group several elements).
    pub channel_keys: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlotAxisGroup {
    pub quantity: QuantityKind,
    pub series: Vec<PlotSeries>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlotData {
    /// Shared x coordinates, ascending.
    pub x: Vec<f64>,
    pub x_label: String,
    pub x_quantity: QuantityKind,
    /// One entry per y axis (quantity).
    pub axes: Vec<PlotAxisGroup>,
    /// Channels that carry no coordinate on this axis, for an honest message.
    pub skipped: Vec<ChannelDescriptor>,
    /// True when a spatial axis fell back to an index because no distance existed.
    pub ordinal: bool,
}

impl PlotData {
    fn empty() -> Self {
        PlotData {
            x: Vec::new(),
            x_label: String::new(),
            x_quantity: QuantityKind::Dimensionless,
            axes: Vec::new(),
            skipped: Vec::new(),
            ordinal: false,
        }
    }
}

/// The element's coordinate on a spatial axis, or `None` when it has none (a node
/// off the chosen path, an element with no physical position): dropped and
/// reported, never placed at zero.
fn coordinate_of(
    d: &ChannelDescriptor,
    axis: PlotXAxis,
    config: &NetworkConfig,
    path: Option<&FlowPath>,
    order: &HashMap<(ChannelEntity, String), usize>,
) -> Option<f64> {
    let (entity, id) = (d.channel.entity, d.channel.id.as_str());
    if axis == PlotXAxis::Index {
        return order.get(&(entity, id.to_string())).map(|i| *i as f64);
    }
    if axis == PlotXAxis::Station {
        let path = path?;
        if let Some(s) = path.stations.iter().find(|s| s.node_id == id) {
            return Some(s.station);
        }
        // A branch sits between two stations; place it at its upstream end.
        return path
            .segments
            .iter()
            .find(|s| s.branch_id == id)
            .map(|s| s.from_station);
    }
    let pick = |p: openflume_core::geometry::ResolvedPhysicalPosition| match axis {
        PlotXAxis::PositionX => p.x,
        PlotXAxis::PositionY => p.y,
        _ => p.z,
    };
    let node_pos = |node_id: &str| -> Option<f64> {
        let pos = config
            .nodes
            .iter()
            .find(|n| n.id == node_id)
            .and_then(|n| n.position.as_ref())
            .or_else(|| {
                config
                    .solid_nodes
                    .iter()
                    .flatten()
                    .find(|n| n.id == node_id)
                    .and_then(|n| n.position.as_ref())
            });
        physical_position(pos)
            .and_then(pick)
            .filter(|v| v.is_finite())
    };
    match entity {
        ChannelEntity::Node | ChannelEntity::SolidNode => node_pos(id),
        // An edge spans two nodes: its midpoint is the honest single coordinate.
        ChannelEntity::Branch => {
            let e = config.branches.iter().find(|b| b.id == id)?;
            Some((node_pos(e.from.as_str())? + node_pos(e.to.as_str())?) / 2.0)
        }
        ChannelEntity::Conductor => {
            let e = config.conductors.iter().flatten().find(|c| c.id == id)?;
            Some((node_pos(e.from.as_str())? + node_pos(e.to.as_str())?) / 2.0)
        }
        ChannelEntity::Interface => {
            let e = config.interfaces.iter().flatten().find(|c| c.id == id)?;
            Some((node_pos(e.from.as_str())? + node_pos(e.to.as_str())?) / 2.0)
        }
        // A shaft has no place of its own.
        ChannelEntity::Shaft => None,
        // A tank is where its liquid sits.
        ChannelEntity::Tank => {
            let t = config.tanks.iter().flatten().find(|t| t.id == id)?;
            node_pos(t.liquid.as_str())
        }
    }
}

/// Config order of every element, for the `index` axis.
fn element_order(config: &NetworkConfig) -> HashMap<(ChannelEntity, String), usize> {
    let mut order = HashMap::new();
    let mut i = 0;
    for n in &config.nodes {
        order.insert((ChannelEntity::Node, n.id.to_string()), i);
        i += 1;
    }
    for s in config.solid_nodes.iter().flatten() {
        order.insert((ChannelEntity::SolidNode, s.id.to_string()), i);
        i += 1;
    }
    for b in &config.branches {
        order.insert((ChannelEntity::Branch, b.id.to_string()), i);
        i += 1;
    }
    for c in config.conductors.iter().flatten() {
        order.insert((ChannelEntity::Conductor, c.id.to_string()), i);
        i += 1;
    }
    order
}

/// A field's points on a spatial axis: (field, first channel, (x, y) points,
/// channel keys).  A composition field has one per component.
type FieldPoints<'a> = (
    super::channels::ChannelField,
    &'a ChannelDescriptor,
    Vec<(f64, f64)>,
    Vec<String>,
);

pub struct BuildPlotDataArgs<'a> {
    pub channels: &'a [&'a ChannelDescriptor],
    pub x_axis: PlotXAxis,
    pub config: &'a NetworkConfig,
    pub result: Option<&'a SolveOutput>,
    /// Resolved flow path, required only for the `Station` axis.
    pub path: Option<&'a FlowPath>,
    /// Sample index for spatial axes over a transient result.
    pub time_index: Option<usize>,
}

/// Chart data for one plot.  Never panics; an unusable combination yields empty
/// data with the offending channels in `skipped`.
pub fn build_plot_data(args: &BuildPlotDataArgs<'_>) -> PlotData {
    let Some(result) = args.result else {
        return PlotData::empty();
    };
    if args.channels.is_empty() {
        return PlotData::empty();
    }
    if is_spatial_axis(args.x_axis) {
        spatial_data(args, result)
    } else {
        time_data(args.channels, result)
    }
}

/// One series per channel, over the result's own sample grid.
fn time_data(channels: &[&ChannelDescriptor], result: &SolveOutput) -> PlotData {
    let mut axes: Vec<PlotAxisGroup> = Vec::new();
    let mut skipped = Vec::new();
    // The shared grid is the run's own time steps: a resolved series keeps
    // only its finite samples (quality is undefined while a node is single
    // phase), so it is placed on the grid by time, never by index (which
    // shifted a quality trace that starts at 14 s back to t = 0).
    let mut x: Vec<f64> = match result {
        SolveOutput::Transient(t) => t.times.iter().copied().filter(|t| t.is_finite()).collect(),
        SolveOutput::Steady(_) => Vec::new(),
    };
    for d in channels {
        let Some(ChannelData::Series { times, values }) = resolve_channel(Some(result), &d.channel)
        else {
            skipped.push((*d).clone());
            continue;
        };
        if times.is_empty() {
            skipped.push((*d).clone());
            continue;
        }
        if x.is_empty() {
            x = times.clone();
        }
        let mut j = 0;
        let aligned: Vec<f64> = x
            .iter()
            .map(|xi| {
                while j < times.len() && times[j] < *xi {
                    j += 1;
                }
                if j < times.len() && times[j] == *xi {
                    values[j]
                } else {
                    f64::NAN
                }
            })
            .collect();
        let series = PlotSeries {
            id: d.key.clone(),
            label: d.label.clone(),
            values: aligned,
            step: false,
            channel_keys: vec![d.key.clone()],
        };
        match axes.iter_mut().find(|a| a.quantity == d.quantity) {
            Some(a) => a.series.push(series),
            None => axes.push(PlotAxisGroup {
                quantity: d.quantity,
                series: vec![series],
            }),
        }
    }
    PlotData {
        x,
        x_label: "Time".into(),
        x_quantity: QuantityKind::Time,
        axes,
        skipped,
        ordinal: false,
    }
}

fn spatial_data(args: &BuildPlotDataArgs<'_>, result: &SolveOutput) -> PlotData {
    let order = element_order(args.config);
    let mut skipped = Vec::new();
    // field → (descriptor of the first channel, points, keys)
    let mut by_field: Vec<FieldPoints> = Vec::new();
    for d in args.channels {
        let x = coordinate_of(d, args.x_axis, args.config, args.path, &order);
        let y = resolve_channel_at(Some(result), &d.channel, args.time_index);
        let (Some(x), Some(y)) = (x, y) else {
            skipped.push((*d).clone());
            continue;
        };
        match by_field
            .iter_mut()
            .find(|g| g.0 == d.channel.field && g.1.channel.component == d.channel.component)
        {
            Some(g) => {
                g.2.push((x, y));
                g.3.push(d.key.clone());
            }
            None => by_field.push((d.channel.field, d, vec![(x, y)], vec![d.key.clone()])),
        }
    }
    let mut xs: Vec<f64> = by_field
        .iter()
        .flat_map(|g| g.2.iter().map(|p| p.0))
        .collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();

    let mut axes: Vec<PlotAxisGroup> = Vec::new();
    for (_, d, points, keys) in &by_field {
        let quantity = d.quantity;
        let by_x: BTreeMap<u64, f64> = points.iter().map(|(x, y)| (x.to_bits(), *y)).collect();
        let values: Vec<f64> = xs
            .iter()
            .map(|x| by_x.get(&x.to_bits()).copied().unwrap_or(f64::NAN))
            .collect();
        let series = PlotSeries {
            id: d.channel.field_name().into_owned(),
            label: d.channel.label().into_owned(),
            values,
            // Branch and conductor values belong to the span between stations, so
            // they hold their value to the next point rather than sloping to it.
            step: matches!(
                d.channel.entity,
                ChannelEntity::Branch | ChannelEntity::Conductor
            ),
            channel_keys: keys.clone(),
        };
        match axes.iter_mut().find(|a| a.quantity == quantity) {
            Some(a) => a.series.push(series),
            None => axes.push(PlotAxisGroup {
                quantity,
                series: vec![series],
            }),
        }
    }
    let ordinal = args.x_axis == PlotXAxis::Index
        || (args.x_axis == PlotXAxis::Station
            && args
                .path
                .is_some_and(|p| p.axis == StationAxisKind::Ordinal));
    PlotData {
        x: xs,
        x_label: x_axis_label(args.x_axis, ordinal).into(),
        x_quantity: if ordinal {
            QuantityKind::Dimensionless
        } else {
            QuantityKind::Length
        },
        axes,
        skipped,
        ordinal,
    }
}

/// An overlay's values re-expressed on another plot's x grid: linear between
/// source points, or holding the previous value for a per-span quantity.  NaN
/// beyond the source's range (a run that stopped at 3 s has nothing to say about
/// 5 s) — never an extrapolation, never index alignment.
pub fn resample_onto(target_x: &[f64], source_x: &[f64], values: &[f64], step: bool) -> Vec<f64> {
    let n = source_x.len().min(values.len());
    if n == 0 {
        return vec![f64::NAN; target_x.len()];
    }
    if target_x.len() == n
        && target_x
            .iter()
            .zip(source_x)
            .all(|(a, b)| a.to_bits() == b.to_bits())
    {
        return values[..n].to_vec();
    }
    target_x
        .iter()
        .map(|&x| {
            if !x.is_finite() || x < source_x[0] || x > source_x[n - 1] {
                return f64::NAN;
            }
            // Rightmost source point at or before x.
            let (mut lo, mut hi) = (0usize, n - 1);
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if source_x[mid] <= x {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            let y0 = values[lo];
            if !y0.is_finite() {
                return f64::NAN;
            }
            if step || lo == n - 1 || source_x[lo] == x {
                return y0;
            }
            let y1 = values[lo + 1];
            if !y1.is_finite() {
                return y0;
            }
            let span = source_x[lo + 1] - source_x[lo];
            if span == 0.0 {
                return y0;
            }
            y0 + ((x - source_x[lo]) / span) * (y1 - y0)
        })
        .collect()
}

fn x_axis_label(axis: PlotXAxis, ordinal: bool) -> &'static str {
    match axis {
        PlotXAxis::Station => {
            if ordinal {
                "Station"
            } else {
                "Distance along path"
            }
        }
        PlotXAxis::PositionX => "Position x",
        PlotXAxis::PositionY => "Position y",
        PlotXAxis::PositionZ => "Position z",
        PlotXAxis::Index => "Element order",
        PlotXAxis::Time => "Time",
    }
}
