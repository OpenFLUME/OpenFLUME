//! UI adapter over the pure topology rules in `openflume_core::topology` — the
//! single source of truth for "what may connect to what".  These wrappers take
//! the full config for call-site convenience; the user-facing error strings are
//! core's.

use openflume_core::schema::{NetworkConfig, NodeId};
use openflume_core::topology as t;
pub use openflume_core::topology::{CONDUCTOR_KINDS, ConductorKind, TopologyModel};

/// Build the topology model once for a config; reuse it on hot paths.
pub fn topology_of(config: &NetworkConfig) -> TopologyModel {
    t::create_topology_model(
        config.nodes.iter().map(|n| n.id.clone()),
        config.solid_nodes.iter().flatten().map(|n| n.id.clone()),
    )
}

pub fn fluid_branch_endpoint_error(
    config: &NetworkConfig,
    from: &str,
    to: &str,
) -> Option<&'static str> {
    t::fluid_branch_endpoint_error(&topology_of(config), from, to)
}

pub fn interface_endpoint_error(
    config: &NetworkConfig,
    from: &str,
    to: &str,
) -> Option<&'static str> {
    t::interface_endpoint_error(&topology_of(config), from, to)
}

pub fn conductor_endpoint_error(
    config: &NetworkConfig,
    kind: ConductorKind,
    from: &str,
    to: &str,
) -> Option<&'static str> {
    t::conductor_endpoint_error(&topology_of(config), kind, from, to)
}

pub fn compatible_conductor_node_ids(
    config: &NetworkConfig,
    kind: ConductorKind,
    opposite: &str,
) -> Vec<String> {
    t::compatible_conductor_node_ids(&topology_of(config), kind, opposite)
        .into_iter()
        .map(NodeId::into_string)
        .collect()
}

pub fn compatible_conductor_kinds(
    config: &NetworkConfig,
    from: &str,
    to: &str,
) -> Vec<ConductorKind> {
    t::compatible_conductor_kinds(&topology_of(config), from, to)
}

pub fn can_start_fluid_branch(config: &NetworkConfig, id: &str) -> bool {
    t::can_start_fluid_branch(&topology_of(config), id)
}

pub fn can_start_conductor(config: &NetworkConfig, kind: ConductorKind, id: &str) -> bool {
    t::can_start_conductor(&topology_of(config), kind, id)
}
