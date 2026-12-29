//! Result values for the canvas selection: inspect mode and the "Selected
//! properties" panel.

use openflume_core::schema::{NetworkConfig, NodeId};

use super::channels::{ChannelDescriptor, ChannelEntity, list_channels};
use super::selection::Selection;
use super::solve::SolveOutput;

/// Inspect mode needs a converged run (a transient needs ≥ 2 samples).
pub fn has_inspectable_result(result: Option<&SolveOutput>) -> bool {
    match result {
        Some(SolveOutput::Steady(r)) => r.converged,
        Some(SolveOutput::Transient(r)) => r.converged && r.times.len() >= 2,
        None => false,
    }
}

/// The canvas selection's nodes (it holds node ids only: a branch or a
/// conductor with the same id is another element).
fn inferred_items(config: &NetworkConfig, ids: &[NodeId]) -> Vec<(ChannelEntity, String)> {
    let mut items = Vec::new();
    for id in ids {
        if config.nodes.iter().any(|n| &n.id == id) {
            items.push((ChannelEntity::Node, id.to_string()));
        }
        if config.solid_nodes.iter().flatten().any(|n| &n.id == id) {
            items.push((ChannelEntity::SolidNode, id.to_string()));
        }
    }
    items
}

/// All result channels belonging to the current selection.
pub fn channels_for_selection(
    config: &NetworkConfig,
    result: Option<&SolveOutput>,
    selection: &Selection,
    canvas_selection: &[NodeId],
) -> Vec<ChannelDescriptor> {
    if result.is_none() {
        return Vec::new();
    }
    channels_for_selection_in(
        &list_channels(config, result),
        config,
        selection,
        canvas_selection,
    )
}

/// [`channels_for_selection`] over an inventory already listed for `config`
/// and the result (`list_channels`), as the inspector keeps it between
/// frames.
pub fn channels_for_selection_in(
    inventory: &[ChannelDescriptor],
    config: &NetworkConfig,
    selection: &Selection,
    canvas_selection: &[NodeId],
) -> Vec<ChannelDescriptor> {
    let items: Vec<(ChannelEntity, String)> = match selection {
        Selection::Multi(items) => items
            .iter()
            .map(|i| {
                use super::selection::MultiItem as M;
                match i {
                    M::Node(id) => (ChannelEntity::Node, id.to_string()),
                    M::Branch(id) => (ChannelEntity::Branch, id.to_string()),
                    M::SolidNode(id) => (ChannelEntity::SolidNode, id.to_string()),
                    M::Conductor(id) => (ChannelEntity::Conductor, id.to_string()),
                    M::Interface(id) => (ChannelEntity::Interface, id.to_string()),
                }
            })
            .collect(),
        Selection::Node(id) => vec![(ChannelEntity::Node, id.to_string())],
        Selection::Branch(id) => vec![(ChannelEntity::Branch, id.to_string())],
        Selection::SolidNode(id) => vec![(ChannelEntity::SolidNode, id.to_string())],
        Selection::Conductor(id) => vec![(ChannelEntity::Conductor, id.to_string())],
        Selection::Interface(id) => vec![(ChannelEntity::Interface, id.to_string())],
        Selection::Shaft(id) => vec![(ChannelEntity::Shaft, id.clone())],
        Selection::Tank(id) => vec![(ChannelEntity::Tank, id.to_string())],
        _ => inferred_items(config, canvas_selection),
    };
    inventory
        .iter()
        .filter(|d| {
            items
                .iter()
                .any(|(e, id)| *e == d.channel.entity && *id == d.channel.id)
        })
        .cloned()
        .collect()
}
