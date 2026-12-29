//! The plot model of the Results tab: a plot is an x axis and a list of
//! channels.  Pure functions returning new plots, so the caller can assign the
//! result directly.
//!
//! Every plot is one of three [`PlotKind`]s: a *quantity view* (one quantity
//! against time, its series chosen by the default-series rule until the user
//! edits them), the *profile* (pressure, and temperature when it varies, along
//! the best flow path) or a *custom* view (any channels on any axis, which is
//! what every plot was before quantity views; a plot saved without a kind
//! reads back as custom, unchanged).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::channels::ResultMode;
use super::channels::{ChannelDescriptor, ChannelField};

/// What runs along the bottom of the plot.
///
/// Every axis except `Time` is SPATIAL: one point per element rather than one
/// series per element, so a set of node pressures becomes a line across the
/// network instead of a set of flat lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlotXAxis {
    Time,
    Station,
    PositionX,
    PositionY,
    PositionZ,
    Index,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XAxisOption {
    pub id: PlotXAxis,
    pub label: &'static str,
    /// Shown next to the option so the choice explains itself.
    pub hint: &'static str,
}

pub const X_AXES: [XAxisOption; 6] = [
    XAxisOption {
        id: PlotXAxis::Time,
        label: "Time",
        hint: "The transient sample axis",
    },
    XAxisOption {
        id: PlotXAxis::Station,
        label: "Station along path",
        hint: "Distance through the network along a flow path",
    },
    XAxisOption {
        id: PlotXAxis::PositionX,
        label: "Position X",
        hint: "Physical x coordinate (m)",
    },
    XAxisOption {
        id: PlotXAxis::PositionY,
        label: "Position Y",
        hint: "Physical y coordinate (m)",
    },
    XAxisOption {
        id: PlotXAxis::PositionZ,
        label: "Position Z",
        hint: "Physical z coordinate (m)",
    },
    XAxisOption {
        id: PlotXAxis::Index,
        label: "Element order",
        hint: "Order in the model",
    },
];

impl PlotXAxis {
    pub fn label(self) -> &'static str {
        X_AXES
            .iter()
            .find(|a| a.id == self)
            .map_or("Plot", |a| a.label)
    }
}

/// True when the axis puts one point per element rather than a time series.
pub fn is_spatial_axis(axis: PlotXAxis) -> bool {
    axis != PlotXAxis::Time
}

/// The quantity of a quantity view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuantityView {
    Pressure,
    Temperature,
    MassFlow,
    Quality,
}

impl QuantityView {
    pub const ALL: [QuantityView; 4] = [
        QuantityView::Pressure,
        QuantityView::Temperature,
        QuantityView::MassFlow,
        QuantityView::Quality,
    ];

    pub fn field(self) -> ChannelField {
        match self {
            QuantityView::Pressure => ChannelField::Pressure,
            QuantityView::Temperature => ChannelField::Temperature,
            QuantityView::MassFlow => ChannelField::Mdot,
            QuantityView::Quality => ChannelField::Quality,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            QuantityView::Pressure => "Pressure",
            QuantityView::Temperature => "Temperature",
            QuantityView::MassFlow => "Mass flow",
            QuantityView::Quality => "Quality",
        }
    }
}

/// What a plot is for (see the module note).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "quantity")]
pub enum PlotKind {
    /// One quantity against time.
    Quantity(QuantityView),
    /// Pressure (and temperature) along the best flow path.
    Profile,
    /// Any channels on any axis.  The default, so a plot persisted before
    /// views existed migrates to a custom view with nothing lost.
    #[default]
    Custom,
}

