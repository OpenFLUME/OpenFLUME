//! What is selected in the model.  Mirrors `Selection` of `src/ui/types.ts`.

use openflume_core::schema::NetworkConfig;

/// One entity of a canvas multi-selection: the four bulk-editable kinds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MultiItem {
    Node(String),
    Branch(String),
    SolidNode(String),
    Conductor(String),
}

impl MultiItem {
    pub fn id(&self) -> &str {
        match self {
            MultiItem::Node(id)
            | MultiItem::Branch(id)
            | MultiItem::SolidNode(id)
            | MultiItem::Conductor(id) => id,
        }
    }
    pub fn as_selection(&self) -> Selection {
        match self {
            MultiItem::Node(id) => Selection::Node(id.clone()),
            MultiItem::Branch(id) => Selection::Branch(id.clone()),
            MultiItem::SolidNode(id) => Selection::SolidNode(id.clone()),
            MultiItem::Conductor(id) => Selection::Conductor(id.clone()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    None,
    Node(String),
    Branch(String),
    Group(String),
    SolidNode(String),
    Conductor(String),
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
    Group,
    Note,
}

impl Selection {
    /// The id of a single-entity selection.
    pub fn id(&self) -> Option<&str> {
        match self {
            Selection::Node(id)
            | Selection::Branch(id)
            | Selection::Group(id)
            | Selection::SolidNode(id)
            | Selection::Conductor(id)
            | Selection::Note(id) => Some(id),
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
            Selection::Note(_) => EntityKind::Note,
            Selection::None | Selection::Multi(_) => return None,
        })
    }

    pub fn of(kind: EntityKind, id: impl Into<String>) -> Selection {
        let id = id.into();
        match kind {
            EntityKind::Node => Selection::Node(id),
            EntityKind::Branch => Selection::Branch(id),
            EntityKind::SolidNode => Selection::SolidNode(id),
            EntityKind::Conductor => Selection::Conductor(id),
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
            Selection::Group(id) => cfg.groups.iter().flatten().any(|g| &g.id == id),
            Selection::Note(id) => cfg.notes.iter().flatten().any(|n| &n.id == id),
            Selection::Multi(items) => items.iter().any(|i| i.as_selection().exists_in(cfg)),
        }
    }
}
