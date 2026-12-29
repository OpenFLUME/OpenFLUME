//! The default series of a quantity view: which few elements a transient plot
//! shows before the user picks anything.
//!
//! A network can carry hundreds of channels (the 20-segment chilldown has 490),
//! and "all node pressures" is wallpaper, not a plot.  The rule below picks at
//! most [`DEFAULT_SERIES_CAP`] series, deterministically, from the captured
//! config and the result alone, so the same run always opens on the same plot
//! and the rule can be shown next to the plot ("Auto: …").
//!
//! **The rule** ([`default_series`]), for one quantity (pressure, temperature,
//! mass flow or quality) of a transient result:
//!
//! 1. **Candidates** are the elements that carry the quantity with finite
//!    values: fluid nodes (pressure, quality), fluid and solid nodes
//!    (temperature), branches (mass flow).  A series whose range over the run
//!    is at most 10⁻⁶ of its largest magnitude is *constant* and is never a
//!    series; a constant boundary (a fixed-pressure reservoir, an ambient sink)
//!    becomes a labelled *reference* line instead, drawn only where it falls
//!    inside the plotted series' range, never widening the axis (at most
//!    [`REFERENCE_CAP`], not counted towards the cap).
//! 2. **Anchors first** (at most [`ANCHOR_CAP`]): *storage nodes*, the internal
//!    nodes whose volume is at least 10 × the median internal-node volume
//!    (tanks, plenums, chambers), largest first; then *driven boundaries*, the
//!    boundaries whose value moves during the run (a schedule, a controller).
//!    For mass flow the anchors are the branches touching an anchor node.
//!    One anchor per place: an anchor whose label matches an earlier one's
//!    (ignoring case and a trailing parenthetical, so "Chamber" and "Chamber
//!    (reacting junction)" match), or that sits at the same physical
//!    position, is skipped and the next distinct one taken.
//! 3. **Long chains are sampled, not dumped**: when the flow path with the
//!    most stations holds [`CHAIN_MIN`] or more candidates, up to five stations
//!    at indices `round(k·(n−1)/4)`, k = 0…4, are taken (skipping anchors).  For
//!    temperature, the walls tied to the path's stations by convection are
//!    sampled when there are any (a chilldown is judged by its walls), else the
//!    fluid nodes.  For the 20-segment chilldown this is walls 1, 6, 11, 15, 20.
//! 4. **Otherwise fill by range**: when no chain was sampled, the remaining
//!    slots go to the largest range over the run (max − min in SI), ties broken
//!    by outline order.  A sampled chain already spans the network evenly; a
//!    sixth series chosen by range would only repeat a neighbour of a sample.
//!
//! Steady results have no time series and get no default series.

use std::collections::{HashMap, HashSet};

use openflume_core::schema::{ConductorType, NetworkConfig, NodeKind, Param, SolidKind};

use super::channels::{
    ChannelData, ChannelEntity, ChannelField, ChannelId, list_channels, resolve_channel,
};
use super::color_data::is_two_phase;
use super::flow_path::list_flow_paths;
use super::result_plots::{PlotKind, QuantityView};
use super::solve::SolveOutput;

/// At most this many series by default.
pub const DEFAULT_SERIES_CAP: usize = 6;
/// At most this many anchors (tanks, driven boundaries).
pub const ANCHOR_CAP: usize = 3;
/// At most this many constant-boundary reference lines.
pub const REFERENCE_CAP: usize = 2;
/// A chain is sampled when it holds at least this many candidates.
pub const CHAIN_MIN: usize = 8;
/// Stations sampled along a long chain.
const CHAIN_SAMPLES: usize = 5;
/// A storage node's volume is at least this multiple of the median.
const STORAGE_FACTOR: f64 = 10.0;
/// Relative range at or below which a series counts as constant.
const CONSTANT_REL: f64 = 1e-6;

/// The rule's picks for one view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DefaultSeries {
    /// The series, in drawing order.
    pub series: Vec<ChannelId>,
    /// Constant boundaries drawn as labelled reference lines.
    pub references: Vec<ChannelId>,
    /// The rule as applied, for the legend row's "Auto" note ("Auto: …").
    pub rule: String,
}

