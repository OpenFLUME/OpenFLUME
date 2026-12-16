//! Flow paths through a solved network and channel profiles along them (port of
//! `flowPath.ts`).
//!
//! The system profile answers "where is my pressure going?", which needs the
//! network read as a sequence.  That sequence is not in the model: a boundary
//! marks a reservoir but never says inlet or outlet, and a branch's declared
//! `from → to` is only a sign convention.  Direction is a RESULT, so the graph
//! is oriented from the solved `mdot` signs and walked downstream.
//!
//! Handles unbranched chains, tees (one path per outlet), closed circulation
//! loops with a single boundary, and uncoupled chains sharing no fluid link.
//! Reads only the captured config / result handed in.

use std::collections::{HashMap, HashSet};

use openflume_core::geometry::branch_axial_length;
use openflume_core::graph::{
    Adjacency, GraphLink, StationAxisKind, build_adjacency, cumulative_stations, hops_from,
};
use openflume_core::schema::{Branch, FluidNode, NetworkConfig, NodeKind};

use super::channels::{ChannelEntity, ChannelField, ChannelId, field_meta, resolve_channel_at};
use super::provenance::js_str_cmp;
use super::solve::SolveOutput;

/// Below this the flow is noise, not a direction.
const FLOW_EPS: f64 = 1e-12;
/// Candidate paths offered to the picker.
pub const MAX_FLOW_PATHS: usize = 12;
/// Guard against pathological graphs; no shipped model comes close.
const MAX_PATH_STATIONS: usize = 400;

