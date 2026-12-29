//! Creating new canvas elements: nodes, notes and connections, with the
//! defaults the Parts panel and the command palette place.

use std::collections::HashSet;

use openflume_core::schema::{
    Branch, BranchId, Conductor, ConductorId, FluidNode, InterfaceId, InterfaceKind, NetworkConfig,
    NodeId, NodeKind, Note, Param, ShaftMember, SolidKind, SolidNode, TankId, WallBand,
};

use super::Store;
use crate::state::canvas_geometry::*;
use crate::state::component_registry::{default_component, default_conductor, default_interface};
use crate::state::connection_rules::{
    ConductorKind, conductor_endpoint_error, fluid_branch_endpoint_error, interface_endpoint_error,
};
use crate::state::ids::{EdgeId, FlowRect, create_id, find_free_position};
use crate::state::selection::Selection;
use crate::state::shaft_ui::{member_error, new_shaft};
use crate::state::tank_ui::{BandPick, BandSlot, TankEntry, band_pick_error, new_tank};

/// Vertical distance between the centres of a new tank's ullage (above) and
/// liquid (below) nodes \[world px\]: four grid cells, room for the level
/// between them.
pub const TANK_ZONE_SPACING: f64 = 4.0 * CANVAS_GRID_SIZE;

/// Where a new element lands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// The element's CENTRE at a pointer position (drag-drop): snapped to the
    /// grid by centre.
    Pointer(f64, f64),
    /// A free spot found by spiralling out from `(x, y)` (a shortcut off the canvas / the palette),
    /// avoiding existing elements and the `blocked` screen regions.
    Free(f64, f64),
}

/// A fluid node with every optional field absent.
pub fn blank_fluid_node(id: &str, kind: NodeKind, x: f64, y: f64) -> FluidNode {
    FluidNode {
        id: id.into(),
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
        compliance: None,
        mass_fractions: None,
        partial_pressures: None,
        fluid: None,
        fluid_front_inlet: None,
        initially_wet: None,
    }
}