impl DefaultSeries {
    pub fn series_keys(&self) -> Vec<String> {
        self.series.iter().map(ChannelId::key).collect()
    }
    pub fn reference_keys(&self) -> Vec<String> {
        self.references.iter().map(ChannelId::key).collect()
    }
}

impl QuantityView {
    /// The element kinds that carry the view's quantity.
    pub fn entities(self) -> &'static [ChannelEntity] {
        match self {
            QuantityView::Pressure | QuantityView::Quality => &[ChannelEntity::Node],
            QuantityView::Temperature => &[ChannelEntity::Node, ChannelEntity::SolidNode],
            QuantityView::MassFlow => &[ChannelEntity::Branch],
        }
    }
}

struct Candidate {
    channel: ChannelId,
    range: f64,
    constant: bool,
    boundary: bool,
}

fn number(p: Option<&Param>) -> Option<f64> {
    match p {
        Some(Param::Value(v)) => Some(*v),
        _ => None,
    }
}

/// JS `Math.round` (ties toward +∞), so 9.5 → 10 as the design's station list
/// expects.
fn round_half_up(x: f64) -> usize {
    (x + 0.5).floor().max(0.0) as usize
}

/// The candidates of `view` in outline order.
fn candidates(config: &NetworkConfig, result: &SolveOutput, view: QuantityView) -> Vec<Candidate> {
    let field = view.field();
    let boundary_nodes: HashSet<&str> = config
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeKind::Boundary)
        .map(|n| n.id.as_str())
        .collect();
    let ambient: HashSet<&str> = config
        .solid_nodes
        .iter()
        .flatten()
        .filter(|s| s.solid_type == SolidKind::Ambient)
        .map(|s| s.id.as_str())
        .collect();
    list_channels(config, Some(result))
        .into_iter()
        .filter(|d| d.channel.field == field && view.entities().contains(&d.channel.entity))
        .filter_map(|d| {
            let Some(ChannelData::Series { values, .. }) =
                resolve_channel(Some(result), &d.channel)
            else {
                return None;
            };
            if values.is_empty() {
                return None;
            }
            let (lo, hi) = values
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                    (a.min(*v), b.max(*v))
                });
            let range = hi - lo;
            let scale = lo.abs().max(hi.abs());
            let id = d.channel.id.as_str();
            let boundary = match d.channel.entity {
                ChannelEntity::Node => boundary_nodes.contains(id),
                ChannelEntity::SolidNode => ambient.contains(id),
                _ => false,
            };
            Some(Candidate {
                constant: range <= CONSTANT_REL * scale,
                range,
                boundary,
                channel: d.channel,
            })
        })
        .collect()
}

/// The storage nodes of `config` (tanks, plenums, chambers): the internal
/// nodes whose volume is at least 10 × the median internal-node volume,
/// largest first.  The canvas gives their labels the boundaries' priority.
pub fn storage_nodes(config: &NetworkConfig) -> Vec<String> {
    let internal: Vec<(&str, f64)> = config
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeKind::Internal)
        .filter_map(|n| number(n.volume.as_ref()).map(|v| (n.id.as_str(), v)))
        .filter(|(_, v)| v.is_finite() && *v > 0.0)
        .collect();
    let mut volumes: Vec<f64> = internal.iter().map(|(_, v)| *v).collect();
    volumes.sort_by(f64::total_cmp);
    let mut out: Vec<String> = Vec::new();
    if let Some(&median) = volumes.get(volumes.len() / 2) {
        let median = if volumes.len().is_multiple_of(2) && volumes.len() >= 2 {
            (volumes[volumes.len() / 2 - 1] + median) / 2.0
        } else {
            median
        };
        let mut storage: Vec<(&str, f64)> = internal
            .iter()
            .copied()
            .filter(|(_, v)| *v >= STORAGE_FACTOR * median)
            .collect();
        // Largest first; the sort is stable, so equal volumes keep outline order.
        storage.sort_by(|a, b| b.1.total_cmp(&a.1));
        out.extend(storage.into_iter().map(|(id, _)| id.to_string()));
    }
    out
}