impl PlotKind {
    /// The chip label of a view (a custom view shows its own name).
    pub fn label(self) -> Option<&'static str> {
        match self {
            PlotKind::Quantity(q) => Some(q.label()),
            PlotKind::Profile => Some("Profile"),
            PlotKind::Custom => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultPlot {
    pub id: String,
    /// Tab label; auto-derived until the user renames it.
    pub name: String,
    #[serde(default)]
    pub renamed: bool,
    pub x_axis: PlotXAxis,
    /// Channel keys, in the order they were added.
    pub channels: Vec<String>,
    /// Flow path id when `x_axis == Station`; `None` means "the best one".
    pub path_id: Option<String>,
    /// Run record ids overlaid on top of the displayed run, in the order added.
    #[serde(default)]
    pub compare_run_ids: Vec<String>,
    #[serde(default)]
    pub kind: PlotKind,
    /// A view whose series follow the default-series rule (`channels` is then
    /// ignored); any edit to the series turns it off, "Reset to auto" back on.
    #[serde(default)]
    pub auto: bool,
    /// The quantity a profile view draws along its path (`None`: pressure).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_quantity: Option<QuantityView>,
}

impl ResultPlot {
    /// The quantity a profile view draws.
    pub fn profile_quantity(&self) -> QuantityView {
        self.profile_quantity.unwrap_or(QuantityView::Pressure)
    }
}

/// More channels than this in one plot stops being a plot and starts being
/// wallpaper; the extra are kept but not drawn, and the UI says so.
pub const PLOT_CHANNEL_CAP: usize = 40;
/// More runs than this on one plot and the overlays are indistinguishable.
pub const PLOT_COMPARE_CAP: usize = 4;

/// Axes that make sense for a result of this mode.
pub fn x_axes_for(mode: ResultMode) -> Vec<XAxisOption> {
    match mode {
        ResultMode::Transient => X_AXES.to_vec(),
        ResultMode::Steady => X_AXES
            .iter()
            .copied()
            .filter(|a| a.id != PlotXAxis::Time)
            .collect(),
    }
}

pub fn is_x_axis_available(axis: PlotXAxis, mode: ResultMode) -> bool {
    x_axes_for(mode).iter().any(|a| a.id == axis)
}

/// A name from what the plot draws: the quantity when its channels share one
/// field, else the channel count; "New plot" when empty.
pub fn derive_plot_name(x_axis: PlotXAxis, channels: &[&ChannelDescriptor]) -> String {
    let axis = x_axis.label().to_lowercase();
    if channels.is_empty() {
        return "New plot".into();
    }
    let first = &channels[0].channel;
    if channels
        .iter()
        .all(|c| c.channel.field == first.field && c.channel.component == first.component)
    {
        let label = channels[0].label.rsplit(" · ").next().unwrap_or("");
        if !label.is_empty() {
            return format!("{label} vs {axis}");
        }
    }
    format!("{} channels vs {axis}", channels.len())
}

/// Monotonic id source; ids are never user-visible.
#[derive(Debug)]
pub struct PlotIds(u64);

impl PlotIds {
    pub fn new() -> Self {
        PlotIds(0)
    }
    pub fn next_id(&mut self) -> String {
        self.0 += 1;
        format!("plot-{}", self.0)
    }
}

impl Default for PlotIds {
    fn default() -> Self {
        Self::new()
    }
}

/// A new plot: EMPTY, on the mode's natural axis.  Nothing is pre-selected on
/// purpose — seeding it with node pressures assumes what the analyst came for.
pub fn new_plot(id: String, mode: ResultMode) -> ResultPlot {
    ResultPlot {
        id,
        name: "New plot".into(),
        renamed: false,
        x_axis: if mode == ResultMode::Transient {
            PlotXAxis::Time
        } else {
            PlotXAxis::Station
        },
        channels: Vec::new(),
        path_id: None,
        compare_run_ids: Vec::new(),
        kind: PlotKind::Custom,
        auto: false,
        profile_quantity: None,
    }
}

/// A quantity view or the profile, following the rule (`auto`).
pub fn new_view(id: String, kind: PlotKind) -> ResultPlot {
    ResultPlot {
        id,
        name: kind.label().unwrap_or("New plot").to_string(),
        renamed: false,
        x_axis: if kind == PlotKind::Profile {
            PlotXAxis::Station
        } else {
            PlotXAxis::Time
        },
        channels: Vec::new(),
        path_id: None,
        compare_run_ids: Vec::new(),
        kind,
        auto: true,
        profile_quantity: None,
    }
}

/// Overlay this run, or stop overlaying it.  Order is the order added.
pub fn toggle_compare_run(plot: &ResultPlot, run_id: &str) -> ResultPlot {
    let mut p = plot.clone();
    if p.compare_run_ids.iter().any(|r| r == run_id) {
        p.compare_run_ids.retain(|r| r != run_id);
    } else {
        p.compare_run_ids.push(run_id.to_string());
    }
    p
}

/// Add or remove one channel, preserving insertion order.
pub fn toggle_plot_channel(plot: &ResultPlot, key: &str) -> ResultPlot {
    let mut p = plot.clone();
    if p.channels.iter().any(|k| k == key) {
        p.channels.retain(|k| k != key);
    } else {
        p.channels.push(key.to_string());
    }
    p
}

/// Add several channels at once (a preset), skipping ones already present.
pub fn add_plot_channels(plot: &ResultPlot, keys: &[String]) -> ResultPlot {
    let mut p = plot.clone();
    for k in keys {
        if !p.channels.contains(k) {
            p.channels.push(k.clone());
        }
    }
    p
}

/// Replace the channel set outright (duplicates dropped, order kept).
pub fn set_plot_channels(plot: &ResultPlot, keys: &[String]) -> ResultPlot {
    let mut p = plot.clone();
    let mut seen = std::collections::HashSet::new();
    p.channels = keys
        .iter()
        .filter(|k| seen.insert((*k).clone()))
        .cloned()
        .collect();
    p
}

/// The plot's channels resolved against an inventory, in the plot's order.
/// Keys the current result does not carry are dropped rather than rendered as
/// gaps: a plot outlives the run it was made for.
pub fn plot_channels<'a>(
    plot: &ResultPlot,
    channels: &'a [ChannelDescriptor],
) -> Vec<&'a ChannelDescriptor> {
    let by_key: HashMap<&str, &ChannelDescriptor> =
        channels.iter().map(|c| (c.key.as_str(), c)).collect();
    plot.channels
        .iter()
        .filter_map(|k| by_key.get(k.as_str()).copied())
        .collect()
}

/// Keep a plot usable against a result of `mode`: a time axis cannot draw a
/// steady result, so it falls back to the spatial default.
pub fn coerce_plot_axis(plot: &ResultPlot, mode: ResultMode) -> ResultPlot {
    if is_x_axis_available(plot.x_axis, mode) {
        return plot.clone();
    }
    ResultPlot {
        x_axis: PlotXAxis::Station,
        ..plot.clone()
    }
}
