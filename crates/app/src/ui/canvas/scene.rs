//! The drawable scene derived from the config: positions, anchors, visibility
//! and the subnetwork rules (collapsed containers on the main canvas, members
//! plus ghost ports in a subnetwork tab).

use std::collections::HashMap;

use egui::{Pos2, Rect, Vec2, pos2, vec2};
use openflume_core::schema::{NetworkConfig, NodeKind, SolidKind};

use super::view::p;
use crate::state::canvas_geometry::*;
use crate::state::connection_geometry::{ConnectionOrientation, Side, connection_orientation};
use crate::state::ids::EdgeId;
use crate::state::persistence::CanvasVisibility;
use crate::state::projection3d::depth_opacity;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeShape {
    Internal,
    Boundary,
    Solid,
    Ambient,
}

impl NodeShape {
    pub fn size(self) -> f32 {
        match self {
            NodeShape::Internal => FLUID_INTERNAL_SIZE as f32,
            NodeShape::Boundary => FLUID_BOUNDARY_SIZE as f32,
            NodeShape::Solid | NodeShape::Ambient => SOLID_NODE_SIZE as f32,
        }
    }
    pub fn is_thermal(self) -> bool {
        matches!(self, NodeShape::Solid | NodeShape::Ambient)
    }
}

#[derive(Debug, Clone)]
pub struct SceneNode {
    pub id: String,
    pub shape: NodeShape,
    /// Top-left, world.
    pub pos: Pos2,
    pub label: String,
    /// A boundary, an ambient or a storage node (tank, plenum): its label
    /// outranks the others when labels collide.
    pub pinned: bool,
}

impl SceneNode {
    pub fn size(&self) -> f32 {
        self.shape.size()
    }
    pub fn center(&self) -> Pos2 {
        self.pos + vec2(self.size() / 2.0, self.size() / 2.0)
    }
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.pos, vec2(self.size(), self.size()))
    }
}

#[derive(Debug, Clone)]
pub struct SceneGroup {
    pub id: String,
    pub pos: Pos2,
    pub label: String,
    pub members: usize,
}

impl SceneGroup {
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.pos, vec2(GROUP_WIDTH as f32, GROUP_HEIGHT as f32))
    }
}

#[derive(Debug, Clone)]
pub struct SceneNote {
    pub id: String,
    pub pos: Pos2,
    pub text: String,
    pub size: Vec2,
}