/// Storage nodes (largest volume first), then driven boundaries.
fn anchor_nodes(config: &NetworkConfig, result: &SolveOutput) -> Vec<String> {
    let mut out = storage_nodes(config);
    // Driven boundaries: a boundary whose pressure or temperature moves.
    for n in config
        .nodes
        .iter()
        .filter(|n| n.node_type == NodeKind::Boundary)
    {
        let moves = [ChannelField::Pressure, ChannelField::Temperature]
            .into_iter()
            .any(|f| {
                matches!(
                    resolve_channel(Some(result), &ChannelId::new(ChannelEntity::Node, n.id.as_str(), f)),
                    Some(ChannelData::Series { values, .. }) if {
                        let (lo, hi) = values.iter().fold(
                            (f64::INFINITY, f64::NEG_INFINITY),
                            |(a, b), v| (a.min(*v), b.max(*v)),
                        );
                        !values.is_empty() && hi - lo > CONSTANT_REL * lo.abs().max(hi.abs())
                    }
                )
            });
        if moves || n.pressure_schedule.is_some() || n.temperature_schedule.is_some() {
            out.push(n.id.to_string());
        }
    }
    out
}

/// What makes two anchors the same place: a label that reads the same once
/// a trailing parenthetical is dropped ("Chamber" and "Chamber (reacting
/// junction)"), or the same physical position.
struct AnchorIdentity {
    labels: Vec<String>,
    position: Option<[f64; 3]>,
}

impl AnchorIdentity {
    fn of_node(config: &NetworkConfig, id: &str) -> AnchorIdentity {
        let node = config.nodes.iter().find(|n| n.id == id);
        let label = node
            .and_then(|n| n.label.as_deref())
            .filter(|l| !l.trim().is_empty())
            .unwrap_or(id);
        let position = node.and_then(|n| n.position.as_ref()).and_then(|p| {
            Some([
                number(p.x.as_ref())?,
                number(p.y.as_ref())?,
                number(p.z.as_ref())?,
            ])
        });
        AnchorIdentity {
            labels: vec![base_label(label)],
            position,
        }
    }

    fn same_place(&self, other: &AnchorIdentity) -> bool {
        self.labels.iter().any(|l| other.labels.contains(l))
            || matches!((self.position, other.position), (Some(a), Some(b)) if a == b)
    }
}

/// A label without a trailing parenthetical, trimmed and lower-cased.
fn base_label(label: &str) -> String {
    let t = label.trim();
    let t = match t.rfind(" (") {
        Some(i) if t.ends_with(')') => &t[..i],
        _ => t,
    };
    t.trim().to_lowercase()
}

/// The element label of a channel (its id when unlabelled).
fn element_label(config: &NetworkConfig, c: &ChannelId) -> String {
    let label = match c.entity {
        ChannelEntity::Node => config
            .nodes
            .iter()
            .find(|n| n.id == c.id)
            .and_then(|n| n.label.clone()),
        ChannelEntity::Branch => config
            .branches
            .iter()
            .find(|b| b.id == c.id)
            .and_then(|b| b.label.clone()),
        ChannelEntity::SolidNode => config
            .solid_nodes
            .iter()
            .flatten()
            .find(|n| n.id == c.id)
            .and_then(|n| n.label.clone()),
        ChannelEntity::Conductor => None,
        ChannelEntity::Interface => config
            .interfaces
            .iter()
            .flatten()
            .find(|i| i.id == c.id)
            .and_then(|i| i.label.clone()),
        ChannelEntity::Shaft => config
            .shafts
            .iter()
            .flatten()
            .find(|s| s.id == c.id)
            .and_then(|s| s.label.clone()),
        ChannelEntity::Tank => config
            .tanks
            .iter()
            .flatten()
            .find(|t| t.id == c.id)
            .and_then(|t| t.label.clone()),
    };
    label
        .filter(|l| !l.trim().is_empty())
        .unwrap_or_else(|| c.id.clone())
}