#[derive(Debug, Clone, PartialEq)]
pub struct PathStation {
    pub node_id: String,
    pub label: String,
    /// Coordinate on the path axis (metres, or station index).
    pub station: f64,
    pub boundary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PathSegment {
    pub branch_id: String,
    pub label: String,
    /// Component type, for the glyph.
    pub component: String,
    /// Upstream / downstream node ids IN FLOW ORDER.
    pub from: String,
    pub to: String,
    /// True when flow runs against the branch's declared `from → to`.
    pub reversed: bool,
    pub from_station: f64,
    pub to_station: f64,
    /// Mass flow magnitude in the flow direction (≥ 0).
    pub mdot: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowPathKind {
    /// Boundary to boundary, the usual inlet-to-outlet run.
    Through,
    /// A closed loop that never reaches a second boundary.
    Circuit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowPath {
    /// Stable across re-solves of the same topology, so a selection survives.
    pub id: String,
    pub label: String,
    pub kind: FlowPathKind,
    pub stations: Vec<PathStation>,
    pub segments: Vec<PathSegment>,
    /// Whether `station` coordinates are metres or a bare index.
    pub axis: StationAxisKind,
    pub total: f64,
}

struct Flow {
    from: String,
    to: String,
    reversed: bool,
    magnitude: f64,
}

/// Solved flow direction per branch.  Branches with no resolvable or
/// negligible flow keep their declared sense at zero magnitude, so they can
/// still be walked but never win a junction.
fn orient_branches(
    branches: &[Branch],
    result: Option<&SolveOutput>,
    time_index: Option<usize>,
) -> HashMap<String, Flow> {
    let mut flows = HashMap::new();
    for b in branches {
        let mdot = resolve_channel_at(
            result,
            &ChannelId::new(ChannelEntity::Branch, b.id.as_str(), ChannelField::Mdot),
            time_index,
        )
        .unwrap_or(0.0);
        let reversed = mdot < -FLOW_EPS;
        flows.insert(
            b.id.to_string(),
            Flow {
                from: if reversed {
                    b.to.to_string()
                } else {
                    b.from.to_string()
                },
                to: if reversed {
                    b.from.to_string()
                } else {
                    b.to.to_string()
                },
                reversed,
                magnitude: mdot.abs(),
            },
        );
    }
    flows
}

/// Net mass flow LEAVING `node_id` (positive = a source of fluid).
fn net_outflow(node_id: &str, adj: &Adjacency, flows: &HashMap<String, Flow>) -> f64 {
    hops_from(adj, node_id)
        .iter()
        .filter_map(|hop| flows.get(&hop.edge_id))
        .map(|f| {
            if f.from == node_id {
                f.magnitude
            } else {
                -f.magnitude
            }
        })
        .sum()
}

struct Walk {
    nodes: Vec<String>,
    edges: Vec<String>,
}

struct Step {
    edge_id: String,
    to: String,
    magnitude: f64,
}

/// Hops out of `node_id` that flow downstream, strongest first.
fn downstream(node_id: &str, adj: &Adjacency, flows: &HashMap<String, Flow>) -> Vec<Step> {
    let mut out: Vec<Step> = hops_from(adj, node_id)
        .iter()
        .filter_map(|hop| {
            let f = flows.get(&hop.edge_id)?;
            (f.from == node_id).then(|| Step {
                edge_id: hop.edge_id.clone(),
                to: f.to.clone(),
                magnitude: f.magnitude,
            })
        })
        .collect();
    out.sort_by(|a, b| b.magnitude.total_cmp(&a.magnitude));
    out
}

/// Every downstream walk from `origin` that ends at a sink, strongest branch
/// first at each junction, capped.  The on-path set makes a circulating loop
/// terminate.
fn through_walks(
    origin: &str,
    sinks: &HashSet<String>,
    adj: &Adjacency,
    flows: &HashMap<String, Flow>,
    limit: usize,
) -> Vec<Walk> {
    struct Ctx<'a> {
        sinks: &'a HashSet<String>,
        adj: &'a Adjacency,
        flows: &'a HashMap<String, Flow>,
        limit: usize,
        found: Vec<Walk>,
        nodes: Vec<String>,
        edges: Vec<String>,
        on_path: HashSet<String>,
    }
    fn visit(c: &mut Ctx, node_id: &str) {
        if c.found.len() >= c.limit || c.nodes.len() > MAX_PATH_STATIONS {
            return;
        }
        for step in downstream(node_id, c.adj, c.flows) {
            if c.on_path.contains(&step.to) {
                continue;
            }
            c.nodes.push(step.to.clone());
            c.edges.push(step.edge_id.clone());
            c.on_path.insert(step.to.clone());
            if c.sinks.contains(&step.to) {
                c.found.push(Walk {
                    nodes: c.nodes.clone(),
                    edges: c.edges.clone(),
                });
            } else {
                visit(c, &step.to);
            }
            c.on_path.remove(&step.to);
            c.nodes.pop();
            c.edges.pop();
            if c.found.len() >= c.limit {
                return;
            }
        }
    }
    let mut c = Ctx {
        sinks,
        adj,
        flows,
        limit,
        found: Vec::new(),
        nodes: vec![origin.to_string()],
        edges: Vec::new(),
        on_path: HashSet::from([origin.to_string()]),
    };
    visit(&mut c, origin);
    c.found
}

/// The dominant circulation loop: follow the strongest downstream branch from
/// `origin` until it returns to a node already on the walk, then keep the closed
/// part.  The only way a pumped loop with no second boundary gets a path.
fn circuit_walk(origin: &str, adj: &Adjacency, flows: &HashMap<String, Flow>) -> Option<Walk> {
    let mut nodes = vec![origin.to_string()];
    let mut edges: Vec<String> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::from([(origin.to_string(), 0)]);
    let mut cur = origin.to_string();
    for _ in 0..MAX_PATH_STATIONS {
        let next = downstream(&cur, adj, flows).into_iter().next()?;
        if next.magnitude <= FLOW_EPS {
            return None;
        }
        if let Some(&at) = seen.get(&next.to) {
            let mut n: Vec<String> = nodes[at..].to_vec();
            n.push(next.to.clone());
            return Some(Walk {
                nodes: n,
                edges: edges[at..].to_vec(),
            });
        }
        nodes.push(next.to.clone());
        edges.push(next.edge_id.clone());
        seen.insert(next.to.clone(), nodes.len() - 1);
        cur = next.to;
    }
    None
}

fn node_label(node: Option<&FluidNode>, id: &str) -> String {
    node.and_then(|n| n.label.as_deref())
        .filter(|l| !l.is_empty())
        .unwrap_or(id)
        .to_string()
}

struct Index<'a> {
    node_of: HashMap<&'a str, &'a FluidNode>,
    branch_of: HashMap<&'a str, &'a Branch>,
    flows: HashMap<String, Flow>,
}

fn to_flow_path(walk: &Walk, index: &Index, kind: FlowPathKind) -> Option<FlowPath> {
    if walk.nodes.len() < 2 || walk.edges.is_empty() {
        return None;
    }
    let hop_lengths: Vec<Option<f64>> = walk
        .edges
        .iter()
        .enumerate()
        .map(|(i, edge_id)| {
            let branch = index.branch_of.get(edge_id.as_str())?;
            let a = index
                .node_of
                .get(walk.nodes[i].as_str())
                .and_then(|n| n.position.as_ref());
            let b = index
                .node_of
                .get(walk.nodes[i + 1].as_str())
                .and_then(|n| n.position.as_ref());
            branch_axial_length(branch, a, b)
        })
        .collect();
    let axis = cumulative_stations(&hop_lengths);

    let stations: Vec<PathStation> = walk
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node_id)| {
            let node = index.node_of.get(node_id.as_str()).copied();
            PathStation {
                node_id: node_id.clone(),
                label: node_label(node, node_id),
                station: axis.stations.get(i).copied().unwrap_or(i as f64),
                boundary: node.is_some_and(|n| n.node_type == NodeKind::Boundary),
            }
        })
        .collect();

    let mut segments = Vec::new();
    for (i, edge_id) in walk.edges.iter().enumerate() {
        let branch = index.branch_of.get(edge_id.as_str())?;
        let flow = index.flows.get(edge_id)?;
        segments.push(PathSegment {
            branch_id: edge_id.clone(),
            label: branch
                .label
                .as_deref()
                .filter(|l| !l.is_empty())
                .unwrap_or(branch.id.as_str())
                .to_string(),
            component: branch.component.type_name().to_string(),
            from: walk.nodes[i].clone(),
            to: walk.nodes[i + 1].clone(),
            reversed: flow.reversed,
            from_station: stations[i].station,
            to_station: stations[i + 1].station,
            mdot: flow.magnitude,
        });
    }
    let first = &stations[0];
    let last = &stations[stations.len() - 1];
    Some(FlowPath {
        id: match kind {
            FlowPathKind::Circuit => format!("circuit:{}", first.node_id),
            FlowPathKind::Through => format!(
                "through:{}>{}:{}",
                first.node_id,
                last.node_id,
                walk.edges.join(",")
            ),
        },
        label: match kind {
            FlowPathKind::Circuit => format!("Loop from {}", first.label),
            FlowPathKind::Through => format!("{} → {}", first.label, last.label),
        },
        kind,
        stations,
        segments,
        axis: axis.kind,
        total: axis.total,
    })
}

