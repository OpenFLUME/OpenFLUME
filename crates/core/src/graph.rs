//! Undirected graph primitives over the network's link lists.
//!
//! A 1-D network is a graph, and several features need to walk it: physical
//! geometry derives axial stations along a pipe run (`geometry`), and the Runs
//! view plots results along a flow path. Both used to carry their own
//! adjacency and traversal code; this module is the one implementation.
//!
//! Everything here is pure, allocation-light and defensive: links are plain
//! `{ id, from, to }` records, so callers keep their own payloads indexed by
//! link id rather than threading generics through the traversal. Node ids are
//! user text and are never parsed.
//!
//! Port note: the TS version also skipped links whose `from`/`to` were not
//! strings (untyped JS callers). `GraphLink` fields are always `String`, so
//! that case cannot arise here.

use std::collections::{HashMap, HashSet};

/// A branch or conductor reduced to its endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphLink {
    pub id: String,
    pub from: String,
    pub to: String,
}

impl GraphLink {
    pub fn new(id: impl Into<String>, from: impl Into<String>, to: impl Into<String>) -> Self {
        GraphLink {
            id: id.into(),
            from: from.into(),
            to: to.into(),
        }
    }
}

/// One traversable step out of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hop {
    /// Link crossed by this hop.
    pub edge_id: String,
    /// Node on the far side.
    pub other: String,
    /// True when the hop runs against the link's declared `from → to`.
    pub reversed: bool,
}

/// Node id → hops out of it, in link order. Self-loops are dropped.
pub type Adjacency = HashMap<String, Vec<Hop>>;

/// Undirected adjacency of the given links. A link is skipped when both
/// endpoints are the same node: a self-loop has no far side to travel to, and
/// admitting one would make degree counting lie.
pub fn build_adjacency<'a, I>(links: I) -> Adjacency
where
    I: IntoIterator<Item = &'a GraphLink>,
{
    let mut adj: Adjacency = HashMap::new();
    for link in links {
        if link.from == link.to {
            continue;
        }
        adj.entry(link.from.clone()).or_default().push(Hop {
            edge_id: link.id.clone(),
            other: link.to.clone(),
            reversed: false,
        });
        adj.entry(link.to.clone()).or_default().push(Hop {
            edge_id: link.id.clone(),
            other: link.from.clone(),
            reversed: true,
        });
    }
    adj
}

/// Hops out of `id` (empty when the node carries none).
pub fn hops_from<'a>(adj: &'a Adjacency, id: &str) -> &'a [Hop] {
    adj.get(id).map_or(&[], Vec::as_slice)
}

/// Number of link ends at `id`; parallel links each count.
pub fn degree_of(adj: &Adjacency, id: &str) -> usize {
    adj.get(id).map_or(0, Vec::len)
}

/// Node ids reachable from `start`, in breadth-first discovery order with
/// `start` first. `None` when `start` has no links at all, which callers
/// read as "not part of this graph" rather than as a one-node component.
pub fn connected_component(adj: &Adjacency, start: &str) -> Option<Vec<String>> {
    if !adj.contains_key(start) {
        return None;
    }
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(start.to_string());
    let mut queue = vec![start.to_string()];
    let mut i = 0;
    while i < queue.len() {
        let cur = queue[i].clone();
        for hop in hops_from(adj, &cur) {
            if seen.contains(&hop.other) {
                continue;
            }
            seen.insert(hop.other.clone());
            queue.push(hop.other.clone());
        }
        i += 1;
    }
    Some(queue)
}

/// The two ends of `nodes` when they form ONE unbranched open path: every
/// degree in 1..2 and exactly two nodes of degree 1.
///
/// `None` for anything else — a junction (degree > 2), an isolated node, or
/// a closed cycle (every degree 2, so no ends exist).
pub fn simple_path_endpoints(adj: &Adjacency, nodes: &[String]) -> Option<(String, String)> {
    let mut ends: Vec<&String> = Vec::new();
    for id in nodes {
        let deg = degree_of(adj, id);
        if deg == 0 || deg > 2 {
            return None;
        }
        if deg == 1 {
            ends.push(id);
        }
    }
    if nodes.len() >= 2 && ends.len() == 2 {
        return Some((ends[0].clone(), ends[1].clone()));
    }
    None
}

/// Walk an unbranched path from `origin` to `target`, returning the node ids
/// in order. At each step the only hop that does not go back where we came
/// from is taken, so this is only meaningful on a graph whose interior degrees
/// are 2. `None` when the walk dead-ends or fails to arrive within the
/// graph's size (the guard that stops a cycle spinning forever).
pub fn order_simple_path(adj: &Adjacency, origin: &str, target: &str) -> Option<Vec<String>> {
    let mut ordered = vec![origin.to_string()];
    let mut prev: Option<String> = None;
    let mut cur = origin.to_string();
    while cur != target {
        let next = hops_from(adj, &cur)
            .iter()
            .find(|hop| prev.as_deref() != Some(hop.other.as_str()))?;
        prev = Some(cur);
        cur = next.other.clone();
        ordered.push(cur.clone());
        if ordered.len() > adj.len() + 1 {
            return None;
        }
    }
    Some(ordered)
}

/// The hop from `a` to `b`, or `None` when they are not adjacent.
pub fn hop_between<'a>(adj: &'a Adjacency, a: &str, b: &str) -> Option<&'a Hop> {
    hops_from(adj, a).iter().find(|hop| hop.other == b)
}

/// How a station axis was derived.
///
/// - `Length` — real cumulative distance, in metres.
/// - `Ordinal` — station index, because at least one step had no usable
///   length. Plots must say so on the axis rather than implying
///   a distance the model never supplied (an orifice, a valve
///   or a `flowSource` carries no length at all).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StationAxisKind {
    Length,
    Ordinal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StationAxis {
    /// One coordinate per node, ascending, starting at 0.
    pub stations: Vec<f64>,
    pub kind: StationAxisKind,
    /// Coordinate of the last station (total path length, or hop count).
    pub total: f64,
}

/// Cumulative station coordinates for a path of `hop_lengths.len() + 1` nodes.
///
/// Real distance is used only when EVERY hop has a finite, non-negative
/// length; one unknown hop degrades the whole axis to ordinal, because a
/// mixed axis would place its stations at coordinates that mean nothing. A
/// zero-length path (all hops 0, e.g. co-located stations) is also ordinal:
/// the distance is technically known but useless as an axis.
pub fn cumulative_stations(hop_lengths: &[Option<f64>]) -> StationAxis {
    let usable = hop_lengths
        .iter()
        .all(|len| matches!(len, Some(l) if l.is_finite() && *l >= 0.0));
    if usable {
        let mut stations = vec![0.0];
        let mut acc = 0.0;
        for len in hop_lengths {
            acc += len.expect("checked usable above");
            stations.push(acc);
        }
        if acc > 0.0 {
            return StationAxis {
                stations,
                kind: StationAxisKind::Length,
                total: acc,
            };
        }
    }
    let n = hop_lengths.len();
    let stations: Vec<f64> = (0..=n).map(|i| i as f64).collect();
    StationAxis {
        stations,
        kind: StationAxisKind::Ordinal,
        total: n as f64,
    }
}