impl SceneNote {
    pub fn rect(&self) -> Rect {
        Rect::from_min_size(self.pos, self.size)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EdgeKind {
    /// Branch, with its component type name.
    Branch(&'static str),
    /// Conductor, with its kind ("conduction", …).
    Conductor(&'static str),
    /// Moving-boundary interface, with its type ("piston", …).
    Interface(&'static str),
}

/// One end of an edge: where it attaches and how big the body is.
#[derive(Debug, Clone, Copy)]
pub struct Anchor {
    pub center: Pos2,
    pub half: Vec2,
    /// [`id_key`] of what the edge attaches to: the node, ghost or the
    /// collapsed container standing in for a grouped node.  Two edges
    /// between the same two bodies share both keys.
    pub owner: u64,
}

/// A stable 64-bit key for an element id (the edge router compares and
/// orders endpoints by it without holding the strings).
pub fn id_key(id: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    // `DefaultHasher::new` has fixed keys: the same id gives the same key
    // on every run and platform, so routing is deterministic.
    let mut h = std::hash::DefaultHasher::new();
    id.hash(&mut h);
    h.finish()
}

impl Anchor {
    /// The point on the body's boundary facing `side`.
    pub fn side_point(&self, side: Side) -> Pos2 {
        let (dx, dy) = side.outward();
        self.center + vec2(dx as f32 * self.half.x, dy as f32 * self.half.y)
    }
}

#[derive(Debug, Clone)]
pub struct SceneEdge {
    /// The branch's or conductor's id (two namespaces: see [`SceneEdge::key`]).
    pub id: String,
    pub kind: EdgeKind,
    /// Endpoint node (or group) ids.
    pub from: String,
    pub to: String,
    pub a: Anchor,
    pub b: Anchor,
    pub label: String,
    /// How far the drawn curve bows from the straight run at its middle,
    /// world px along the run's left normal `(-d.y, d.x)` (negative: the
    /// other side); 0 is straight.  Set each frame by the edge router
    /// (`route.rs`); everything that draws or hits the edge follows it.
    pub bow: f32,
    /// Which side of a straight run its label takes: +1 along the left
    /// normal, −1 away from curves fanned out beside it (the router's call;
    /// a bowed edge labels the outside of its curve).
    pub label_side: f32,
}

impl SceneEdge {
    /// The edge's id with its kind: a branch and a conductor may share an id.
    pub fn key(&self) -> EdgeId {
        match self.kind {
            EdgeKind::Branch(_) => EdgeId::Branch(self.id.as_str().into()),
            EdgeKind::Conductor(_) => EdgeId::Conductor(self.id.as_str().into()),
            EdgeKind::Interface(_) => EdgeId::Interface(self.id.as_str().into()),
        }
    }

    pub fn orientation(&self) -> ConnectionOrientation {
        connection_orientation(
            CanvasPoint::new(self.a.center.x as f64, self.a.center.y as f64),
            CanvasPoint::new(self.b.center.x as f64, self.b.center.y as f64),
        )
    }

    /// The straight run between the two attachment points.
    pub fn run(&self) -> (Pos2, Pos2) {
        let o = self.orientation();
        (
            self.a.side_point(o.source_side),
            self.b.side_point(o.target_side),
        )
    }

    /// The run's unit direction and left normal (zero for a degenerate run).
    pub fn frame(&self) -> (Vec2, Vec2) {
        let (a, b) = self.run();
        let d = (b - a).normalized();
        if !d.x.is_finite() || !d.y.is_finite() {
            return (Vec2::ZERO, Vec2::ZERO);
        }
        (d, vec2(-d.y, d.x))
    }

    /// The quadratic Bézier's control point: twice the bow off the run's
    /// middle, so the curve's own middle is `bow` off it.  The control
    /// point sits on the perpendicular bisector, so the curve is symmetric:
    /// its parameter 0.5 is its arc-length middle and the tangent there is
    /// the run's direction.
    pub fn control(&self) -> Pos2 {
        let (a, b) = self.run();
        let (_, n) = self.frame();
        a + (b - a) * 0.5 + n * (2.0 * self.bow)
    }

    /// The drawn curve's middle (world): where the symbol and label go.
    pub fn mid_point(&self) -> Pos2 {
        let (a, b) = self.run();
        let (_, n) = self.frame();
        a + (b - a) * 0.5 + n * self.bow
    }

    /// The drawn curve as a polyline, in world px, through `push`: two
    /// points when straight, else as many segments as keep the polyline
    /// within the flattening tolerance of the curve at `zoom`.
    pub fn flatten(&self, zoom: f32, mut push: impl FnMut(Pos2)) {
        let (a, b) = self.run();
        let n = segments_for(self.bow * zoom);
        if n == 1 {
            push(a);
            push(b);
            return;
        }
        let c = self.control();
        for i in 0..=n {
            push(quad(a, c, b, i as f32 / n as f32));
        }
    }

    /// The drawn curve's world bounds.
    pub fn bounds(&self) -> Rect {
        let (a, b) = self.run();
        Rect::from_two_pos(a, b).union(Rect::from_pos(self.mid_point()))
    }

    /// Is `p` (world) within `tol` (world) of the drawn curve?
    pub fn near(&self, p: Pos2, tol: f32, zoom: f32) -> bool {
        if !self.bounds().expand(tol).contains(p) {
            return false;
        }
        let mut prev: Option<Pos2> = None;
        let mut hit = false;
        self.flatten(zoom, |q| {
            if let Some(o) = prev {
                hit |= super::glyphs::near_segment(p, o, q, tol);
            }
            prev = Some(q);
        });
        hit
    }
}

/// The point at `t` of the quadratic Bézier `a`, `c`, `b`.
pub fn quad(a: Pos2, c: Pos2, b: Pos2, t: f32) -> Pos2 {
    let u = 1.0 - t;
    (a.to_vec2() * (u * u) + c.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t)).to_pos2()
}

/// Segments for a symmetric quadratic of peak offset `bow_px` (screen): a
/// uniform-parameter polyline of n segments strays at most `bow / n²` from
/// it (the curve's second derivative is 8 × bow), so n = √(bow / tol).
pub fn segments_for(bow_px: f32) -> usize {
    let h = bow_px.abs();
    if h < 0.05 {
        return 1;
    }
    let n = (h / crate::ui::tokens::diagram::EDGE_FLATTEN_TOLERANCE)
        .sqrt()
        .ceil();
    (n as usize).clamp(2, 64)
}

/// A shaft: drawn as a badge above its member machines, with a spoke to
/// each member's symbol (it is not a node-to-node link).
#[derive(Debug, Clone)]
pub struct SceneShaft {
    pub id: String,
    pub label: String,
    /// Indices into [`Scene::edges`] of the member branches shown here.
    pub members: Vec<usize>,
}

/// A heat exchanger and the branch carrying its other stream: one device
/// with two passes, drawn as a dashed thermal link between the two symbols
/// (the passes need not share a node, so it is no node-to-node edge).
#[derive(Debug, Clone)]
pub struct SceneHxLink {
    /// The exchanger branch.
    pub hx: String,
    /// The branch its `otherBranch` names.
    pub other: String,
    /// Indices into [`Scene::edges`] of the two passes.
    pub hx_edge: usize,
    pub other_edge: usize,
}

/// A two-zone tank: one glyph round its liquid node (bottom) and its
/// ullage node (top).  Both nodes stay ordinary scene nodes, so branches and
/// conductors attach to them as to any node.
#[derive(Debug, Clone)]
pub struct SceneTank {
    pub id: String,
    pub label: String,
    /// Indices into [`Scene::nodes`] of the liquid and the ullage node.
    pub liquid: usize,
    pub ullage: usize,
}

/// The margin of a tank's glyph round its two nodes (world px).
pub const TANK_PAD: f32 = 14.0;

/// How far a shaft's badge sits above its members' symbols (world px).
pub const SHAFT_RISE: f32 = 44.0;

/// A node of another subnetwork shown in a subnetwork tab as a port.
#[derive(Debug, Clone)]
pub struct Ghost {
    /// The real node id.
    pub id: String,
    pub shape: NodeShape,
    pub pos: Pos2,
    pub label: String,
}

#[derive(Debug, Default)]
pub struct Scene {
    /// Normalised depth (0 nearest … 1 farthest) per node id in the 3D view;
    /// empty in the schematic.  Drives the depth fade and stacking order.
    pub depth: HashMap<String, f32>,
    pub nodes: Vec<SceneNode>,
    pub groups: Vec<SceneGroup>,
    pub notes: Vec<SceneNote>,
    pub edges: Vec<SceneEdge>,
    pub ghosts: Vec<Ghost>,
    pub shafts: Vec<SceneShaft>,
    pub hx_links: Vec<SceneHxLink>,
    pub tanks: Vec<SceneTank>,
}

fn depth_of(depth: &HashMap<String, f32>, id: &str) -> f32 {
    depth.get(id).copied().unwrap_or(0.0)
}

/// Overrides for elements being dragged (world top-left positions).
pub type Moved = HashMap<String, Pos2>;

fn note_pixel_size(text: &str, width: Option<f64>, height: Option<f64>) -> Vec2 {
    let w = width.unwrap_or(NOTE_WIDTH) as f32;
    match height {
        Some(h) => vec2(w, h as f32),
        None => {
            // Fit-to-text estimate: ~7 px per char per wrapped line, 15 px per line.
            let chars_per_line = ((w - 16.0) / 6.5).max(8.0) as usize;
            let lines: usize = text
                .split('\n')
                .map(|l| l.chars().count().div_ceil(chars_per_line).max(1))
                .sum();
            vec2(w, (lines as f32 * 15.0 + 20.0).max(NOTE_MIN_HEIGHT as f32))
        }
    }
}

fn label_of(label: &Option<String>, id: &str) -> String {
    label
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or(id)
        .to_string()
}

impl Scene {
    /// Build the scene for the main canvas (`group_tab = None`) or one
    /// subnetwork tab.  `moved` overrides positions of dragged elements.
    ///
    /// `depth` is `Some` in the 3D view: positions in `moved` are then the
    /// projected placements.  Physical space has no collapsed-subnetwork box,
    /// so the main canvas places every node by its own position and drops the
    /// containers and notes (both schematic-only constructs).
    pub fn build(
        cfg: &NetworkConfig,
        group_tab: Option<&str>,
        vis: &CanvasVisibility,
        moved: &Moved,
        depth: Option<&HashMap<String, f32>>,
    ) -> Scene {
        let physical = depth.is_some();
        let mut scene = Scene::default();
        let at = |id: &str, x: f64, y: f64| moved.get(id).copied().unwrap_or_else(|| p(x, y));
        let in_scope = |g: &Option<String>| match group_tab {
            None => physical || g.is_none(),
            Some(t) => g.as_deref() == Some(t),
        };

        // Group of every node (fluid + solid), for edge anchoring.
        let mut group_of: HashMap<&str, &str> = HashMap::new();
        for n in &cfg.nodes {
            if let Some(g) = &n.group {
                group_of.insert(n.id.as_str(), g.as_str());
            }
        }
        for n in cfg.solid_nodes.iter().flatten() {
            if let Some(g) = &n.group {
                group_of.insert(n.id.as_str(), g.as_str());
            }
        }

        if vis.fluid_nodes {
            let storage = crate::state::default_series::storage_nodes(cfg);
            for n in cfg.nodes.iter().filter(|n| in_scope(&n.group)) {
                let shape = match n.node_type {
                    NodeKind::Internal => NodeShape::Internal,
                    NodeKind::Boundary => NodeShape::Boundary,
                };
                scene.nodes.push(SceneNode {
                    id: n.id.to_string(),
                    shape,
                    pos: at(n.id.as_str(), n.x, n.y),
                    label: label_of(&n.label, n.id.as_str()),
                    pinned: shape == NodeShape::Boundary || storage.iter().any(|v| *v == n.id),
                });
            }
        }
        if vis.thermal_nodes {
            for n in cfg
                .solid_nodes
                .iter()
                .flatten()
                .filter(|n| in_scope(&n.group))
            {
                let shape = if n.solid_type == SolidKind::Ambient {
                    NodeShape::Ambient
                } else {
                    NodeShape::Solid
                };
                scene.nodes.push(SceneNode {
                    id: n.id.to_string(),
                    shape,
                    pos: at(n.id.as_str(), n.x, n.y),
                    label: label_of(&n.label, n.id.as_str()),
                    pinned: shape == NodeShape::Ambient,
                });
            }
        }
        if group_tab.is_none() && !physical {
            for g in cfg.groups.iter().flatten() {
                let members = group_of.values().filter(|gid| **gid == g.id).count();
                scene.groups.push(SceneGroup {
                    id: g.id.clone(),
                    pos: at(&g.id, g.x, g.y),
                    label: label_of(&Some(g.label.clone()), &g.id),
                    members,
                });
            }
        }
        for n in cfg
            .notes
            .iter()
            .flatten()
            .filter(|n| !physical && in_scope(&n.group))
        {
            let size = note_pixel_size(&n.text, n.width, n.height);
            scene.notes.push(SceneNote {
                id: n.id.clone(),
                pos: at(&n.id, n.x, n.y),
                text: n.text.clone(),
                size,
            });
        }

        // Anchors for every endpoint id, honouring the subnetwork rules.
        let node_by_id: HashMap<&str, &SceneNode> =
            scene.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let group_by_id: HashMap<&str, &SceneGroup> =
            scene.groups.iter().map(|g| (g.id.as_str(), g)).collect();
        // Raw positions of out-of-scope nodes (for ghosts).
        let raw_pos = |id: &str| -> Option<(NodeShape, Pos2, String)> {
            if let Some(n) = cfg.nodes.iter().find(|n| n.id == id) {
                let shape = if n.node_type == NodeKind::Boundary {
                    NodeShape::Boundary
                } else {
                    NodeShape::Internal
                };
                return Some((shape, at(id, n.x, n.y), label_of(&n.label, id)));
            }
            let n = cfg.solid_nodes.iter().flatten().find(|n| n.id == id)?;
            let shape = if n.solid_type == SolidKind::Ambient {
                NodeShape::Ambient
            } else {
                NodeShape::Solid
            };
            Some((shape, at(id, n.x, n.y), label_of(&n.label, id)))
        };

        let mut ghosts: Vec<Ghost> = Vec::new();
        let centroid = if scene.nodes.is_empty() {
            pos2(f32::NAN, f32::NAN)
        } else {
            let sum = scene
                .nodes
                .iter()
                .fold(Vec2::ZERO, |a, n| a + n.center().to_vec2());
            (sum / scene.nodes.len() as f32).to_pos2()
        };
        let mut anchor_for = |id: &str| -> Option<Anchor> {
            if let Some(n) = node_by_id.get(id) {
                let half = n.size() / 2.0;
                return Some(Anchor {
                    center: n.center(),
                    half: vec2(half, half),
                    owner: id_key(&n.id),
                });
            }
            match group_tab {
                None => {
                    // A grouped node attaches to its container.
                    let g = group_by_id.get(group_of.get(id)?)?;
                    Some(Anchor {
                        center: g.rect().center(),
                        half: vec2(GROUP_WIDTH as f32 / 2.0, GROUP_HEIGHT as f32 / 2.0),
                        owner: id_key(&g.id),
                    })
                }
                Some(_) => {
                    // An external node becomes a ghost port beside the members.
                    let (shape, raw, label) = raw_pos(id)?;
                    let half = shape.size() / 2.0;
                    // Park the port a bounded distance from the members, in the
                    // direction of the external node, so it stays on screen.
                    let pos = if centroid.is_finite() {
                        let d = raw - centroid;
                        let len = d.length();
                        if len > 220.0 {
                            centroid + d * (220.0 / len)
                        } else {
                            raw
                        }
                    } else {
                        raw
                    };
                    if !ghosts.iter().any(|g| g.id == id) {
                        ghosts.push(Ghost {
                            id: id.to_string(),
                            shape,
                            pos,
                            label,
                        });
                    }
                    let g = ghosts.iter().find(|g| g.id == id)?;
                    Some(Anchor {
                        center: g.pos + vec2(half, half),
                        half: vec2(half, half),
                        owner: id_key(&g.id),
                    })
                }
            }
        };

        let mut edges = Vec::new();
        if vis.fluid_branches {
            for b in &cfg.branches {
                let (ga, gb) = (group_of.get(b.from.as_str()), group_of.get(b.to.as_str()));
                let visible = match group_tab {
                    None => physical || !(ga.is_some() && ga == gb),
                    Some(t) => ga == Some(&t) || gb == Some(&t),
                };
                if !visible {
                    continue;
                }
                let (Some(a), Some(c)) = (anchor_for(b.from.as_str()), anchor_for(b.to.as_str()))
                else {
                    continue;
                };
                edges.push(SceneEdge {
                    id: b.id.to_string(),
                    kind: EdgeKind::Branch(b.component.type_name()),
                    from: b.from.to_string(),
                    to: b.to.to_string(),
                    a,
                    b: c,
                    label: label_of(&b.label, b.id.as_str()),
                    bow: 0.0,
                    label_side: 1.0,
                });
            }
        }
        for k in cfg.conductors.iter().flatten() {
            let shown = match k.spec.kind() {
                // Heat pipes and thermoelectric modules are solid-to-solid
                // ties, shown and hidden with conduction.
                "conduction" | "heatPipe" | "thermoelectric" => vis.conduction,
                "convection" => vis.convection,
                _ => vis.radiation,
            };
            if !shown {
                continue;
            }
            let (ga, gb) = (group_of.get(k.from.as_str()), group_of.get(k.to.as_str()));
            let visible = match group_tab {
                None => physical || !(ga.is_some() && ga == gb),
                Some(t) => ga == Some(&t) || gb == Some(&t),
            };
            if !visible {
                continue;
            }
            let (Some(a), Some(c)) = (anchor_for(k.from.as_str()), anchor_for(k.to.as_str()))
            else {
                continue;
            };
            edges.push(SceneEdge {
                id: k.id.to_string(),
                kind: EdgeKind::Conductor(k.spec.kind()),
                from: k.from.to_string(),
                to: k.to.to_string(),
                a,
                b: c,
                label: label_of(&k.label, k.id.as_str()),
                bow: 0.0,
                label_side: 1.0,
            });
        }
        for itf in cfg.interfaces.iter().flatten() {
            if !vis.fluid_branches {
                break;
            }
            let (ga, gb) = (
                group_of.get(itf.from.as_str()),
                group_of.get(itf.to.as_str()),
            );
            let visible = match group_tab {
                None => physical || !(ga.is_some() && ga == gb),
                Some(t) => ga == Some(&t) || gb == Some(&t),
            };
            if !visible {
                continue;
            }
            let (Some(a), Some(c)) = (anchor_for(itf.from.as_str()), anchor_for(itf.to.as_str()))
            else {
                continue;
            };
            edges.push(SceneEdge {
                id: itf.id.to_string(),
                kind: EdgeKind::Interface(itf.kind.as_str()),
                from: itf.from.to_string(),
                to: itf.to.to_string(),
                a,
                b: c,
                label: label_of(&itf.label, itf.id.as_str()),
                bow: 0.0,
                label_side: 1.0,
            });
        }
        let mut shafts = Vec::new();
        for s in cfg.shafts.iter().flatten() {
            if !vis.fluid_branches {
                break;
            }
            let members: Vec<usize> = s
                .members
                .iter()
                .filter_map(|m| {
                    edges.iter().position(|e| {
                        matches!(e.kind, EdgeKind::Branch(_)) && e.id == m.branch.as_str()
                    })
                })
                .collect();
            if members.is_empty() {
                continue;
            }
            shafts.push(SceneShaft {
                id: s.id.clone(),
                label: label_of(&s.label, &s.id),
                members,
            });
        }
        let branch_at = |id: &str| {
            edges
                .iter()
                .position(|e| matches!(e.kind, EdgeKind::Branch(_)) && e.id == id)
        };
        let hx_links: Vec<SceneHxLink> = crate::state::hx_ui::exchanger_pairs(cfg)
            .into_iter()
            .filter_map(|(hx, other)| {
                Some(SceneHxLink {
                    hx: hx.to_string(),
                    other: other.to_string(),
                    hx_edge: branch_at(hx)?,
                    other_edge: branch_at(other)?,
                })
            })
            .collect();
        scene.edges = edges;
        scene.ghosts = ghosts;
        scene.shafts = shafts;
        scene.hx_links = hx_links;
        // A tank is drawn where both its zones are; the 3D view places the
        // two nodes by their own positions and draws no glyph round them.
        if !physical {
            let at = |id: &str| scene.nodes.iter().position(|n| n.id == id);
            scene.tanks = cfg
                .tanks
                .iter()
                .flatten()
                .filter_map(|t| {
                    Some(SceneTank {
                        id: t.id.to_string(),
                        label: label_of(&t.label, t.id.as_str()),
                        liquid: at(t.liquid.as_str())?,
                        ullage: at(t.ullage.as_str())?,
                    })
                })
                .collect();
        }
        if let Some(depth) = depth {
            scene.depth = depth.clone();
            // Nearest first: hit testing takes the first match, painting walks
            // the list backwards (painter's algorithm).
            scene.nodes.sort_by(|a, b| {
                let (ta, tb) = (depth_of(depth, &a.id), depth_of(depth, &b.id));
                ta.total_cmp(&tb)
            });
        }
        scene
    }

    pub fn is_physical(&self) -> bool {
        !self.depth.is_empty()
    }

    /// Opacity of a node in the 3D view (1 in the schematic).
    pub fn node_opacity(&self, id: &str) -> f32 {
        if self.depth.is_empty() {
            return 1.0;
        }
        depth_opacity(depth_of(&self.depth, id) as f64) as f32
    }

    /// Opacity of an edge: the mean of its endpoints' (1 in the schematic).
    pub fn edge_opacity(&self, e: &SceneEdge) -> f32 {
        if self.depth.is_empty() {
            return 1.0;
        }
        let t = (depth_of(&self.depth, &e.from) + depth_of(&self.depth, &e.to)) / 2.0;
        depth_opacity(t as f64) as f32
    }

    /// World bounds of everything drawn (for fit-to-view and the minimap).
    pub fn bounds(&self) -> Option<Rect> {
        let mut r: Option<Rect> = None;
        let mut add = |rect: Rect| {
            r = Some(r.map_or(rect, |r| r.union(rect)));
        };
        for n in &self.nodes {
            add(n.rect());
        }
        for g in &self.groups {
            add(g.rect());
        }
        for n in &self.notes {
            add(n.rect());
        }
        for g in &self.ghosts {
            add(Rect::from_min_size(
                g.pos,
                vec2(g.shape.size(), g.shape.size()),
            ));
        }
        for t in &self.tanks {
            if let Some(rect) = self.tank_rect(t) {
                add(rect);
            }
        }
        r
    }

    /// The world rect of a tank's glyph: its two nodes and a margin.
    pub fn tank_rect(&self, t: &SceneTank) -> Option<Rect> {
        let a = self.nodes.get(t.liquid)?.rect();
        let b = self.nodes.get(t.ullage)?.rect();
        Some(a.union(b).expand(TANK_PAD))
    }

    /// A shaft's badge centre and its members' symbol centres (world),
    /// following this frame's routing: the badge sits at the members'
    /// centroid, lifted [`SHAFT_RISE`] when that is on or near a member's
    /// symbol (one member, or members in a row).
    pub fn shaft_geometry(&self, s: &SceneShaft) -> (Pos2, Vec<Pos2>) {
        let mids: Vec<Pos2> = s
            .members
            .iter()
            .filter_map(|i| self.edges.get(*i))
            .map(SceneEdge::mid_point)
            .collect();
        let n = mids.len().max(1) as f32;
        let c = (mids.iter().fold(Vec2::ZERO, |a, p| a + p.to_vec2()) / n).to_pos2();
        let crowded = mids.iter().any(|m| (*m - c).length() < SHAFT_RISE);
        let badge = if crowded {
            c - vec2(0.0, SHAFT_RISE)
        } else {
            c
        };
        (badge, mids)
    }

    /// The symbol centres of an exchanger's two passes (world), following
    /// this frame's routing.
    pub fn hx_link_geometry(&self, l: &SceneHxLink) -> Option<(Pos2, Pos2)> {
        Some((
            self.edges.get(l.hx_edge)?.mid_point(),
            self.edges.get(l.other_edge)?.mid_point(),
        ))
    }

    /// Put the labels of an exchanger's two straight passes on the side away
    /// from the other pass, clear of the link between them.
    pub fn orient_hx_pass_labels(&mut self) {
        for k in 0..self.hx_links.len() {
            let (h, o) = (self.hx_links[k].hx_edge, self.hx_links[k].other_edge);
            for (me, other) in [(h, o), (o, h)] {
                let Some(toward) = self.edges.get(other).map(SceneEdge::mid_point) else {
                    continue;
                };
                let Some(e) = self.edges.get_mut(me) else {
                    continue;
                };
                if e.bow != 0.0 {
                    continue;
                }
                let (_, n) = e.frame();
                e.label_side = if (e.mid_point() - toward).dot(n) >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
            }
        }
    }

    /// The link `branch` is a pass of.
    pub fn hx_link_of(&self, branch: &str) -> Option<&SceneHxLink> {
        self.hx_links
            .iter()
            .find(|l| l.hx == branch || l.other == branch)
    }

    pub fn element_count(&self) -> usize {
        self.nodes.len() + self.edges.len()
    }
}

#[allow(dead_code)]
pub fn origin_of(rect: Rect) -> Pos2 {
    pos2(rect.min.x, rect.min.y)
}