/// Mass flow the path carries end to end: its narrowest segment.
pub fn path_throughput(path: &FlowPath) -> f64 {
    if path.segments.is_empty() {
        return 0.0;
    }
    path.segments
        .iter()
        .map(|s| s.mdot)
        .fold(f64::INFINITY, f64::min)
}

/// Candidate flow paths through the solved network, best first: most throughput,
/// then the most stations, then id.  Every boundary with net outflow seeds a
/// walk, so a tee contributes one path per outlet.  When nothing reaches a
/// second boundary the dominant circulation loop is offered.  Empty when the
/// result carries no flow.
pub fn list_flow_paths(
    config: Option<&NetworkConfig>,
    result: Option<&SolveOutput>,
    time_index: Option<usize>,
    limit: Option<usize>,
) -> Vec<FlowPath> {
    let Some(config) = config else {
        return Vec::new();
    };
    let (branches, nodes) = (&config.branches, &config.nodes);
    if branches.is_empty() || nodes.is_empty() {
        return Vec::new();
    }
    let limit = limit.unwrap_or(MAX_FLOW_PATHS).max(1);
    let node_of: HashMap<&str, &FluidNode> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let branch_of: HashMap<&str, &Branch> = branches.iter().map(|b| (b.id.as_str(), b)).collect();
    let links: Vec<GraphLink> = branches
        .iter()
        .map(|b| GraphLink::new(b.id.clone(), b.from.clone(), b.to.clone()))
        .collect();
    let adj = build_adjacency(&links);
    let flows = orient_branches(branches, result, time_index);
    let index = Index {
        node_of,
        branch_of,
        flows,
    };

    // Terminals are where mass enters and leaves the network.  Boundaries are
    // the canonical answer, but a blowdown's supply is the INTERNAL tank node
    // that is draining, so fall back to any node with a net imbalance — only as
    // a fallback, otherwise a chain whose nodes all accumulate slightly would
    // seed a path from every one.
    let net: HashMap<&str, f64> = nodes
        .iter()
        .map(|n| {
            (
                n.id.as_str(),
                net_outflow(n.id.as_str(), &adj, &index.flows),
            )
        })
        .collect();
    let pick = |source: bool, boundary_only: bool| -> Vec<String> {
        let mut picked: Vec<&FluidNode> = nodes
            .iter()
            .filter(|n| !boundary_only || n.node_type == NodeKind::Boundary)
            .filter(|n| {
                let v = net.get(n.id.as_str()).copied().unwrap_or(0.0);
                if source { v > FLOW_EPS } else { v < -FLOW_EPS }
            })
            .collect();
        picked.sort_by(|a, b| {
            let av = net.get(a.id.as_str()).copied().unwrap_or(0.0).abs();
            let bv = net.get(b.id.as_str()).copied().unwrap_or(0.0).abs();
            bv.total_cmp(&av)
        });
        picked.into_iter().map(|n| n.id.to_string()).collect()
    };
    let mut sources = pick(true, true);
    if sources.is_empty() {
        sources = pick(true, false);
    }
    let mut sink_ids = pick(false, true);
    if sink_ids.is_empty() {
        sink_ids = pick(false, false);
    }
    let sinks: HashSet<String> = sink_ids.into_iter().collect();

    let mut paths: Vec<FlowPath> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |p: Option<FlowPath>, paths: &mut Vec<FlowPath>| {
        if let Some(p) = p
            && seen.insert(p.id.clone())
        {
            paths.push(p);
        }
    };
    for origin in &sources {
        for walk in through_walks(origin, &sinks, &adj, &index.flows, limit) {
            add(
                to_flow_path(&walk, &index, FlowPathKind::Through),
                &mut paths,
            );
        }
    }
    if paths.is_empty() {
        // No boundary-to-boundary run: the dominant circuit, seeded from the
        // strongest-flowing branch's upstream node.
        let best = branches
            .iter()
            .filter_map(|b| index.flows.get(b.id.as_str()))
            .fold(None::<&Flow>, |best, f| match best {
                Some(b) if b.magnitude >= f.magnitude => Some(b),
                _ => Some(f),
            });
        if let Some(best) = best.filter(|b| b.magnitude > FLOW_EPS)
            && let Some(walk) = circuit_walk(&best.from, &adj, &index.flows)
        {
            add(
                to_flow_path(&walk, &index, FlowPathKind::Circuit),
                &mut paths,
            );
        }
    }
    paths.sort_by(|a, b| {
        // Throughput, not the first segment: paths out of one inlet share their
        // opening run, so the leg taken at the junction is what distinguishes
        // them and the bottleneck is what the path actually carries.
        let (fa, fb) = (path_throughput(a), path_throughput(b));
        if fa != fb {
            return fb.total_cmp(&fa);
        }
        if a.stations.len() != b.stations.len() {
            return b.stations.len().cmp(&a.stations.len());
        }
        js_str_cmp(&a.id, &b.id)
    });
    paths.truncate(limit);
    paths
}