pub fn blank_solid_node(id: &str, kind: SolidKind, x: f64, y: f64) -> SolidNode {
    SolidNode {
        id: id.into(),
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
        phase_change: None,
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
    ) -> NodeId {
        let taken = self.node_id_set();
        let id: NodeId = create_id(if kind == NodeKind::Boundary { "B" } else { "N" }, &taken);
        let size = fluid_node_size(kind);
        let (x, y) = self.origin_for(at, size, size);
        let mut node = blank_fluid_node(id.as_str(), kind, x, y);
        node.label = Some(id.to_string());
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
    ) -> NodeId {
        let taken = self.node_id_set();
        let id: NodeId = create_id(if kind == SolidKind::Ambient { "A" } else { "S" }, &taken);
        let (x, y) = self.origin_for(at, SOLID_NODE_SIZE, SOLID_NODE_SIZE);
        let mut node = blank_solid_node(id.as_str(), kind, x, y);
        node.label = Some(id.to_string());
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

    /// Place a two-zone tank centred at `at`: an internal liquid node at
    /// the bottom and an ullage node above it, each with the canvas defaults
    /// of a volume node (P = 101325 Pa, V = 0.1 m³) and quality 0 and 1
    /// (saturated liquid and vapor) in place of a temperature, and the tank
    /// record over them with `entry`.  One undo step; selects the tank.
    pub fn place_tank(&mut self, at: Placement, group: Option<&str>, entry: TankEntry) -> TankId {
        let size = fluid_node_size(NodeKind::Internal);
        let (cx, cy) = match at {
            Placement::Pointer(x, y) => (x, y),
            Placement::Free(x, y) => {
                let (fx, fy) = self.free_drop_position(x, y, &[]);
                (fx + size / 2.0, fy + size / 2.0)
            }
        };
        let mut taken = self.node_id_set();
        let zone = |label: &str, dy: f64, quality: f64, taken: &mut HashSet<NodeId>| {
            let id: NodeId = create_id("N", taken);
            taken.insert(id.clone());
            let p = grid_origin_for_center(CanvasPoint::new(cx, cy + dy), size, size);
            let mut node = blank_fluid_node(id.as_str(), NodeKind::Internal, p.x, p.y);
            node.label = Some(label.to_string());
            node.pressure = Some(Param::Value(101325.0));
            node.quality = Some(quality);
            node.volume = Some(Param::Value(0.1));
            node.group = group.map(str::to_string);
            node
        };
        let ullage = zone("Ullage", -TANK_ZONE_SPACING / 2.0, 1.0, &mut taken);
        let liquid = zone("Liquid", TANK_ZONE_SPACING / 2.0, 0.0, &mut taken);
        let tanks: HashSet<TankId> = self
            .config
            .tanks
            .iter()
            .flatten()
            .map(|t| t.id.clone())
            .collect();
        let id: TankId = create_id("tank", &tanks);
        let tank = new_tank(id.as_str(), liquid.id.as_str(), ullage.id.as_str(), entry);
        self.edit(|c| {
            c.nodes.push(ullage);
            c.nodes.push(liquid);
            c.tanks.get_or_insert_with(Vec::new).push(tank);
        });
        self.set_selection(Selection::Tank(id.clone()));
        self.notice = format!("Created two-zone tank {id}");
        id
    }

    /// Add an empty wall band to tank `id`: its solid and conductors come
    /// from the panel or a pick on the canvas, its heights from the user.
    pub fn add_tank_band(&mut self, id: &str) -> bool {
        self.update_tank(id, |t| {
            t.wall_bands.push(WallBand {
                solid: "".into(),
                z: [0.0, 0.0],
                liquid_conductor: "".into(),
                ullage_conductor: "".into(),
                condensation: None,
            })
        })
    }

    /// Fill `slot` of band `band` of tank `tank` with `value` (a solid node
    /// or conductor id), when it qualifies.
    pub fn set_tank_band_field(
        &mut self,
        tank: &str,
        band: usize,
        slot: BandSlot,
        value: &str,
    ) -> Result<(), String> {
        let Some(t) = self.config.tanks.iter().flatten().find(|t| t.id == tank) else {
            return Err(format!("Tank {tank} does not exist"));
        };
        if band >= t.wall_bands.len() {
            return Err(format!("Tank {tank} has no wall band {band}"));
        }
        if let Some(err) = band_pick_error(&self.config, t, band, slot, value) {
            return Err(err);
        }
        self.update_tank(tank, |t| {
            let b = &mut t.wall_bands[band];
            match slot {
                BandSlot::Solid => b.solid = value.into(),
                BandSlot::LiquidConductor => b.liquid_conductor = value.into(),
                BandSlot::UllageConductor => b.ullage_conductor = value.into(),
            }
        });
        Ok(())
    }

    /// A click on `id` (a solid node or conductor) while a wall band waits
    /// for one: fill the field, stop waiting and keep the tank selected.
    /// An unsuitable element returns the reason and keeps waiting.
    pub fn tank_pick_click(&mut self, id: &str) -> Result<(), String> {
        let Some(BandPick { tank, band, slot }) = self.view.tank_pick.clone() else {
            return Err("No wall band is waiting for a pick".into());
        };
        self.set_tank_band_field(tank.as_str(), band, slot, id)?;
        self.view.tank_pick = None;
        self.notice = format!("{id} is the {} of wall band {}", slot.as_str(), band + 1);
        self.set_selection(Selection::Tank(tank));
        Ok(())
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
    ) -> Result<BranchId, String> {
        if let Some(err) = fluid_branch_endpoint_error(&self.config, from, to) {
            return Err(err.to_string());
        }
        let component = default_component(component_type)
            .ok_or_else(|| format!("Unknown component type \"{component_type}\""))?;
        let taken: HashSet<BranchId> = self.config.branches.iter().map(|b| b.id.clone()).collect();
        let id: BranchId = create_id("b", &taken);
        // Clear endpoint selection before the new selection (a node + a branch
        // would briefly read as a bulk selection).
        self.add_branch(
            Branch {
                id: id.as_str().into(),
                label: None,
                from: from.into(),
                to: to.into(),
                initial_mdot: None,
                draw: None,
                component,
            },
            None,
        );
        self.set_selection(Selection::Branch(id.clone()));
        self.await_hx_partner(id.as_str());
        Ok(id)
    }

    /// A new exchanger without its other stream waits for a click on it.
    fn await_hx_partner(&mut self, id: &str) {
        let unpaired = self.config.branches.iter().any(|b| {
            b.id == id
                && matches!(&b.component,
                    openflume_core::schema::BranchComponent::HeatExchanger { other_branch, .. }
                        if other_branch.as_str().is_empty())
        });
        if unpaired {
            self.set_hx_pick(Some(id.to_string()));
        }
    }

    /// Create a thermal conductor of `kind` and select it.
    pub fn connect_conductor(
        &mut self,
        from: &str,
        to: &str,
        kind: ConductorKind,
    ) -> Result<ConductorId, String> {
        if from == to {
            return Err("A thermal conductor requires two different nodes".into());
        }
        if let Some(err) = conductor_endpoint_error(&self.config, kind, from, to) {
            return Err(err.to_string());
        }
        let spec = default_conductor(kind.as_str()).ok_or("unknown conductor kind")?;
        let taken: HashSet<ConductorId> = self
            .config
            .conductors
            .iter()
            .flatten()
            .map(|c| c.id.clone())
            .collect();
        let id: ConductorId = create_id("c", &taken);
        self.add_conductor(Conductor {
            id: id.as_str().into(),
            label: None,
            from: from.into(),
            to: to.into(),
            spec,
        });
        self.set_selection(Selection::Conductor(id.clone()));
        Ok(id)
    }

    /// Create a moving-boundary interface of `kind` with its defaults
    /// ([`default_interface`]) and select it.
    pub fn connect_interface(
        &mut self,
        from: &str,
        to: &str,
        kind: InterfaceKind,
    ) -> Result<InterfaceId, String> {
        if let Some(err) = interface_endpoint_error(&self.config, from, to) {
            return Err(err.to_string());
        }
        let taken: HashSet<InterfaceId> = self
            .config
            .interfaces
            .iter()
            .flatten()
            .map(|i| i.id.clone())
            .collect();
        let id: InterfaceId = create_id("i", &taken);
        self.add_interface(default_interface(kind, id.as_str(), from, to));
        self.set_selection(Selection::Interface(id.clone()));
        Ok(id)
    }

    /// Put `members` (pump, turbine or compressor branches on no other
    /// shaft) on a new shaft with its defaults (`shaft_ui::new_shaft`) and
    /// select it: one undo step.
    pub fn create_shaft(&mut self, members: &[BranchId]) -> Result<String, String> {
        if members.is_empty() {
            return Err("Select the pump, turbine and compressor branches to link".into());
        }
        for m in members {
            if let Some(err) = member_error(&self.config, m.as_str()) {
                return Err(err);
            }
        }
        let taken: HashSet<String> = self
            .config
            .shafts
            .iter()
            .flatten()
            .map(|s| s.id.clone())
            .collect();
        let id: String = create_id("shaft", &taken);
        let mut unique: Vec<BranchId> = Vec::new();
        for m in members {
            if !unique.contains(m) {
                unique.push(m.clone());
            }
        }
        let shaft = new_shaft(&self.config, &id, &unique);
        let speed = shaft.speed.value().unwrap_or(0.0);
        self.edit(|c| {
            for m in &unique {
                rate_pump(c, m.as_str(), speed);
            }
            c.shafts.get_or_insert_with(Vec::new).push(shaft);
        });
        self.set_selection(Selection::Shaft(id.clone()));
        self.notice = format!(
            "Linked {} on shaft {id}",
            unique
                .iter()
                .map(BranchId::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        );
        Ok(id)
    }

    /// The selected pumps, turbines and compressors that are on no shaft
    /// yet (a branch or a multi-selection), in selection order: what "Link on
    /// a shaft" puts on a new shaft.
    pub fn selected_free_machines(&self) -> Vec<BranchId> {
        let ids: Vec<BranchId> = match &self.selection {
            Selection::Branch(id) => vec![id.clone()],
            Selection::Multi(items) => items
                .iter()
                .filter_map(|i| match i {
                    crate::state::selection::MultiItem::Branch(id) => Some(id.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        ids.into_iter()
            .filter(|b| member_error(&self.config, b.as_str()).is_none())
            .collect()
    }

    /// Make `other` the other stream of exchanger `hx`: one undo step.
    pub fn set_hx_partner(&mut self, hx: &str, other: &str) -> Result<(), String> {
        let is_hx = self.config.branches.iter().any(|b| {
            b.id == hx
                && matches!(
                    b.component,
                    openflume_core::schema::BranchComponent::HeatExchanger { .. }
                )
        });
        if !is_hx {
            return Err(format!("Branch {hx} is not a heat exchanger"));
        }
        if let Some(err) = crate::state::hx_ui::partner_error(&self.config, hx, other) {
            return Err(err);
        }
        self.edit(|c| {
            if let Some(b) = c.branches.iter_mut().find(|b| b.id == hx)
                && let openflume_core::schema::BranchComponent::HeatExchanger {
                    other_branch, ..
                } = &mut b.component
            {
                *other_branch = other.into();
            }
        });
        Ok(())
    }

    /// A click on `branch` while an exchanger waits for its other stream:
    /// pair them, stop waiting and select the exchanger.  An unsuitable
    /// branch returns the reason and keeps waiting.
    pub fn hx_pick_click(&mut self, branch: &str) -> Result<(), String> {
        let Some(hx) = self.view.hx_pick.clone() else {
            return Err("No heat exchanger is waiting for its other stream".into());
        };
        self.set_hx_partner(&hx, branch)?;
        self.view.hx_pick = None;
        self.notice = format!("{branch} is the other stream of {hx}");
        self.set_selection(Selection::Branch(hx.into()));
        Ok(())
    }

    /// The armed shaft tool's click on `branch`: it joins the selected shaft,
    /// or a new shaft when no shaft is selected.  Returns the shaft's id.
    pub fn shaft_tool_pick(&mut self, branch: &str) -> Result<String, String> {
        if let Selection::Shaft(id) = self.selection.clone()
            && self.config.shafts.iter().flatten().any(|s| s.id == id)
        {
            self.add_shaft_member(&id, branch)?;
            self.notice = format!("Put {branch} on shaft {id}");
            return Ok(id);
        }
        self.create_shaft(&[branch.into()])
    }

    /// Add `branch` to shaft `shaft` at gear ratio 1: one undo step.
    pub fn add_shaft_member(&mut self, shaft: &str, branch: &str) -> Result<(), String> {
        if !self.config.shafts.iter().flatten().any(|s| s.id == shaft) {
            return Err(format!("Shaft {shaft} does not exist"));
        }
        if let Some(err) = member_error(&self.config, branch) {
            return Err(err);
        }
        self.edit(|c| {
            let Some(s) = c.shafts.iter_mut().flatten().find(|s| s.id == shaft) else {
                return;
            };
            s.members.push(ShaftMember {
                branch: branch.into(),
                gear_ratio: None,
            });
            let speed = s.speed.value().unwrap_or(0.0);
            rate_pump(c, branch, speed);
        });
        Ok(())
    }

    /// Take `branch` off shaft `shaft` (the shaft stays, even when empty, so
    /// the next member can be added in its panel).
    pub fn remove_shaft_member(&mut self, shaft: &str, branch: &str) -> bool {
        self.update_shaft(shaft, |s| s.members.retain(|m| m.branch != branch))
    }

    /// Set (`Some`) or clear the gear ratio of `branch` on shaft `shaft`.
    pub fn set_shaft_gear_ratio(&mut self, shaft: &str, branch: &str, ratio: Option<f64>) -> bool {
        self.update_shaft(shaft, |s| {
            if let Some(m) = s.members.iter_mut().find(|m| m.branch == branch) {
                m.gear_ratio = ratio;
            }
        })
    }
}

/// A pump joining a shaft needs a rated speed (the affinity laws scale its
/// curve from it): one it lacks becomes the shaft's speed (3000 rpm for a
/// shaft at rest), so the curve holds at the starting speed.  Its
/// locked-rotor fields are left as they are: they have no citable default,
/// so validation asks for them on the pump.
fn rate_pump(c: &mut NetworkConfig, branch: &str, shaft_speed: f64) {
    if let Some(b) = c.branches.iter_mut().find(|b| b.id == branch)
        && let openflume_core::schema::BranchComponent::Pump { rated_speed, .. } = &mut b.component
        && rated_speed.is_none()
    {
        let rpm = if shaft_speed > 0.0 {
            shaft_speed
        } else {
            DEFAULT_PUMP_RATED_SPEED
        };
        *rated_speed = Some(Param::Value(rpm));
    }
}

/// [`rate_pump`]'s rated speed for a pump joining a shaft at rest \[rpm\].
pub const DEFAULT_PUMP_RATED_SPEED: f64 = 3000.0;

/// What a port drag released over empty canvas created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extended {
    /// The new node (fluid internal, or solid).
    pub node: NodeId,
    /// The new branch or conductor.
    pub edge: EdgeId,
}

impl Store {
    /// A branch `from → to` built from a tool id (a built-in component type or
    /// a library tool), with the library entry to embed beside it.  No endpoint
    /// check: the caller checks against the network the branch joins.
    fn branch_from_tool(
        &self,
        from: &str,
        to: &str,
        tool: &str,
    ) -> Result<
        (
            Branch,
            Option<(String, openflume_core::schema::UserComponentLibraryEntry)>,
        ),
        String,
    > {
        use crate::state::component_library::{
            ResolvedTool, component_instance_defaults, resolve_branch_tool,
        };
        let (component, entry) = match resolve_branch_tool(Some(tool), &self.library.components) {
            ResolvedTool::Local(l) => (
                component_instance_defaults(l),
                Some((l.key.clone(), l.library_entry())),
            ),
            ResolvedTool::StaleLocal(key) => {
                return Err(format!(
                    "Local component \"{}\" is no longer available; refresh the library and select it again",
                    key.as_deref().unwrap_or("unknown")
                ));
            }
            ResolvedTool::Builtin(t) => (
                default_component(t).ok_or_else(|| format!("Unknown component type \"{t}\""))?,
                None,
            ),
            ResolvedTool::None => (default_component("pipe").ok_or("no pipe defaults")?, None),
        };
        let taken: HashSet<String> = self
            .config
            .branches
            .iter()
            .map(|b| b.id.to_string())
            .collect();
        Ok((
            Branch {
                id: create_id::<String>("b", &taken).into(),
                label: None,
                from: from.into(),
                to: to.into(),
                initial_mdot: None,
                draw: None,
                component,
            },
            entry,
        ))
    }

    /// A port drag released over empty canvas: a new node centred at `at` and
    /// the connection to it, in ONE undo step.  From a fluid node: an internal
    /// node joined by a branch of `tool` (a built-in type or a library tool).
    /// From a solid or ambient node: a solid node joined by a conduction tie.
    /// The new connection is selected.  An illegal start (a node that cannot
    /// begin a connection) returns the rule's message and changes nothing.
    pub fn extend_from(
        &mut self,
        from: &str,
        at: (f64, f64),
        tool: &str,
        group: Option<&str>,
    ) -> Result<Extended, String> {
        let taken = self.node_id_set();
        let fluid = self.config.nodes.iter().any(|n| n.id == from);
        let solid = self
            .config
            .solid_nodes
            .iter()
            .flatten()
            .any(|n| n.id == from);
        if fluid {
            let id: NodeId = create_id("N", &taken);
            let size = fluid_node_size(NodeKind::Internal);
            let (x, y) = self.origin_for(Placement::Pointer(at.0, at.1), size, size);
            let mut node = blank_fluid_node(id.as_str(), NodeKind::Internal, x, y);
            node.label = Some(id.to_string());
            node.pressure = Some(Param::Value(101325.0));
            node.temperature = Some(Param::Value(293.0));
            node.volume = Some(Param::Value(0.1));
            node.group = group.map(str::to_string);
            let mut hypo = NetworkConfig::clone(&self.config);
            hypo.nodes.push(node.clone());
            if let Some(err) = fluid_branch_endpoint_error(&hypo, from, id.as_str()) {
                return Err(err.to_string());
            }
            let (branch, entry) = self.branch_from_tool(from, id.as_str(), tool)?;
            let edge = branch.id.clone();
            self.edit(|c| {
                c.nodes.push(node);
                if let Some((key, entry)) = entry {
                    c.component_library
                        .get_or_insert_with(Default::default)
                        .insert(key, entry);
                }
                c.branches.push(branch);
            });
            self.set_selection(Selection::Branch(edge.clone()));
            Ok(Extended {
                node: id,
                edge: EdgeId::Branch(edge),
            })
        } else if solid {
            let id: NodeId = create_id("S", &taken);
            let (x, y) = self.origin_for(
                Placement::Pointer(at.0, at.1),
                SOLID_NODE_SIZE,
                SOLID_NODE_SIZE,
            );
            let mut node = blank_solid_node(id.as_str(), SolidKind::Solid, x, y);
            node.label = Some(id.to_string());
            node.mass = Some(Param::Value(1.0));
            node.cp = Some(openflume_core::schema::SolidPropertySpec::Constant(500.0));
            node.group = group.map(str::to_string);
            let mut hypo = NetworkConfig::clone(&self.config);
            hypo.solid_nodes
                .get_or_insert_with(Vec::new)
                .push(node.clone());
            let kind = ConductorKind::Conduction;
            if let Some(err) = conductor_endpoint_error(&hypo, kind, from, id.as_str()) {
                return Err(err.to_string());
            }
            let spec = default_conductor(kind.as_str()).ok_or("unknown conductor kind")?;
            let taken_c: HashSet<ConductorId> = self
                .config
                .conductors
                .iter()
                .flatten()
                .map(|c| c.id.clone())
                .collect();
            let edge: ConductorId = create_id("c", &taken_c);
            let conductor = Conductor {
                id: edge.clone(),
                label: None,
                from: from.into(),
                to: id.as_str().into(),
                spec,
            };
            self.edit(|c| {
                c.solid_nodes.get_or_insert_with(Vec::new).push(node);
                c.conductors.get_or_insert_with(Vec::new).push(conductor);
            });
            self.set_selection(Selection::Conductor(edge.clone()));
            Ok(Extended {
                node: id,
                edge: EdgeId::Conductor(edge),
            })
        } else {
            Err("Connections start from a node".into())
        }
    }

    /// Change interface `id` to `kind` in place, as one undo step (see
    /// `migrate_interface`).
    pub fn set_interface_type(&mut self, id: &str, kind: InterfaceKind) -> bool {
        use crate::state::component_registry::migrate_interface;
        self.update_interface(id, |i| *i = migrate_interface(i, kind))
    }

    /// Change a branch's component type, keeping its endpoints, label and the
    /// fields the two types share (`migrate_component`).  A library tool
    /// replaces the component with the library's declared defaults and embeds
    /// its source in the same undo step.  Unknown branches and stale tools are
    /// refused without an edit.
    pub fn set_branch_type(&mut self, id: &str, tool: &str) -> Result<(), String> {
        use crate::state::component_library::{
            ResolvedTool, component_instance_defaults, resolve_branch_tool,
        };
        use crate::state::component_registry::migrate_component;
        let Some(branch) = self.config.branches.iter().find(|b| b.id == id) else {
            return Err(format!("No branch \"{id}\""));
        };
        let (next, entry) = match resolve_branch_tool(Some(tool), &self.library.components) {
            ResolvedTool::Local(l) => (
                component_instance_defaults(l),
                Some((l.key.clone(), l.library_entry())),
            ),
            ResolvedTool::StaleLocal(key) => {
                return Err(format!(
                    "Local component \"{}\" is no longer available",
                    key.as_deref().unwrap_or("unknown")
                ));
            }
            ResolvedTool::Builtin(t) => (
                migrate_component(t, &branch.component)
                    .ok_or_else(|| format!("Unknown component type \"{t}\""))?,
                None,
            ),
            ResolvedTool::None => return Err("No component type".into()),
        };
        self.edit(|c| {
            if let Some((key, entry)) = entry {
                c.component_library
                    .get_or_insert_with(Default::default)
                    .insert(key, entry);
            }
            if let Some(b) = c.branches.iter_mut().find(|b| b.id == id) {
                b.component = next;
            }
        });
        self.await_hx_partner(id);
        Ok(())
    }
}
