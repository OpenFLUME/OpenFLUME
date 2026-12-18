//! Pure network-topology endpoint rules — the SINGLE SOURCE OF TRUTH for
//! "what may connect to what":
//!
//!   - fluid branches connect two DIFFERENT fluid nodes;
//!   - conduction, radiation, heat-pipe and thermoelectric conductors
//!     connect two thermal (solid/ambient) nodes;
//!   - convection conductors connect exactly one fluid node and one thermal
//!     node;
//!   - self-links are never allowed.
//!
//! The module is deliberately free of UI and full-config dependencies: it
//! operates on a minimal [`TopologyModel`] (two id sets) so both core
//! validation and the UI adapters share one implementation. Error strings
//! are user-facing and part of the UI contract.

use serde::{Deserialize, Serialize};
use std::borrow::Borrow;
use std::collections::HashSet;
use std::fmt;
use std::hash::Hash;

use crate::schema::NodeId;

/// Thermal-conductor kinds (mirrors `Conductor.type.kind` in the schema).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConductorKind {
    Conduction,
    Convection,
    Radiation,
    #[serde(rename = "heatPipe")]
    HeatPipe,
    Thermoelectric,
}

impl ConductorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ConductorKind::Conduction => "conduction",
            ConductorKind::Convection => "convection",
            ConductorKind::Radiation => "radiation",
            ConductorKind::HeatPipe => "heatPipe",
            ConductorKind::Thermoelectric => "thermoelectric",
        }
    }
}

impl fmt::Display for ConductorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// All conductor kinds, in UI display order.
pub const CONDUCTOR_KINDS: [ConductorKind; 5] = [
    ConductorKind::Conduction,
    ConductorKind::Convection,
    ConductorKind::Radiation,
    ConductorKind::HeatPipe,
    ConductorKind::Thermoelectric,
];

/// The rules take a [`NodeId`] or its text; a branch or conductor id does not
/// compile.
///
/// Minimal model shape the rules need: the fluid-node ids and the
/// thermal-node (solid/ambient) ids. The two namespaces are disjoint in any
/// valid network (validation enforces id uniqueness across both).
///
/// Ids are kept in first-insertion order (duplicates dropped, like a JS
/// `Set`) because [`compatible_conductor_node_ids`] reports in that order.
#[derive(Clone, Debug, Default)]
pub struct TopologyModel {
    fluid_order: Vec<NodeId>,
    thermal_order: Vec<NodeId>,
    fluid: HashSet<NodeId>,
    thermal: HashSet<NodeId>,
}

impl TopologyModel {
    /// Fluid-node ids in insertion order.
    pub fn fluid_node_ids(&self) -> &[NodeId] {
        &self.fluid_order
    }

    /// Thermal-node ids in insertion order.
    pub fn thermal_node_ids(&self) -> &[NodeId] {
        &self.thermal_order
    }
}

fn collect_ids<I, S>(ids: I) -> (Vec<NodeId>, HashSet<NodeId>)
where
    I: IntoIterator<Item = S>,
    S: Into<NodeId>,
{
    let mut order = Vec::new();
    let mut set = HashSet::new();
    for id in ids {
        let id: NodeId = id.into();
        if set.insert(id.clone()) {
            order.push(id);
        }
    }
    (order, set)
}

/// Build a [`TopologyModel`] from any id iterables.
pub fn create_topology_model<F, T, S1, S2>(fluid_node_ids: F, thermal_node_ids: T) -> TopologyModel
where
    F: IntoIterator<Item = S1>,
    T: IntoIterator<Item = S2>,
    S1: Into<NodeId>,
    S2: Into<NodeId>,
{
    let (fluid_order, fluid) = collect_ids(fluid_node_ids);
    let (thermal_order, thermal) = collect_ids(thermal_node_ids);
    TopologyModel {
        fluid_order,
        thermal_order,
        fluid,
        thermal,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointClass {
    Fluid,
    Thermal,
    Missing,
}

/// Classify an endpoint id against the model.
pub fn classify_endpoint<Q>(model: &TopologyModel, id: &Q) -> EndpointClass
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    if model.fluid.contains(id) {
        EndpointClass::Fluid
    } else if model.thermal.contains(id) {
        EndpointClass::Thermal
    } else {
        EndpointClass::Missing
    }
}

pub fn is_fluid_node<Q>(model: &TopologyModel, id: &Q) -> bool
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    model.fluid.contains(id)
}

