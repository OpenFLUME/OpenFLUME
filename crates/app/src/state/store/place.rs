//! Creating new canvas elements: nodes, notes and connections.  The defaults
//! mirror the canvas rail and the command palette of the TypeScript UI.

use std::collections::HashSet;

use openflume_core::schema::{
    Branch, Conductor, FluidNode, NodeKind, Note, Param, SolidKind, SolidNode,
};

use super::Store;
use crate::state::canvas_geometry::*;
use crate::state::component_registry::{default_component, default_conductor};
use crate::state::connection_rules::{
    ConductorKind, conductor_endpoint_error, fluid_branch_endpoint_error,
};
use crate::state::ids::{FlowRect, create_id, find_free_position};
use crate::state::selection::Selection;

/// Where a new element lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// The element's CENTRE at a pointer position (drag-drop): snapped to the
    /// grid by centre.
    Pointer(f64, f64),
    /// A free spot found by spiralling out from `(x, y)` (rail click / palette),
    /// avoiding existing elements and the `blocked` screen regions.
    Free(f64, f64),
}

/// A fluid node with every optional field absent.
pub fn blank_fluid_node(id: &str, kind: NodeKind, x: f64, y: f64) -> FluidNode {
    FluidNode {
        id: id.to_string(),
        label: None,
        node_type: kind,
        x,
        y,
        position: None,
        group: None,
        pressure: None,
        temperature: None,
        quality: None,
        volume: None,
        heat_input: None,
        pressure_schedule: None,
        temperature_schedule: None,
        gas_cushion: None,
        mass_fractions: None,
        fluid: None,
        fluid_front_inlet: None,
        initially_wet: None,
    }
}

pub fn blank_solid_node(id: &str, kind: SolidKind, x: f64, y: f64) -> SolidNode {
    SolidNode {
        id: id.to_string(),
        label: None,
        x,
        y,
        position: None,
        solid_type: kind,
        group: None,
        temperature: Param::Value(293.0),
        mass: None,
        cp: None,
        heat_input: None,
        temperature_schedule: None,
    }
}

impl Store {
    fn taken_positions(&self) -> Vec<(f64, f64)> {
        let c = &self.config;
        c.nodes
            .iter()
            .map(|n| (n.x, n.y))
            .chain(c.solid_nodes.iter().flatten().map(|n| (n.x, n.y)))
            .chain(c.groups.iter().flatten().map(|g| (g.x, g.y)))
            .chain(c.notes.iter().flatten().map(|n| (n.x, n.y)))
            .collect()
    }

    /// A free drop position for a new element, in flow coordinates.
    pub fn free_drop_position(&self, cx: f64, cy: f64, blocked: &[FlowRect]) -> (f64, f64) {
        find_free_position(&self.taken_positions(), cx, cy, blocked)
    }

    fn origin_for(&self, at: Placement, w: f64, h: f64) -> (f64, f64) {
        let p = match at {
            Placement::Pointer(x, y) => grid_origin_for_center(CanvasPoint::new(x, y), w, h),
            Placement::Free(x, y) => {
                let (fx, fy) = self.free_drop_position(x, y, &[]);
                snap_origin_to_grid(CanvasPoint::new(fx, fy), w, h)
            }
        };
        (p.x, p.y)
    }

    /// Place an internal / boundary fluid node with the canvas defaults
    /// (P = 101325 Pa, T = 293 K, internal V = 0.1 m³); ids `N…` / `B…` unique
    /// across fluid and solid nodes.  Selects the new node when dropped at a
    /// pointer.
    pub fn place_fluid_node(
        &mut self,
        kind: NodeKind,
        at: Placement,
        group: Option<&str>,
    ) -> String {
        let taken: HashSet<String> = self.node_id_set();
        let id = create_id(if kind == NodeKind::Boundary { "B" } else { "N" }, &taken);
        let size = fluid_node_size(kind);
        let (x, y) = self.origin_for(at, size, size);
        let mut node = blank_fluid_node(&id, kind, x, y);
        node.label = Some(id.clone());
        node.pressure = Some(Param::Value(101325.0));
        node.temperature = Some(Param::Value(293.0));
        if kind == NodeKind::Internal {
            node.volume = Some(Param::Value(0.1));
        }
        node.group = group.map(str::to_string);
        self.add_node(node);
        if matches!(at, Placement::Pointer(..)) {
            self.set_selection(Selection::Node(id.clone()));
        }
        id
    }

