//! Physical-geometry helpers — canvas `x`/`y` are pixels and are never
//! consulted here. Optional `position {x,y,z}` (metres, z-up) on fluid and
//! solid nodes can fill unset pipe `elevationChange` and convection
//! `axialPosition` / `segmentLength` when the connected pipe graph is a
//! unique simple path. Explicit numbers and `{ expr }` bindings always win.
//!
//! Port of `geometry.ts`. The TypeScript legacy top-level node `z` is folded
//! into `position.z` by the decoder, so only `position` is consulted here.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::graph::{
    Adjacency, GraphLink, build_adjacency, connected_component, hop_between, hops_from,
    order_simple_path, simple_path_endpoints,
};
use crate::schema::{
    Branch, BranchComponent, Conductor, ConductorType, FluidNode, NetworkConfig, NodeKind, Param,
    PhysicalPosition, SolidNode,
};

/// A physical position with only its finite axes set.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResolvedPhysicalPosition {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub z: Option<f64>,
}

/// Branch types whose unset `elevationChange` is derived from node z. A
/// superset of the pipe types: microfluidic channels carry hydrostatic head
/// but do not join the pipe-path graph used for convection stations.
fn is_elevation_type(component: &BranchComponent) -> bool {
    matches!(
        component,
        BranchComponent::Pipe { .. }
            | BranchComponent::HeatedPipe { .. }
            | BranchComponent::RectChannel { .. }
            | BranchComponent::CapillaryChannel { .. }
    )
}

fn is_pipe_type(component: &BranchComponent) -> bool {
    matches!(
        component,
        BranchComponent::Pipe { .. } | BranchComponent::HeatedPipe { .. }
    )
}