/// Solid nodes tied to each fluid node by a convection conductor (first tie
/// in outline order).
fn walls_of(config: &NetworkConfig) -> HashMap<String, String> {
    let solids: HashSet<&str> = config
        .solid_nodes
        .iter()
        .flatten()
        .filter(|s| s.solid_type != SolidKind::Ambient)
        .map(|s| s.id.as_str())
        .collect();
    let fluids: HashSet<&str> = config.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut out = HashMap::new();
    for c in config.conductors.iter().flatten() {
        if !matches!(c.spec, ConductorType::Convection { .. }) {
            continue;
        }
        let (a, b) = (c.from.as_str(), c.to.as_str());
        let pair = if fluids.contains(a) && solids.contains(b) {
            Some((a, b))
        } else if fluids.contains(b) && solids.contains(a) {
            Some((b, a))
        } else {
            None
        };
        if let Some((f, s)) = pair {
            out.entry(f.to_string()).or_insert_with(|| s.to_string());
        }
    }
    out
}

/// The default series of `view` for a transient result (see the module note
/// for the rule).  Empty for a steady result.
pub fn default_series(
    config: &NetworkConfig,
    result: &SolveOutput,
    view: QuantityView,
) -> DefaultSeries {
    let SolveOutput::Transient(_) = result else {
        return DefaultSeries::default();
    };
    let cands = candidates(config, result, view);
    let mut out = DefaultSeries::default();
    for c in cands.iter().filter(|c| c.constant && c.boundary) {
        if out.references.len() < REFERENCE_CAP {
            out.references.push(c.channel.clone());
        }
    }
    let usable: Vec<&Candidate> = cands.iter().filter(|c| !c.constant).collect();
    let find = |entity: ChannelEntity, id: &str| -> Option<&ChannelId> {
        usable
            .iter()
            .find(|c| c.channel.entity == entity && c.channel.id == id)
            .map(|c| &c.channel)
    };
    let mut picked: Vec<ChannelId> = Vec::new();
    let push = |c: &ChannelId, picked: &mut Vec<ChannelId>| -> bool {
        if picked.len() < DEFAULT_SERIES_CAP && !picked.contains(c) {
            picked.push(c.clone());
            true
        } else {
            false
        }
    };
    let mut parts: Vec<String> = Vec::new();

    // 2. anchors, one per place: a second anchor named like a first, or at
    // the same physical position, would only draw a look-alike line
    let anchors = anchor_nodes(config, result);
    let mut n_anchor = 0;
    let mut seen: Vec<AnchorIdentity> = Vec::new();
    for a in &anchors {
        if n_anchor >= ANCHOR_CAP {
            break;
        }
        let identity = AnchorIdentity::of_node(config, a);
        if seen.iter().any(|s| s.same_place(&identity)) {
            continue;
        }
        let hit: Option<ChannelId> = if view == QuantityView::MassFlow {
            config
                .branches
                .iter()
                .filter(|b| &b.from == a || &b.to == a)
                .find_map(|b| find(ChannelEntity::Branch, b.id.as_str()).cloned())
        } else {
            find(ChannelEntity::Node, a).cloned()
        };
        // For mass flow the line is a branch: its own name must be new too.
        let hit_label = hit
            .as_ref()
            .filter(|c| c.entity == ChannelEntity::Branch)
            .map(|c| base_label(&element_label(config, c)));
        if hit_label
            .as_ref()
            .is_some_and(|l| seen.iter().any(|s| s.labels.contains(l)))
        {
            continue;
        }
        if let Some(c) = hit
            && push(&c, &mut picked)
        {
            n_anchor += 1;
            let mut identity = identity;
            identity.labels.extend(hit_label);
            seen.push(identity);
        }
    }
    if n_anchor > 0 {
        parts.push(if n_anchor == 1 {
            "the tank or driven boundary".into()
        } else {
            format!("{n_anchor} tanks and driven boundaries")
        });
    }

    // 3. the longest chain
    let paths = list_flow_paths(Some(config), Some(result), None, None);
    let longest = paths
        .iter()
        .enumerate()
        .max_by(|(ia, a), (ib, b)| a.stations.len().cmp(&b.stations.len()).then(ib.cmp(ia)))
        .map(|(_, p)| p);
    let mut sampled = false;
    if let Some(path) = longest {
        let chain: Vec<ChannelId> = match view {
            QuantityView::MassFlow => path
                .segments
                .iter()
                .filter_map(|s| find(ChannelEntity::Branch, &s.branch_id).cloned())
                .collect(),
            QuantityView::Temperature => {
                let walls = walls_of(config);
                let wall_chain: Vec<ChannelId> = path
                    .stations
                    .iter()
                    .filter_map(|s| walls.get(&s.node_id))
                    .filter_map(|w| find(ChannelEntity::SolidNode, w).cloned())
                    .collect();
                if wall_chain.len() >= CHAIN_MIN {
                    wall_chain
                } else {
                    path.stations
                        .iter()
                        .filter_map(|s| find(ChannelEntity::Node, &s.node_id).cloned())
                        .collect()
                }
            }
            _ => path
                .stations
                .iter()
                .filter_map(|s| find(ChannelEntity::Node, &s.node_id).cloned())
                .collect(),
        };
        let n = chain.len();
        if n >= CHAIN_MIN {
            let mut taken = 0;
            for k in 0..CHAIN_SAMPLES {
                let i = round_half_up(k as f64 * (n - 1) as f64 / (CHAIN_SAMPLES - 1) as f64);
                if push(&chain[i.min(n - 1)], &mut picked) {
                    taken += 1;
                }
            }
            if taken > 0 {
                sampled = true;
                parts.push(format!(
                    "{taken} stations evenly spaced along {}",
                    path.label
                ));
            }
        }
    }

    // 4. fill by range
    if !sampled {
        let mut by_range: Vec<(usize, &Candidate)> = usable.iter().copied().enumerate().collect();
        by_range.sort_by(|(ia, a), (ib, b)| b.range.total_cmp(&a.range).then(ia.cmp(ib)));
        let before = picked.len();
        for (_, c) in by_range {
            push(&c.channel, &mut picked);
        }
        if picked.len() > before {
            parts.push("the largest ranges over the run".into());
        }
    }

    out.series = picked;
    out.rule = if parts.is_empty() {
        "Auto: nothing in this view changes during the run".into()
    } else {
        format!("Auto: {}", parts.join(", then "))
    };
    out
}