    /// Place a solid (`S…`, mass 1 kg, cp 500) or ambient (`A…`) node at 293 K.
    pub fn place_solid_node(
        &mut self,
        kind: SolidKind,
        at: Placement,
        group: Option<&str>,
    ) -> String {
        let taken: HashSet<String> = self.node_id_set();
        let id = create_id(if kind == SolidKind::Ambient { "A" } else { "S" }, &taken);
        let (x, y) = self.origin_for(at, SOLID_NODE_SIZE, SOLID_NODE_SIZE);
        let mut node = blank_solid_node(&id, kind, x, y);
        node.label = Some(id.clone());
        if kind == SolidKind::Solid {
            node.mass = Some(Param::Value(1.0));
            node.cp = Some(openflume_core::schema::SolidPropertySpec::Constant(500.0));
        }
        node.group = group.map(str::to_string);
        self.add_solid_node(node);
        if matches!(at, Placement::Pointer(..)) {
            self.set_selection(Selection::SolidNode(id.clone()));
        }
        id
    }

    /// Place an empty note.  The pointer marks the card's top-left (a note is
    /// read as a block of text, not centred on a point like a node glyph).  A
    /// placed note is always selected so the editor opens.
    pub fn place_note(&mut self, at: (f64, f64), group: Option<&str>) -> String {
        let taken: HashSet<String> = self
            .config
            .notes
            .iter()
            .flatten()
            .map(|n| n.id.clone())
            .collect();
        let id = create_id("NOTE", &taken);
        let p = snap_origin_to_grid(CanvasPoint::new(at.0, at.1), NOTE_WIDTH, NOTE_MIN_HEIGHT);
        self.add_note(Note {
            id: id.clone(),
            text: String::new(),
            x: p.x,
            y: p.y,
            width: None,
            height: None,
            group: group.map(str::to_string),
        });
        self.set_selection(Selection::Note(id.clone()));
        id
    }

    /// Create a fluid branch `from → to` of `component_type` with that
    /// component's defaults and select it.  Illegal endpoints return the
    /// connection rule's message (the canvas shows it until the next
    /// interaction).
    pub fn connect_branch(
        &mut self,
        from: &str,
        to: &str,
        component_type: &str,
    ) -> Result<String, String> {
        if let Some(err) = fluid_branch_endpoint_error(&self.config, from, to) {
            return Err(err.to_string());
        }
        let component = default_component(component_type)
            .ok_or_else(|| format!("Unknown component type \"{component_type}\""))?;
        let taken: HashSet<String> = self.config.branches.iter().map(|b| b.id.clone()).collect();
        let id = create_id("b", &taken);
        // Clear endpoint selection before the new selection (a node + a branch
        // would briefly read as a bulk selection).
        self.add_branch(
            Branch {
                id: id.clone(),
                label: None,
                from: from.to_string(),
                to: to.to_string(),
                initial_mdot: None,
                component,
            },
            None,
        );
        self.set_selection(Selection::Branch(id.clone()));
        Ok(id)
    }

    /// Create a thermal conductor of `kind` and select it.
    pub fn connect_conductor(
        &mut self,
        from: &str,
        to: &str,
        kind: ConductorKind,
    ) -> Result<String, String> {
        if from == to {
            return Err("A thermal conductor requires two different nodes".into());
        }
        if let Some(err) = conductor_endpoint_error(&self.config, kind, from, to) {
            return Err(err.to_string());
        }
        let spec = default_conductor(kind.as_str()).ok_or("unknown conductor kind")?;
        let taken: HashSet<String> = self
            .config
            .conductors
            .iter()
            .flatten()
            .map(|c| c.id.clone())
            .collect();
        let id = create_id("c", &taken);
        self.add_conductor(Conductor {
            id: id.clone(),
            label: None,
            from: from.to_string(),
            to: to.to_string(),
            spec,
        });
        self.set_selection(Selection::Conductor(id.clone()));
        Ok(id)
    }
}
