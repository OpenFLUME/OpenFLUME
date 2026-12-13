//! Capillary-network helpers shared by validation and (later) the dynamic
//! `CapillaryNetwork` of the solver port.
//!
//! Port of the pure helpers of `src/core/capillary.ts`.  The stateful
//! `CapillaryNetwork` (meniscus events, fill-state advance) lands with the
//! solver/transient port; only what validation needs lives here so far.

use std::collections::{HashMap, HashSet};

use crate::schema::{Branch, BranchComponent, FluidNode};

/// Initial wetness of every node touched by a capillary channel:
/// `initiallyWet` when given; otherwise a node is dry exactly when every
/// branch touching it is a capillaryChannel (nodes on ordinary liquid
/// branches are always liquid-filled).
///
/// Nodes no capillary channel touches are absent from the map.
pub fn initial_node_wetness(nodes: &[FluidNode], branches: &[Branch]) -> HashMap<String, bool> {
    let mut touches_ordinary: HashSet<&str> = HashSet::new();
    let mut touches_capillary: HashSet<&str> = HashSet::new();
    for b in branches {
        let set = if matches!(b.component, BranchComponent::CapillaryChannel { .. }) {
            &mut touches_capillary
        } else {
            &mut touches_ordinary
        };
        set.insert(&b.from);
        set.insert(&b.to);
    }
    let mut wet = HashMap::new();
    for n in nodes {
        if !touches_capillary.contains(n.id.as_str()) {
            continue;
        }
        wet.insert(
            n.id.clone(),
            n.initially_wet
                .unwrap_or_else(|| touches_ordinary.contains(n.id.as_str())),
        );
    }
    wet
}