/// The quantity views a result offers, in chip order: Pressure, Temperature,
/// Mass flow, and Quality only when the result is two-phase.  Empty for a
/// steady result.
pub fn quantity_views(result: &SolveOutput) -> Vec<QuantityView> {
    let SolveOutput::Transient(t) = result else {
        return Vec::new();
    };
    let mut out = vec![QuantityView::Pressure, QuantityView::Temperature];
    if !t.branches.is_empty() {
        out.push(QuantityView::MassFlow);
    }
    if is_two_phase(result) {
        out.push(QuantityView::Quality);
    }
    out
}

/// The view a transient result opens on: Pressure, unless the run is a
/// thermal transient — its temperatures swing relatively more than its
/// pressures (largest relative range, (max − min) / max |v|, over the
/// non-constant candidates of each view) and it has walls (solid nodes tied
/// to the fluid by convection), as in a chilldown.
pub fn opening_view(config: &NetworkConfig, result: &SolveOutput) -> QuantityView {
    let rel = |view: QuantityView| -> f64 {
        candidates(config, result, view)
            .iter()
            .filter(|c| !c.constant)
            .filter_map(|c| {
                let s = match resolve_channel(Some(result), &c.channel) {
                    Some(ChannelData::Series { values, .. }) => {
                        values.iter().fold(0.0_f64, |m, v| m.max(v.abs()))
                    }
                    _ => return None,
                };
                (s > 0.0).then_some(c.range / s)
            })
            .fold(0.0_f64, f64::max)
    };
    if !walls_of(config).is_empty() && rel(QuantityView::Temperature) > rel(QuantityView::Pressure)
    {
        QuantityView::Temperature
    } else {
        QuantityView::Pressure
    }
}