fn finite_param(value: Option<&Param>) -> Option<f64> {
    match value {
        Some(Param::Value(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn finite_opt(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

/// The authored `length` of a component that has one.
fn component_length(component: &BranchComponent) -> Option<&Param> {
    match component {
        BranchComponent::Pipe { length, .. }
        | BranchComponent::HeatedPipe { length, .. }
        | BranchComponent::RectChannel { length, .. }
        | BranchComponent::CapillaryChannel { length, .. } => Some(length),
        _ => None,
    }
}

fn elevation_change_mut(component: &mut BranchComponent) -> Option<&mut Option<Param>> {
    match component {
        BranchComponent::Pipe {
            elevation_change, ..
        }
        | BranchComponent::HeatedPipe {
            elevation_change, ..
        }
        | BranchComponent::RectChannel {
            elevation_change, ..
        }
        | BranchComponent::CapillaryChannel {
            elevation_change, ..
        } => Some(elevation_change),
        _ => None,
    }
}

fn elevation_change(component: &BranchComponent) -> Option<&Param> {
    match component {
        BranchComponent::Pipe {
            elevation_change, ..
        }
        | BranchComponent::HeatedPipe {
            elevation_change, ..
        }
        | BranchComponent::RectChannel {
            elevation_change, ..
        }
        | BranchComponent::CapillaryChannel {
            elevation_change, ..
        } => elevation_change.as_ref(),
        _ => None,
    }
}

/// The finite axes of a node's physical position, or `None` when it has none.
pub fn physical_position(position: Option<&PhysicalPosition>) -> Option<ResolvedPhysicalPosition> {
    let position = position?;
    let x = finite_param(position.x.as_ref());
    let y = finite_param(position.y.as_ref());
    let z = finite_param(position.z.as_ref());
    if x.is_none() && y.is_none() && z.is_none() {
        return None;
    }
    Some(ResolvedPhysicalPosition { x, y, z })
}

/// `Math.hypot(a, b, c)` as V8 computes it: scale by the largest magnitude and
/// sum the squares with Kahan compensation, so the last ulp matches.
fn js_hypot3(a: f64, b: f64, c: f64) -> f64 {
    let v = [a.abs(), b.abs(), c.abs()];
    if v.iter().any(|x| x.is_infinite()) {
        return f64::INFINITY;
    }
    if v.iter().any(|x| x.is_nan()) {
        return f64::NAN;
    }
    let max = v.iter().copied().fold(0.0, f64::max);
    if max == 0.0 {
        return 0.0;
    }
    let (mut sum, mut compensation) = (0.0_f64, 0.0_f64);
    for x in v {
        let n = x / max;
        let summand = n * n - compensation;
        let preliminary = sum + summand;
        compensation = (preliminary - sum) - summand;
        sum = preliminary;
    }
    sum.sqrt() * max
}

fn euclidean(a: &ResolvedPhysicalPosition, b: &ResolvedPhysicalPosition) -> f64 {
    let dx = a.x.unwrap_or(0.0) - b.x.unwrap_or(0.0);
    let dy = a.y.unwrap_or(0.0) - b.y.unwrap_or(0.0);
    let dz = a.z.unwrap_or(0.0) - b.z.unwrap_or(0.0);
    js_hypot3(dx, dy, dz)
}

fn node_x(node: Option<&FluidNode>) -> Option<f64> {
    physical_position(node.and_then(|n| n.position.as_ref())).and_then(|p| finite_opt(p.x))
}

fn pick_origin(
    endpoints: &(String, String),
    node_of: &HashMap<&str, &FluidNode>,
) -> Option<String> {
    let boundaries: Vec<&String> = [&endpoints.0, &endpoints.1]
        .into_iter()
        .filter(|id| {
            node_of
                .get(id.as_str())
                .is_some_and(|n| n.node_type == NodeKind::Boundary)
        })
        .collect();
    if boundaries.len() == 1 {
        return Some(boundaries[0].clone());
    }
    if boundaries.len() != 2 {
        return None;
    }
    let with_x: Vec<(&String, f64)> = boundaries
        .iter()
        .filter_map(|id| node_x(node_of.get(id.as_str()).copied()).map(|x| (*id, x)))
        .collect();
    if with_x.len() == 1 {
        return Some(with_x[0].0.clone());
    }
    if with_x.len() == 2 {
        let (id0, x0) = with_x[0];
        let (id1, x1) = with_x[1];
        if x0 != x1 {
            return Some(if x0 < x1 { id0.clone() } else { id1.clone() });
        }
    }
    None
}

/// Axial length of one branch, in metres: its authored `length` when the
/// component carries one, else the straight-line distance between its
/// endpoints' physical positions.
///
/// `None` when neither is available — a formula-bound length (resolved later,
/// against the static model) or a component with no length at all (orifice,
/// valve, `flowSource`). Callers must treat that as "no distance axis for this
/// step" rather than substituting zero.
pub fn branch_axial_length(
    branch: &Branch,
    from: Option<&PhysicalPosition>,
    to: Option<&PhysicalPosition>,
) -> Option<f64> {
    let length = component_length(&branch.component);
    if let Some(stored) = finite_param(length)
        && stored >= 0.0
    {
        return Some(stored);
    }
    if length.is_some_and(Param::is_expr) {
        return None;
    }
    let a = physical_position(from)?;
    let b = physical_position(to)?;
    Some(euclidean(&a, &b))
}

struct PathStations {
    origin: String,
    stations: HashMap<String, f64>,
    /// Hop length keyed by the ordered node pair, stored in both directions.
    hops: HashMap<(String, String), f64>,
}

struct GeometryIndex<'a> {
    node_of: HashMap<&'a str, &'a FluidNode>,
    solid_of: HashMap<&'a str, &'a SolidNode>,
    fluid_ids: HashSet<&'a str>,
    /// Pipe subgraph only: derived geometry is a property of the pipe run.
    graph: Adjacency,
    branch_of: HashMap<&'a str, &'a Branch>,
    /// `None` entry = the component is not a unique simple path.
    path_by_fluid: HashMap<String, Option<std::rc::Rc<PathStations>>>,
}

impl<'a> GeometryIndex<'a> {
    fn new(config: &'a NetworkConfig) -> Self {
        let pipes: Vec<&Branch> = config
            .branches
            .iter()
            .filter(|b| is_pipe_type(&b.component))
            .collect();
        let links: Vec<GraphLink> = pipes
            .iter()
            .map(|b| GraphLink::new(b.id.as_str(), b.from.as_str(), b.to.as_str()))
            .collect();
        GeometryIndex {
            node_of: config.nodes.iter().map(|n| (n.id.as_str(), n)).collect(),
            solid_of: config
                .solid_nodes
                .iter()
                .flatten()
                .map(|s| (s.id.as_str(), s))
                .collect(),
            fluid_ids: config.nodes.iter().map(|n| n.id.as_str()).collect(),
            graph: build_adjacency(&links),
            branch_of: pipes.iter().map(|b| (b.id.as_str(), *b)).collect(),
            path_by_fluid: HashMap::new(),
        }
    }

    fn path_stations_for(&mut self, fluid_id: &str) -> Option<std::rc::Rc<PathStations>> {
        if let Some(cached) = self.path_by_fluid.get(fluid_id) {
            return cached.clone();
        }
        let component = connected_component(&self.graph, fluid_id)?;
        let path = self.compute_path(&component).map(std::rc::Rc::new);
        for id in component {
            self.path_by_fluid.insert(id, path.clone());
        }
        path
    }

    fn compute_path(&self, component: &[String]) -> Option<PathStations> {
        let ends = simple_path_endpoints(&self.graph, component)?;
        let origin = pick_origin(&ends, &self.node_of)?;
        let other = if ends.0 == origin {
            ends.1.clone()
        } else {
            ends.0.clone()
        };
        let ordered = order_simple_path(&self.graph, &origin, &other)?;
        let mut stations = HashMap::new();
        stations.insert(ordered[0].clone(), 0.0);
        let mut hops = HashMap::new();
        for i in 1..ordered.len() {
            let a = &ordered[i - 1];
            let b = &ordered[i];
            let hop = hop_between(&self.graph, a, b)?;
            let branch = self.branch_of.get(hop.edge_id.as_str())?;
            let length = branch_axial_length(
                branch,
                self.node_of
                    .get(a.as_str())
                    .and_then(|n| n.position.as_ref()),
                self.node_of
                    .get(b.as_str())
                    .and_then(|n| n.position.as_ref()),
            )?;
            hops.insert((a.clone(), b.clone()), length);
            hops.insert((b.clone(), a.clone()), length);
            let at_a = stations[a];
            stations.insert(b.clone(), at_a + length);
        }
        Some(PathStations {
            origin,
            stations,
            hops,
        })
    }

    fn fluid_and_solid(&self, conductor: &Conductor) -> Option<(&'a str, Option<&'a SolidNode>)> {
        let a_fluid = self.fluid_ids.get(conductor.from.as_str()).copied();
        let b_fluid = self.fluid_ids.get(conductor.to.as_str()).copied();
        if a_fluid.is_some() == b_fluid.is_some() {
            return None;
        }
        let (fluid_id, solid_id) = match a_fluid {
            Some(f) => (f, conductor.to.as_str()),
            None => (b_fluid?, conductor.from.as_str()),
        };
        Some((fluid_id, self.solid_of.get(solid_id).copied()))
    }

    fn derived_convection_geometry(&mut self, conductor: &Conductor) -> Option<DerivedConvection> {
        let (fluid_id, solid) = self.fluid_and_solid(conductor)?;
        let path = self.path_stations_for(fluid_id)?;

        let origin_x = node_x(self.node_of.get(path.origin.as_str()).copied());
        let solid_x = solid
            .and_then(|s| physical_position(s.position.as_ref()))
            .and_then(|p| p.x);
        let axial_position = match (finite_opt(solid_x), finite_opt(origin_x)) {
            (Some(sx), Some(ox)) => Some(sx - ox),
            _ => path.stations.get(fluid_id).copied(),
        };

        let hops = hops_from(&self.graph, fluid_id);
        let lengths: Vec<f64> = hops
            .iter()
            .filter_map(|h| {
                path.hops
                    .get(&(fluid_id.to_string(), h.other.clone()))
                    .copied()
            })
            .collect();
        let mut segment_length = None;
        if lengths.len() == 1 || (lengths.len() == 2 && lengths[0] == lengths[1]) {
            segment_length = Some(lengths[0]);
        } else if lengths.len() == 2
            && let Some(here) = path.stations.get(fluid_id).copied()
        {
            let downstream: Vec<f64> = hops
                .iter()
                .filter_map(|h| path.stations.get(&h.other).copied())
                .filter(|s| *s > here)
                .collect();
            if downstream.len() == 1 {
                segment_length = Some(downstream[0] - here);
            }
        }
        Some(DerivedConvection {
            axial_position,
            segment_length,
        })
    }
}

struct DerivedConvection {
    axial_position: Option<f64>,
    segment_length: Option<f64>,
}

fn elevation_from_positions(branch: &Branch, node_of: &HashMap<&str, &FluidNode>) -> Option<f64> {
    if !is_elevation_type(&branch.component) {
        return None;
    }
    let z_of = |id: &str| {
        physical_position(node_of.get(id).and_then(|n| n.position.as_ref()))
            .and_then(|p| finite_opt(p.z))
    };
    let from_z = z_of(branch.from.as_str())?;
    let to_z = z_of(branch.to.as_str())?;
    Some(to_z - from_z)
}

/// Preview the path-derived axial station for one convection conductor.
pub fn derived_axial_position(config: &NetworkConfig, conductor_id: &str) -> Option<f64> {
    let conductor = config
        .conductors
        .iter()
        .flatten()
        .find(|c| c.id == conductor_id)?;
    if !matches!(conductor.spec, ConductorType::Convection { .. }) {
        return None;
    }
    GeometryIndex::new(config)
        .derived_convection_geometry(conductor)?
        .axial_position
}

/// Fill unset elevationChange / axialPosition / segmentLength from physical
/// node positions when the pipe graph is a unique path. Returns the input
/// unchanged (borrowed, the Rust form of "same reference") when nothing is
/// derived.
pub fn with_derived_geometry(config: &NetworkConfig) -> Cow<'_, NetworkConfig> {
    let mut index = GeometryIndex::new(config);

    let mut elev_by_branch: HashMap<&str, f64> = HashMap::new();
    for branch in &config.branches {
        if !is_elevation_type(&branch.component) {
            continue;
        }
        let current = elevation_change(&branch.component);
        if current.is_some_and(Param::is_expr) || finite_param(current).is_some() {
            continue;
        }
        let Some(derived) = elevation_from_positions(branch, &index.node_of) else {
            continue;
        };
        elev_by_branch.insert(branch.id.as_str(), derived);
    }

    let mut axial_by_cond: HashMap<&str, f64> = HashMap::new();
    let mut seg_by_cond: HashMap<&str, f64> = HashMap::new();
    for conductor in config.conductors.iter().flatten() {
        let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &conductor.spec
        else {
            continue;
        };
        let needs_axial = corr.axial_position.is_none();
        let needs_segment =
            corr.model == crate::schema::CorrelationModel::TtWf && corr.segment_length.is_none();
        if !needs_axial && !needs_segment {
            continue;
        }
        let Some(derived) = index.derived_convection_geometry(conductor) else {
            continue;
        };
        if needs_axial
            && let Some(z) = derived.axial_position
            && z >= 0.0
        {
            axial_by_cond.insert(conductor.id.as_str(), z);
        }
        if needs_segment
            && let Some(dz) = derived.segment_length
            && dz > 0.0
        {
            seg_by_cond.insert(conductor.id.as_str(), dz);
        }
    }

    if elev_by_branch.is_empty() && axial_by_cond.is_empty() && seg_by_cond.is_empty() {
        return Cow::Borrowed(config);
    }

    let mut next = config.clone();
    for branch in &mut next.branches {
        let Some(elev) = elev_by_branch.get(branch.id.as_str()) else {
            continue;
        };
        if let Some(slot) = elevation_change_mut(&mut branch.component) {
            *slot = Some(Param::Value(*elev));
        }
    }
    for conductor in next.conductors.iter_mut().flatten() {
        let ConductorType::Convection {
            correlation: Some(corr),
            ..
        } = &mut conductor.spec
        else {
            continue;
        };
        if let Some(axial) = axial_by_cond.get(conductor.id.as_str()) {
            corr.axial_position = Some(Param::Value(*axial));
        }
        if let Some(seg) = seg_by_cond.get(conductor.id.as_str()) {
            corr.segment_length = Some(Param::Value(*seg));
        }
    }
    Cow::Owned(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Math.hypot(a, b, c)` results of V8 (`[a, b, c, hypot]`, generated with
    /// node on a deterministic corpus spanning six decades): bit-identical.
    #[test]
    fn hypot3_is_bit_identical_to_v8_math_hypot() {
        let cases: Vec<[f64; 4]> =
            serde_json::from_str(include_str!("../tests/golden/hypot3_cases.json")).unwrap();
        assert_eq!(cases.len(), 40);
        for [a, b, c, want] in cases {
            assert_eq!(
                js_hypot3(a, b, c).to_bits(),
                want.to_bits(),
                "hypot({a}, {b}, {c})"
            );
        }
        assert_eq!(js_hypot3(0.0, 0.0, 0.0), 0.0);
        assert_eq!(js_hypot3(3.0, 4.0, 0.0), 5.0);
    }
}
