//! What is selected in the model.

use openflume_core::schema::{BranchId, ConductorId, InterfaceId, NetworkConfig, NodeId, TankId};

/// One entity of a canvas multi-selection: the four bulk-editable kinds and
/// interfaces.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MultiItem {
    Node(NodeId),
    Branch(BranchId),
    SolidNode(NodeId),
    Conductor(ConductorId),
    Interface(InterfaceId),
}

impl MultiItem {
    pub fn id(&self) -> &str {
        match self {
            MultiItem::Node(id) | MultiItem::SolidNode(id) => id.as_str(),
            MultiItem::Branch(id) => id.as_str(),
            MultiItem::Conductor(id) => id.as_str(),
            MultiItem::Interface(id) => id.as_str(),
        }
    }
    pub fn as_selection(&self) -> Selection {
        match self {
            MultiItem::Node(id) => Selection::Node(id.clone()),
            MultiItem::Branch(id) => Selection::Branch(id.clone()),
            MultiItem::SolidNode(id) => Selection::SolidNode(id.clone()),
            MultiItem::Conductor(id) => Selection::Conductor(id.clone()),
            MultiItem::Interface(id) => Selection::Interface(id.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    None,
    Node(NodeId),
    Branch(BranchId),
    Group(String),
    SolidNode(NodeId),
    Conductor(ConductorId),
    Interface(InterfaceId),
    /// A shaft (top-level `shafts` record) linking machine branches.
    Shaft(String),
    /// A two-zone tank (top-level `tanks` record) over a liquid node and an
    /// ullage node.
    Tank(TankId),
    Note(String),
    Multi(Vec<MultiItem>),
}

/// The kind of an addressable entity (used by focus requests and jumps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntityKind {
    Node,
    Branch,
    SolidNode,
    Conductor,
    Interface,
    Shaft,
    Tank,
    Group,
    Note,
}

impl Selection {
    /// The id of a single-entity selection.
    pub fn id(&self) -> Option<&str> {
        match self {
            Selection::Node(id) | Selection::SolidNode(id) => Some(id.as_str()),
            Selection::Branch(id) => Some(id.as_str()),
            Selection::Conductor(id) => Some(id.as_str()),
            Selection::Interface(id) => Some(id.as_str()),
            Selection::Tank(id) => Some(id.as_str()),
            Selection::Group(id) | Selection::Note(id) | Selection::Shaft(id) => Some(id),
            Selection::None | Selection::Multi(_) => None,
        }
    }

    pub fn kind(&self) -> Option<EntityKind> {
        Some(match self {
            Selection::Node(_) => EntityKind::Node,
            Selection::Branch(_) => EntityKind::Branch,
            Selection::Group(_) => EntityKind::Group,
            Selection::SolidNode(_) => EntityKind::SolidNode,
            Selection::Conductor(_) => EntityKind::Conductor,
            Selection::Interface(_) => EntityKind::Interface,
            Selection::Shaft(_) => EntityKind::Shaft,
            Selection::Tank(_) => EntityKind::Tank,
            Selection::Note(_) => EntityKind::Note,
            Selection::None | Selection::Multi(_) => return None,
        })
    }

    pub fn of(kind: EntityKind, id: impl Into<String>) -> Selection {
        let id: String = id.into();
        match kind {
            EntityKind::Node => Selection::Node(id.into()),
            EntityKind::Branch => Selection::Branch(id.into()),
            EntityKind::SolidNode => Selection::SolidNode(id.into()),
            EntityKind::Conductor => Selection::Conductor(id.into()),
            EntityKind::Interface => Selection::Interface(id.into()),
            EntityKind::Shaft => Selection::Shaft(id),
            EntityKind::Tank => Selection::Tank(id.into()),
            EntityKind::Group => Selection::Group(id),
            EntityKind::Note => Selection::Note(id),
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Selection::None)
    }

    /// True when this selection (or, for a multi, one of its members) names `kind`/`id`.
    pub fn contains(&self, kind: EntityKind, id: &str) -> bool {
        match self {
            Selection::Multi(items) => items.iter().any(|i| i.as_selection().contains(kind, id)),
            other => other.kind() == Some(kind) && other.id() == Some(id),
        }
    }

    /// True when a selection still refers to an entity present in `cfg`.
    /// A multi selection survives while any member survives (the multi panel
    /// filters stale ids itself).
    pub fn exists_in(&self, cfg: &NetworkConfig) -> bool {
        match self {
            Selection::None => true,
            Selection::Node(id) => cfg.nodes.iter().any(|n| &n.id == id),
            Selection::Branch(id) => cfg.branches.iter().any(|b| &b.id == id),
            Selection::SolidNode(id) => cfg.solid_nodes.iter().flatten().any(|n| &n.id == id),
            Selection::Conductor(id) => cfg.conductors.iter().flatten().any(|c| &c.id == id),
            Selection::Interface(id) => cfg.interfaces.iter().flatten().any(|i| &i.id == id),
            Selection::Shaft(id) => cfg.shafts.iter().flatten().any(|s| &s.id == id),
            Selection::Tank(id) => cfg.tanks.iter().flatten().any(|t| &t.id == id),
            Selection::Group(id) => cfg.groups.iter().flatten().any(|g| &g.id == id),
            Selection::Note(id) => cfg.notes.iter().flatten().any(|n| &n.id == id),
            Selection::Multi(items) => items.iter().any(|i| i.as_selection().exists_in(cfg)),
        }
    }
}
