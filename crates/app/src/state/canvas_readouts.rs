//! The result values written under element names on the canvas: the solved
//! (or, for a transient run, the scrubbed) state in the user's display units.
//! Nodes show `P · T`, solid nodes `T`, branches `ṁ`, conductors `Q`,
//! interfaces their displacement `x`, heat-exchanger links their duty `Q`.

use std::collections::HashMap;

use openflume_core::schema::NetworkConfig;

use super::channels::ChannelEntity;
use super::color_data::Snapshot;
use super::format::format_with_unit;
use super::units::{QuantityKind, UnitPreferences};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Readouts {
    map: HashMap<(ChannelEntity, String), String>,
    /// The duty written on a heat exchanger's link, keyed by the exchanger.
    exchangers: HashMap<String, String>,
}

impl Readouts {
    pub fn get(&self, entity: ChannelEntity, id: &str) -> Option<&str> {
        self.map.get(&(entity, id.to_string())).map(String::as_str)
    }

    /// The duty of heat exchanger `id`, for its link.
    pub fn exchanger(&self, id: &str) -> Option<&str> {
        self.exchangers.get(id).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty() && self.exchangers.is_empty()
    }
}

/// Readout text per element from a result snapshot.
pub fn build_readouts(
    config: &NetworkConfig,
    snap: &Snapshot,
    units: &UnitPreferences,
    sig: usize,
) -> Readouts {
    let f = |v: f64, q: QuantityKind| format_with_unit(v, q, Some(units), sig.min(4));
    let mut map = HashMap::new();
    for n in &config.nodes {
        let Some(s) = snap.nodes.get(n.id.as_str()) else {
            continue;
        };
        let parts: Vec<String> = [
            s.pressure.map(|p| f(p, QuantityKind::Pressure)),
            s.temperature.map(|t| f(t, QuantityKind::Temperature)),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !parts.is_empty() {
            map.insert((ChannelEntity::Node, n.id.to_string()), parts.join(" · "));
        }
    }
    for n in config.solid_nodes.iter().flatten() {
        if let Some(Some(t)) = snap.solid_nodes.get(n.id.as_str()) {
            map.insert(
                (ChannelEntity::SolidNode, n.id.to_string()),
                f(*t, QuantityKind::Temperature),
            );
        }
    }
    for b in &config.branches {
        if let Some(m) = snap.branches.get(b.id.as_str()).and_then(|s| s.mdot) {
            map.insert(
                (ChannelEntity::Branch, b.id.to_string()),
                f(m, QuantityKind::MassFlow),
            );
        }
    }
    for c in config.conductors.iter().flatten() {
        if let Some(Some(q)) = snap.conductors.get(c.id.as_str()) {
            map.insert(
                (ChannelEntity::Conductor, c.id.to_string()),
                f(*q, QuantityKind::Power),
            );
        }
    }
    for i in config.interfaces.iter().flatten() {
        if let Some(Some(x)) = snap.interfaces.get(i.id.as_str()) {
            map.insert(
                (ChannelEntity::Interface, i.id.to_string()),
                format!("x = {}", f(*x, QuantityKind::Length)),
            );
        }
    }
    for s in config.shafts.iter().flatten() {
        if let Some(Some(n)) = snap.shafts.get(&s.id) {
            map.insert(
                (ChannelEntity::Shaft, s.id.clone()),
                format!("{} rpm", crate::state::format::format_sig(*n, 4)),
            );
        }
    }
    let exchangers = snap
        .heat_exchangers
        .iter()
        .map(|(id, q)| (id.clone(), format!("Q = {}", f(*q, QuantityKind::Power))))
        .collect();
    Readouts { map, exchangers }
}
