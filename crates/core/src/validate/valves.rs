//! Steady models whose closed valves cut nodes off from every boundary.
//!
//! A closed valve without `leakage` passes no flow (user manual §4.3.6), so
//! the pressure of a node it seals off from every boundary has no steady
//! value: the node's mass balance is a sum of zero flows. A transient fixes
//! it through the node's storage term; a steady solve refuses the model.
//! The rule is [`crate::isolation::cut_off_by_shut_links`], shared with the
//! steady solver, which applies it again to the built components.

use super::issue::ValidationIssue;
use crate::components::valve::shut;
use crate::isolation::{Link, cut_off_by_shut_links};
use crate::schema::{BranchComponent, NodeKind, Param, ResolvedNetworkConfig, SolveMode};

/// How a branch of the persisted model links its endpoint pressures in a
/// steady solve: a `valve` at `position` 0 and a `dynamicCheckValve` at
/// `initialPosition` 0 (its default), either without `leakage`, are shut.
fn steady_link(component: &BranchComponent) -> Link {
    let value = |p: &Param| p.value().unwrap_or(f64::NAN);
    match component {
        BranchComponent::Valve {
            area,
            cd,
            position,
            leakage: None,
            ..
        } if shut(value(cd) * value(area), value(position), None) => Link::Shut,
        BranchComponent::DynamicCheckValve {
            area,
            cd,
            initial_position,
            leakage: None,
            ..
        } if shut(
            value(cd) * value(area),
            initial_position.as_ref().map_or(0.0, value),
            None,
        ) =>
        {
            Link::Shut
        }
        BranchComponent::FlowSource { .. } => Link::Imposed,
        _ => Link::Open,
    }
}

/// The issue for the internal nodes `nodes` that the shut branches
/// `valves` cut off, or `None` when there are none.
pub(crate) fn isolated_nodes_issue(
    nodes: Vec<crate::schema::NodeId>,
    valves: Vec<crate::schema::BranchId>,
) -> Option<ValidationIssue> {
    (!nodes.is_empty()).then_some(ValidationIssue::NodesIsolatedByClosedValves { nodes, valves })
}

/// A steady model in which closed valves cut internal nodes off from every
/// boundary node.  The issue names the nodes and the closed valves that
/// touch them.
pub fn validate_steady_isolation(config: &ResolvedNetworkConfig) -> Vec<ValidationIssue> {
    if config.settings.mode != SolveMode::Steady {
        return Vec::new();
    }
    let index = |id: &str| config.nodes.iter().position(|n| n.id == *id);
    let mut links = Vec::new();
    let mut ends = Vec::new();
    for b in &config.branches {
        let (Some(from), Some(to)) = (index(b.from.as_str()), index(b.to.as_str())) else {
            continue;
        };
        links.push((from, to, steady_link(&b.component)));
        ends.push(b);
    }
    let roots: Vec<usize> = (0..config.nodes.len())
        .filter(|&i| config.nodes[i].node_type == NodeKind::Boundary)
        .collect();
    let cut = cut_off_by_shut_links(config.nodes.len(), &roots, &links);
    let valves = links
        .iter()
        .zip(&ends)
        .filter(|((a, b, l), _)| *l == Link::Shut && (cut.contains(a) || cut.contains(b)))
        .map(|(_, b)| b.id.clone())
        .collect();
    let nodes = cut.iter().map(|&i| config.nodes[i].id.clone()).collect();
    isolated_nodes_issue(nodes, valves).into_iter().collect()
}