pub fn is_thermal_node<Q>(model: &TopologyModel, id: &Q) -> bool
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    model.thermal.contains(id)
}

/// `None` when a fluid branch may connect `from` → `to`; otherwise the reason.
pub fn fluid_branch_endpoint_error<Q>(
    model: &TopologyModel,
    from: &Q,
    to: &Q,
) -> Option<&'static str>
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    if from == to {
        return Some("A fluid branch requires two different fluid nodes");
    }
    if !is_fluid_node(model, from) || !is_fluid_node(model, to) {
        return Some("Fluid branches can connect only fluid nodes");
    }
    None
}

/// `None` when a moving-boundary interface may join `from` and `to`;
/// otherwise the reason.  An interface separates two fluid volumes, so the
/// rule is the fluid branch's with its own wording.
pub fn interface_endpoint_error<Q>(model: &TopologyModel, from: &Q, to: &Q) -> Option<&'static str>
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    if from == to {
        return Some("An interface requires two different fluid nodes");
    }
    if !is_fluid_node(model, from) || !is_fluid_node(model, to) {
        return Some("Interfaces can connect only fluid nodes");
    }
    None
}

/// `None` when a conductor of `kind` may connect `from` → `to`; otherwise the reason.
pub fn conductor_endpoint_error<Q>(
    model: &TopologyModel,
    kind: ConductorKind,
    from: &Q,
    to: &Q,
) -> Option<&'static str>
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    if from == to {
        return Some("A thermal conductor requires two different nodes");
    }
    let from_fluid = is_fluid_node(model, from);
    let to_fluid = is_fluid_node(model, to);
    let from_thermal = is_thermal_node(model, from);
    let to_thermal = is_thermal_node(model, to);
    if kind == ConductorKind::Convection {
        if !((from_fluid && to_thermal) || (to_fluid && from_thermal)) {
            return Some(
                "Convection requires exactly one fluid node and one solid or ambient node",
            );
        }
        return None;
    }
    if !(from_thermal && to_thermal) {
        return Some(match kind {
            ConductorKind::Conduction => "Conduction requires two solid or ambient nodes",
            ConductorKind::HeatPipe => "A heat pipe requires two solid or ambient nodes",
            ConductorKind::Thermoelectric => {
                "A thermoelectric module requires two solid or ambient nodes"
            }
            ConductorKind::Radiation | ConductorKind::Convection => {
                "Radiation requires two solid or ambient nodes"
            }
        });
    }
    None
}

/// Ids that may serve as the OTHER endpoint of a `kind` conductor started at
/// `opposite_id`. Iteration order: fluid ids first, then thermal ids (the
/// historical UI ordering).
pub fn compatible_conductor_node_ids<Q>(
    model: &TopologyModel,
    kind: ConductorKind,
    opposite_id: &Q,
) -> Vec<NodeId>
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    let mut seen: HashSet<&NodeId> = HashSet::new();
    let mut ids: Vec<NodeId> = Vec::new();
    for id in model.fluid_order.iter().chain(model.thermal_order.iter()) {
        if id.borrow() != opposite_id
            && conductor_endpoint_error(model, kind, opposite_id, id.borrow()).is_none()
            && seen.insert(id)
        {
            ids.push(id.clone());
        }
    }
    ids
}

/// Conductor kinds allowed between two endpoints (subset, in [`CONDUCTOR_KINDS`] order).
pub fn compatible_conductor_kinds<Q>(model: &TopologyModel, from: &Q, to: &Q) -> Vec<ConductorKind>
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    CONDUCTOR_KINDS
        .iter()
        .copied()
        .filter(|kind| conductor_endpoint_error(model, *kind, from, to).is_none())
        .collect()
}

/// May a fluid branch be started (or its endpoint dropped) on `id`?
pub fn can_start_fluid_branch<Q>(model: &TopologyModel, id: &Q) -> bool
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    is_fluid_node(model, id)
}

/// May a `kind` conductor be started (or its endpoint dropped) on `id`?
pub fn can_start_conductor<Q>(model: &TopologyModel, kind: ConductorKind, id: &Q) -> bool
where
    NodeId: Borrow<Q>,
    Q: Hash + Eq + ?Sized,
{
    if kind == ConductorKind::Convection {
        return is_fluid_node(model, id) || is_thermal_node(model, id);
    }
    is_thermal_node(model, id)
}