/// The path a freshly opened profile should show.
pub fn default_flow_path(paths: &[FlowPath]) -> Option<&FlowPath> {
    paths.first()
}

/// Re-find a previously chosen path after a re-solve; falls back to the best.
pub fn resolve_flow_path<'a>(paths: &'a [FlowPath], id: Option<&str>) -> Option<&'a FlowPath> {
    id.and_then(|id| paths.iter().find(|p| p.id == id))
        .or_else(|| default_flow_path(paths))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSeries {
    pub field: ChannelField,
    pub entity: ChannelEntity,
    /// Values aligned to the path's stations.  Node fields carry a value AT
    /// each station; branch fields belong to the span BETWEEN stations, so value
    /// i is the segment leaving station i and the last entry repeats it.
    pub values: Vec<Option<f64>>,
    /// Draw as stairs rather than a line.
    pub step: bool,
    /// Element id per sample, so a click on the plot can select it.
    pub ids: Vec<String>,
}

/// Sample one channel field along a path.  Node fields resolve at stations,
/// branch fields over segments.  `None` when the field applies to neither
/// (nothing is fabricated); individual samples are `None` where the result has
/// no finite value.
pub fn sample_path_field(
    path: Option<&FlowPath>,
    result: Option<&SolveOutput>,
    field: ChannelField,
    time_index: Option<usize>,
) -> Option<ProfileSeries> {
    let path = path?;
    if field_meta(ChannelEntity::Node, field).is_some() {
        return Some(ProfileSeries {
            field,
            entity: ChannelEntity::Node,
            values: path
                .stations
                .iter()
                .map(|s| {
                    resolve_channel_at(
                        result,
                        &ChannelId::new(ChannelEntity::Node, &s.node_id, field),
                        time_index,
                    )
                })
                .collect(),
            step: false,
            ids: path.stations.iter().map(|s| s.node_id.clone()).collect(),
        });
    }
    field_meta(ChannelEntity::Branch, field)?;
    let mut values: Vec<Option<f64>> = path
        .segments
        .iter()
        .map(|s| {
            resolve_channel_at(
                result,
                &ChannelId::new(ChannelEntity::Branch, &s.branch_id, field),
                time_index,
            )
        })
        .collect();
    values.push(values.last().copied().flatten());
    let mut ids: Vec<String> = path.segments.iter().map(|s| s.branch_id.clone()).collect();
    ids.push(
        path.segments
            .last()
            .map(|s| s.branch_id.clone())
            .unwrap_or_default(),
    );
    Some(ProfileSeries {
        field,
        entity: ChannelEntity::Branch,
        values,
        step: true,
        ids,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct BreakdownRow {
    pub branch_id: String,
    pub label: String,
    pub component: String,
    /// Signed contribution in the flow direction (a loss is positive).
    pub value: f64,
    /// Share of the total absolute contribution, 0..1.
    pub share: f64,
    pub from_station: f64,
    pub to_station: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PathBreakdown {
    pub field: ChannelField,
    pub rows: Vec<BreakdownRow>,
    pub total: f64,
    pub magnitude: f64,
}

/// Per-component contribution along the path, in path order.  `dP` is reported
/// in the FLOW direction: a branch traversed against its declared sense has its
/// sign flipped, so a loss reads positive everywhere on the path.
pub fn path_breakdown(
    path: Option<&FlowPath>,
    result: Option<&SolveOutput>,
    field: ChannelField,
    time_index: Option<usize>,
) -> Option<PathBreakdown> {
    let path = path.filter(|p| !p.segments.is_empty())?;
    let mut rows = Vec::new();
    let (mut total, mut magnitude) = (0.0, 0.0);
    for s in &path.segments {
        let Some(raw) = resolve_channel_at(
            result,
            &ChannelId::new(ChannelEntity::Branch, &s.branch_id, field),
            time_index,
        ) else {
            continue;
        };
        let value = if s.reversed { -raw } else { raw };
        total += value;
        magnitude += value.abs();
        rows.push(BreakdownRow {
            branch_id: s.branch_id.clone(),
            label: s.label.clone(),
            component: s.component.clone(),
            value,
            share: 0.0,
            from_station: s.from_station,
            to_station: s.to_station,
        });
    }
    if rows.is_empty() {
        return None;
    }
    for r in &mut rows {
        r.share = if magnitude > 0.0 {
            r.value.abs() / magnitude
        } else {
            0.0
        };
    }
    Some(PathBreakdown {
        field,
        rows,
        total,
        magnitude,
    })
}