/// The rule text of the profile view drawing `q`.
pub fn profile_rule(q: QuantityView) -> String {
    let what = match q {
        QuantityView::MassFlow => "branch mass flow",
        QuantityView::Pressure => "node pressure",
        QuantityView::Temperature => "node temperature",
        QuantityView::Quality => "node vapor quality",
    };
    format!(
        "Auto: {what} along the main flow path (the most throughput, then the most \
         stations)"
    )
}

/// The views a result offers, in chip order: its quantity views, then the
/// profile.
pub fn result_view_kinds(result: &SolveOutput) -> Vec<PlotKind> {
    quantity_views(result)
        .into_iter()
        .map(PlotKind::Quantity)
        .chain(std::iter::once(PlotKind::Profile))
        .collect()
}

/// The quantities a profile can draw for this result: pressure and
/// temperature, mass flow when there are branches, quality when the result
/// is two-phase.
pub fn profile_quantities(result: &SolveOutput) -> Vec<QuantityView> {
    let mut out = vec![QuantityView::Pressure, QuantityView::Temperature];
    let has_branches = match result {
        SolveOutput::Steady(s) => !s.branches.is_empty(),
        SolveOutput::Transient(t) => !t.branches.is_empty(),
    };
    if has_branches {
        out.push(QuantityView::MassFlow);
    }
    if is_two_phase(result) {
        out.push(QuantityView::Quality);
    }
    out
}

/// The profile's channels: `q` of every element on the flow path `path_id`
/// (the main path when `None`: [`list_flow_paths`]' first, the most
/// throughput, then the most stations), in flow order; nodes for pressure,
/// temperature and quality, branches for mass flow.  Without a path (no
/// flow), every fluid node's channel.
pub fn profile_channels(
    config: &NetworkConfig,
    result: &SolveOutput,
    q: QuantityView,
    path_id: Option<&str>,
) -> Vec<String> {
    let field = q.field();
    let entity = if q == QuantityView::MassFlow {
        ChannelEntity::Branch
    } else {
        ChannelEntity::Node
    };
    let inventory: Vec<_> = list_channels(config, Some(result))
        .into_iter()
        .filter(|d| d.channel.entity == entity && d.channel.field == field)
        .collect();
    let paths = list_flow_paths(Some(config), Some(result), None, None);
    let Some(path) = super::flow_path::resolve_flow_path(&paths, path_id) else {
        return inventory.into_iter().map(|d| d.key).collect();
    };
    let ids: Vec<&str> = if entity == ChannelEntity::Branch {
        path.segments.iter().map(|s| s.branch_id.as_str()).collect()
    } else {
        path.stations.iter().map(|s| s.node_id.as_str()).collect()
    };
    ids.iter()
        .filter_map(|id| inventory.iter().find(|d| d.channel.id == *id))
        .map(|d| d.key.clone())
        .collect()
}

/// What a plot draws: its series keys, the reference lines, and the rule text
/// for a view that follows the rule.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ViewChannels {
    pub series: Vec<String>,
    pub references: Vec<String>,
    pub rule: Option<String>,
}

/// Resolve a plot's channels against the displayed result: an `auto` view
/// takes the rule's picks, every other plot its own list.  A quantity view
/// keeps its reference lines after an edit (they are context, not picks).
pub fn view_channels(
    plot: &super::result_plots::ResultPlot,
    config: &NetworkConfig,
    result: &SolveOutput,
) -> ViewChannels {
    match plot.kind {
        PlotKind::Quantity(q) => {
            let d = default_series(config, result, q);
            ViewChannels {
                series: if plot.auto {
                    d.series_keys()
                } else {
                    plot.channels.clone()
                },
                references: d.reference_keys(),
                rule: plot.auto.then_some(d.rule),
            }
        }
        PlotKind::Profile if plot.auto => ViewChannels {
            series: profile_channels(
                config,
                result,
                plot.profile_quantity(),
                plot.path_id.as_deref(),
            ),
            references: Vec::new(),
            rule: Some(profile_rule(plot.profile_quantity())),
        },
        _ => ViewChannels {
            series: plot.channels.clone(),
            ..ViewChannels::default()
        },
    }
}
