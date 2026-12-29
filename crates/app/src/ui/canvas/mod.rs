//! The node-and-branch canvas: navigation (scroll / Space-drag / middle-drag
//! pans, pinch or Ctrl/Cmd+scroll zooms), selection (click, Shift-click, box
//! drag), drag-to-move, port drags that connect (or extend into a new node),
//! the type chip, notes, subnetwork containers and tabs.  There are no modes:
//! a plain drag on empty canvas draws a selection box.  Geometry and painting
//! live in the sibling modules; this one owns the interaction state machine.

pub(crate) mod glyphs;
mod header;
mod overlays;
mod paint;
mod physical;
mod result_paint;
mod result_panels;
mod route;
mod scene;
mod view;

use std::collections::{HashMap, HashSet};

use egui::{CursorIcon, Id, Key, PointerButton, Pos2, Rect, Sense, Ui, Vec2, vec2};
use openflume_core::schema::NodeId;

pub use overlays::{CanvasRequest, ChooserState, LINK_ON_SHAFT, PlaceKind, TypeChip};
use paint::{
    DrawnEdges, LabelScratch, PaintCtx, draw_grid, draw_ground_grid, draw_handles, draw_scene,
    handle_points,
};
pub use paint::{Hit, LabelOwner, PlacedLabel};
use scene::{EdgeKind, Scene};
pub use view::View;
use view::p;

use crate::state::canvas_geometry::*;
use crate::state::ground_grid::{GridPiece, ground_grid};
use crate::state::parts::{PartKind, part_for_shortcut, parts_catalog};
use crate::state::selection::{EntityKind, MultiItem, Selection};
use crate::state::store::{CanvasView, Placement, Store};
use crate::ui::theme;

/// Port reveal distance: a node's ports show while the pointer is this close
/// to its outline (screen px).
const PORT_REVEAL: f32 = 24.0;
/// Hit radius of a port (screen px).
const PORT_HIT: f32 = 12.0;
/// A port drag released within this distance of a node's outline joins it
/// instead of creating a new node (screen px).
const DROP_SNAP: f32 = 24.0;
/// A port drag shorter than this is a click, not a request for a new node.
const MIN_EXTEND_DRAG: f32 = 12.0;

/// Something being dragged.
#[derive(Debug, Clone)]
enum Drag {
    /// Moving elements: key → start top-left (world); the pointer's world start.
    Move {
        start_pointer: Pos2,
        items: Vec<(String, Pos2)>,
        current: HashMap<String, Pos2>,
        moved: bool,
    },
    /// From a node's port: release on a node joins, on empty canvas extends.
    Connect {
        from: String,
        from_center: Pos2,
        start: Pos2,
    },
    /// A selection box; `additive` (Shift) adds to the selection.
    Marquee { start: Pos2, additive: bool },
    /// Panning with Space held (middle / secondary drags pan without state).
    Pan,
    /// Spinning the 3D camera (a primary drag in the physical view).
    Orbit,
    ResizeNote {
        id: String,
        start_size: Vec2,
        start_pointer: Pos2,
    },
}

/// The Parts panel's presentation state (the panel draws in the left dock
/// but arms and places through the canvas).
#[derive(Debug, Clone, Default)]
pub struct PartsUi {
    pub query: String,
    /// Sections showing their advanced parts.
    pub expanded: HashSet<crate::state::parts::PartGroup>,
    /// Focus the search field on the next frame (`/`).
    pub focus_search: bool,
}

/// Per-canvas transient state (one instance per app; views are per tab).
pub struct CanvasState {
    views: HashMap<Option<String>, View>,
    /// `(epoch, physical)` each tab was last fitted for: a wholesale
    /// replacement and entering / leaving the 3D view both refit.
    fitted_epoch: HashMap<Option<String>, (u64, bool)>,
    /// The automatic fit of each tab and the canvas size it was made for,
    /// while the user has not moved the view since (see `show`).
    auto_fit: HashMap<Option<String>, (View, Vec2)>,
    /// A camera preset or view toggle asked for a refit.
    pub refit: bool,
    drag: Option<Drag>,
    hover: Option<Hit>,
    pub chooser: Option<ChooserState>,
    pub connect_error: Option<String>,
    editing_note: Option<String>,
    /// A part being dragged in from the Parts panel.
    pub placing: Option<PartKind>,
    /// A node-like part clicked in the Parts panel: the next canvas click
    /// places it (Esc releases).
    pub place_armed: Option<PlaceKind>,
    /// The type chip of a fresh connection.
    pub type_chip: Option<TypeChip>,
    context: Option<overlays::ContextMenu>,
    /// A node just created by a port drag, kept in view for a few frames (the
    /// inspector that opens for the new connection narrows the canvas).
    reveal: Option<(String, u8)>,
    pub parts: PartsUi,
    pub rect: Rect,
    /// Where the view cluster was drawn (layout tests).
    pub cluster_rect: Rect,
    last_focus_nonce: u64,
    /// The label declutter pass's buffers and what it drew last frame.
    labels: LabelScratch,
    /// The 3D ground grid drawn last frame (a buffer reused every frame).
    ground: Vec<GridPiece>,
    /// How many 2D grid lines were drawn last frame.
    grid_lines_2d: usize,
    /// The edge router's buffers and side memory.
    router: route::EdgeRouter,
    /// The edges drawn last frame (screen polylines).
    edge_paths: DrawnEdges,
    /// Result colouring and readouts, rebuilt when their inputs change.
    result_paint: result_paint::ResultPaintMemo,
}

impl Default for CanvasState {
    fn default() -> Self {
        CanvasState {
            views: HashMap::new(),
            fitted_epoch: HashMap::new(),
            auto_fit: HashMap::new(),
            refit: false,
            drag: None,
            hover: None,
            chooser: None,
            connect_error: None,
            editing_note: None,
            placing: None,
            place_armed: None,
            type_chip: None,
            context: None,
            reveal: None,
            parts: PartsUi::default(),
            rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            cluster_rect: Rect::NOTHING,
            last_focus_nonce: 0,
            labels: LabelScratch::default(),
            ground: Vec::new(),
            grid_lines_2d: 0,
            router: route::EdgeRouter::default(),
            edge_paths: DrawnEdges::default(),
            result_paint: Default::default(),
        }
    }
}

fn tab_key(group: Option<&str>) -> Option<String> {
    group.map(str::to_string)
}

impl CanvasState {
    pub fn view_for(&mut self, group: Option<&str>) -> &mut View {
        self.views.entry(tab_key(group)).or_default()
    }

    /// The names and readouts drawn on the canvas in the last frame, after
    /// decluttering (layout tests).
    /// The pieces of the 3D ground grid drawn last frame (empty in 2D or
    /// with the grid off).
    pub fn ground_grid_pieces(&self) -> &[GridPiece] {
        &self.ground
    }

    /// How many 2D grid lines were drawn last frame (0 in 3D or with the
    /// grid off).
    pub fn grid_lines_2d(&self) -> usize {
        self.grid_lines_2d
    }

    /// The element under the pointer last frame (hover highlight).
    pub fn hovered(&self) -> Option<&Hit> {
        self.hover.as_ref()
    }

    pub fn drawn_labels(&self) -> &[PlacedLabel] {
        &self.labels.placed
    }

    /// The edges drawn last frame: id and screen polyline (two points for
    /// a straight edge), after routing (layout tests).
    pub fn drawn_edges(&self) -> impl Iterator<Item = (&str, &[Pos2])> {
        self.edge_paths.iter()
    }

    /// The heat-exchanger links drawn last frame: the exchanger and the two
    /// symbol centres (screen).
    pub fn drawn_hx_links(&self) -> Vec<(String, Pos2, Pos2)> {
        self.edge_paths
            .hx
            .iter()
            .map(|l| (l.id.clone(), l.a, l.b))
            .collect()
    }

    /// The exchangers whose link (and both passes) were highlighted last
    /// frame.
    pub fn highlighted_hx_links(&self) -> Vec<String> {
        self.edge_paths
            .hx
            .iter()
            .filter(|l| l.highlighted)
            .map(|l| l.id.clone())
            .collect()
    }

    /// The result written on exchanger `id`'s link last frame.
    pub fn hx_link_readout(&self, id: &str) -> Option<&str> {
        self.edge_paths
            .hx
            .iter()
            .find(|l| l.id == id)?
            .readout
            .as_deref()
    }

    /// Was exchanger `id`'s link colored by the result last frame?
    pub fn hx_link_tinted(&self, id: &str) -> bool {
        self.edge_paths.hx.iter().any(|l| l.id == id && l.tinted)
    }

    /// How many edge bundles the router curved last frame.
    pub fn bowed_bundles(&self) -> usize {
        self.router.bowed
    }
}

/// The entity kind an edge of the scene stands for.
fn edge_entity(kind: &EdgeKind) -> EntityKind {
    match kind {
        EdgeKind::Branch(_) => EntityKind::Branch,
        EdgeKind::Conductor(_) => EntityKind::Conductor,
        EdgeKind::Interface(_) => EntityKind::Interface,
    }
}

fn hit_test(scene: &Scene, world: Pos2, zoom: f32, kind_filter_edges: bool) -> Option<Hit> {
    let slop = 5.0 / zoom;
    for n in &scene.nodes {
        if n.rect().expand(slop).contains(world) {
            return Some(Hit::Node(n.id.clone()));
        }
    }
    for g in &scene.ghosts {
        if Rect::from_min_size(g.pos, vec2(g.shape.size(), g.shape.size()))
            .expand(slop)
            .contains(world)
        {
            return Some(Hit::Ghost(g.id.clone()));
        }
    }
    for n in scene.notes.iter().rev() {
        if n.rect().contains(world) {
            return Some(Hit::Note(n.id.clone()));
        }
    }
    if kind_filter_edges {
        // A shaft's badge sits over the branches it drives.
        let r = glyphs::SHAFT_BADGE_RADIUS.max(5.0 / zoom) + slop;
        for s in scene.shafts.iter().rev() {
            let (badge, _) = scene.shaft_geometry(s);
            if (world - badge).length() <= r * 1.5 {
                return Some(Hit::Shaft(s.id.clone()));
            }
        }
    }
    if kind_filter_edges {
        let tol = EDGE_INTERACTION_WIDTH as f32 / 2.0 / zoom;
        for e in scene.edges.iter().rev() {
            if e.near(world, tol.max(6.0 / zoom), zoom) {
                return Some(match e.kind {
                    EdgeKind::Branch(_) => Hit::Branch(e.id.clone()),
                    EdgeKind::Conductor(_) => Hit::Conductor(e.id.clone()),
                    EdgeKind::Interface(_) => Hit::Interface(e.id.clone()),
                });
            }
        }
    }
    if kind_filter_edges {
        // A heat exchanger's link picks the exchanger.
        let tol = 4.0 / zoom;
        for l in scene.hx_links.iter().rev() {
            if let Some((a, b)) = scene.hx_link_geometry(l)
                && glyphs::near_segment(world, a, b, tol)
            {
                return Some(Hit::Branch(l.hx.clone()));
            }
        }
    }
    if kind_filter_edges {
        // Then its spokes, under every edge.
        let tol = 4.0 / zoom;
        for s in scene.shafts.iter().rev() {
            let (badge, mids) = scene.shaft_geometry(s);
            if mids
                .iter()
                .any(|m| glyphs::near_segment(world, badge, *m, tol))
            {
                return Some(Hit::Shaft(s.id.clone()));
            }
        }
    }
    // A tank's glyph round its two zones, under everything drawn in it.
    for t in scene.tanks.iter().rev() {
        if scene.tank_rect(t).is_some_and(|r| r.contains(world)) {
            return Some(Hit::Tank(t.id.clone()));
        }
    }
    for g in scene.groups.iter().rev() {
        if g.rect().contains(world) {
            return Some(Hit::Group(g.id.clone()));
        }
    }
    None
}

/// Select what was hit (single selection; Shift toggles within a multi).
fn select_hit(store: &mut Store, scene: &Scene, hit: &Hit, additive: bool) {
    let item = match hit {
        Hit::Node(id) => scene.nodes.iter().find(|n| &n.id == id).map(|n| {
            if n.shape.is_thermal() {
                MultiItem::SolidNode(id.clone().into())
            } else {
                MultiItem::Node(id.clone().into())
            }
        }),
        Hit::Branch(id) => Some(MultiItem::Branch(id.clone().into())),
        Hit::Conductor(id) => Some(MultiItem::Conductor(id.clone().into())),
        Hit::Interface(id) => Some(MultiItem::Interface(id.clone().into())),
        _ => None,
    };
    if additive && let Some(item) = item {
        let mut items: Vec<MultiItem> = match store.selection().clone() {
            Selection::Multi(items) => items,
            Selection::None => vec![],
            other => match other {
                Selection::Node(id) => vec![MultiItem::Node(id)],
                Selection::SolidNode(id) => vec![MultiItem::SolidNode(id)],
                Selection::Branch(id) => vec![MultiItem::Branch(id)],
                Selection::Conductor(id) => vec![MultiItem::Conductor(id)],
                Selection::Interface(id) => vec![MultiItem::Interface(id)],
                _ => vec![],
            },
        };
        if let Some(i) = items.iter().position(|x| x == &item) {
            items.remove(i);
        } else {
            items.push(item);
        }
        let nodes: Vec<NodeId> = items
            .iter()
            .filter_map(|i| match i {
                MultiItem::Node(id) | MultiItem::SolidNode(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        store.set_canvas_selection(nodes);
        store.set_selection(match items.len() {
            0 => Selection::None,
            1 => items[0].as_selection(),
            _ => Selection::Multi(items),
        });
        return;
    }
    let sel = match hit {
        Hit::Node(id) => {
            if scene
                .nodes
                .iter()
                .any(|n| &n.id == id && n.shape.is_thermal())
            {
                Selection::SolidNode(id.clone().into())
            } else {
                Selection::Node(id.clone().into())
            }
        }
        Hit::Ghost(id) => {
            // A ghost port selects the real node it stands for.
            if store
                .config()
                .solid_nodes
                .iter()
                .flatten()
                .any(|n| &n.id == id)
            {
                Selection::SolidNode(id.clone().into())
            } else {
                Selection::Node(id.clone().into())
            }
        }
        Hit::Group(id) => Selection::Group(id.clone()),
        Hit::Note(id) => Selection::Note(id.clone()),
        Hit::Branch(id) => Selection::Branch(id.clone().into()),
        Hit::Conductor(id) => Selection::Conductor(id.clone().into()),
        Hit::Interface(id) => Selection::Interface(id.clone().into()),
        Hit::Shaft(id) => Selection::Shaft(id.clone()),
        Hit::Tank(id) => Selection::Tank(id.clone().into()),
    };
    store.set_selection(sel);
}

fn selected_item_keys(store: &Store, scene: &Scene) -> Vec<String> {
    let mut keys: Vec<String> = store
        .canvas_selection()
        .iter()
        .map(NodeId::to_string)
        .collect();
    match store.selection() {
        Selection::Group(id) | Selection::Note(id) => keys.push(id.clone()),
        Selection::Node(id) | Selection::SolidNode(id) if !keys.iter().any(|v| *v == *id) => {
            keys.push(id.to_string())
        }
        Selection::Multi(items) => {
            for i in items {
                if let MultiItem::Node(id) | MultiItem::SolidNode(id) = i
                    && !keys.iter().any(|v| *v == *id)
                {
                    keys.push(id.to_string());
                }
            }
        }
        // A selected tank moves as its two zones.
        Selection::Tank(id) => {
            if let Some(t) = store.config().tanks.iter().flatten().find(|t| &t.id == id) {
                for zone in [&t.liquid, &t.ullage] {
                    if !keys.iter().any(|v| *v == *zone) {
                        keys.push(zone.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    let present: HashSet<&str> = scene
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .chain(scene.groups.iter().map(|g| g.id.as_str()))
        .chain(scene.notes.iter().map(|n| n.id.as_str()))
        .collect();
    keys.retain(|k| present.contains(k.as_str()));
    keys.dedup();
    keys
}

fn element_origin(scene: &Scene, key: &str) -> Option<Pos2> {
    scene
        .nodes
        .iter()
        .find(|n| n.id == key)
        .map(|n| n.pos)
        .or_else(|| scene.groups.iter().find(|g| g.id == key).map(|g| g.pos))
        .or_else(|| scene.notes.iter().find(|n| n.id == key).map(|n| n.pos))
}

/// Snap a moved element onto the grid by its own rendering rule: nodes and
/// groups by centre, notes by corner.
fn snapped(scene: &Scene, key: &str, pos: Pos2) -> Pos2 {
    let (w, h, corner) = if let Some(n) = scene.nodes.iter().find(|n| n.id == key) {
        (n.size() as f64, n.size() as f64, false)
    } else if scene.groups.iter().any(|g| g.id == key) {
        (GROUP_WIDTH, GROUP_HEIGHT, false)
    } else {
        (0.0, 0.0, true)
    };
    let origin = CanvasPoint::new(pos.x as f64, pos.y as f64);
    let s = if corner {
        snap_point_to_grid(origin)
    } else {
        snap_origin_to_grid(origin, w, h)
    };
    p(s.x, s.y)
}

/// Draw and drive the canvas for the main tab (`group_tab = None`) or one
/// subnetwork tab.  Requests that need app-level UI (dialogs, model views) are
/// appended to `requests`.
///
/// `issues` are the live validation issues (the header's next-step pill reads
/// them) and `busy` is true while a solve or a sweep holds the solver.
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    issues: &[String],
    busy: bool,
    requests: &mut Vec<CanvasRequest>,
) {
    let full = ui.available_rect_before_wrap();
    // A second header row when the colour controls do not fit beside the
    // Fluid / Mode / next-step chips (decided by the previous frame).
    let header_h = header::HEADER_HEIGHT * f32::from(result_panels::header_rows(ui, group_tab));
    let header_rect = Rect::from_min_size(full.min, vec2(full.width(), header_h));
    let rect = Rect::from_min_max(egui::pos2(full.min.x, header_rect.max.y), full.max);
    let header_used = header::show(
        &mut ui.new_child(egui::UiBuilder::new().max_rect(header_rect)),
        store,
        issues,
        busy,
        requests,
    );
    st.rect = rect;
    let response = ui.interact(
        rect,
        Id::unique(("canvas", group_tab)),
        Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    let key = tab_key(group_tab);
    let epoch = store.config_epoch();

    // The 3D view re-places every node by its physical position.
    let physical = store.view.canvas_view == CanvasView::Physical;
    let projected = physical.then(|| physical::project_config(store.config(), store.view.camera3d));
    // Moved overrides: the projected placements, or a live drag preview.
    let moved: HashMap<String, Pos2> = match (&projected, &st.drag) {
        (Some(p), _) => p.tops.clone(),
        (None, Some(Drag::Move { current, .. })) => current.clone(),
        _ => HashMap::new(),
    };
    let vis = store.prefs.canvas_visibility;
    let mut scene = Scene::build(
        store.config(),
        group_tab,
        &vis,
        &moved,
        projected.as_ref().map(|p| &p.depth),
    );

    // Fit once per epoch and tab (a wholesale replacement or variant switch),
    // never on incremental edits; and again when the 3D view is entered or left
    // or a camera preset is picked.  Orbiting deliberately does NOT refit:
    // doing so on every drag frame would pull the model around under the pointer.
    let refit = std::mem::take(&mut st.refit);
    if refit || st.fitted_epoch.get(&key) != Some(&(epoch, physical)) {
        st.fitted_epoch.insert(key.clone(), (epoch, physical));
        let v = scene
            .bounds()
            .map(|b| View::fit(b, rect.size()))
            .unwrap_or_default();
        st.views.insert(key.clone(), v);
        st.auto_fit.insert(key.clone(), (v, rect.size()));
    } else if let Some((fitted, size)) = st.auto_fit.get(&key).copied() {
        // The canvas got shorter or taller (the results dock opened or was
        // resized, the header took a second row) and the user has not moved
        // the view since it was fitted: fit again, so the network stays in
        // view.  A width change (the inspector opening on a selection) keeps
        // the view: selecting must not move the diagram.
        let current = st.views.get(&key).copied();
        if current != Some(fitted) {
            st.auto_fit.remove(&key);
        } else if (size.y - rect.height()).abs() > 0.5 {
            let v = scene
                .bounds()
                .map(|b| View::fit(b, vec2(size.x, rect.height())))
                .unwrap_or_default();
            st.views.insert(key.clone(), v);
            st.auto_fit
                .insert(key.clone(), (v, vec2(size.x, rect.height())));
        }
    }
    // Focus requests ("jump to").
    if let Some(req) = store.view.canvas_focus_request.clone()
        && req.nonce != st.last_focus_nonce
    {
        st.last_focus_nonce = req.nonce;
        let target = match req.kind {
            EntityKind::Node | EntityKind::SolidNode => scene
                .nodes
                .iter()
                .find(|n| n.id == req.id)
                .map(|n| n.center()),
            EntityKind::Group => scene
                .groups
                .iter()
                .find(|g| g.id == req.id)
                .map(|g| g.rect().center()),
            EntityKind::Note => scene
                .notes
                .iter()
                .find(|n| n.id == req.id)
                .map(|n| n.rect().center()),
            EntityKind::Shaft => scene
                .shafts
                .iter()
                .find(|s| s.id == req.id)
                .map(|s| scene.shaft_geometry(s).0),
            EntityKind::Tank => scene
                .tanks
                .iter()
                .find(|t| t.id == req.id)
                .and_then(|t| scene.tank_rect(t))
                .map(|r| r.center()),
            EntityKind::Branch | EntityKind::Conductor | EntityKind::Interface => scene
                .edges
                .iter()
                .find(|e| e.id == req.id && edge_entity(&e.kind) == req.kind)
                .map(|e| {
                    let (a, b) = e.run();
                    a + (b - a) * 0.5
                }),
        };
        if let Some(t) = target {
            let v = st.views.entry(key.clone()).or_default();
            v.zoom = v.zoom.max(0.6);
            v.center_on(t, rect.size());
        }
        store.clear_canvas_focus_request();
    }
    let mut view = *st.views.entry(key.clone()).or_default();

    // Keep a freshly extended node in view (the inspector opening for its
    // connection narrows the canvas a frame later), unless a drag is on.
    if let Some((id, frames)) = st.reveal.take()
        && st.drag.is_none()
    {
        if let Some(n) = scene.nodes.iter().find(|n| n.id == id) {
            let r = Rect::from_min_max(
                view.to_screen(rect.min, n.rect().min),
                view.to_screen(rect.min, n.rect().max),
            )
            .expand(48.0);
            let inner = rect.shrink(8.0);
            let mut d = Vec2::ZERO;
            if r.right() > inner.right() {
                d.x = inner.right() - r.right();
            } else if r.left() < inner.left() {
                d.x = inner.left() - r.left();
            }
            if r.bottom() > inner.bottom() {
                d.y = inner.bottom() - r.bottom();
            } else if r.top() < inner.top() {
                d.y = inner.top() - r.top();
            }
            view.pan += d;
        }
        if frames > 1 {
            st.reveal = Some((id, frames - 1));
        }
    }
    let shortcuts = crate::ui::ctx::shortcuts_allowed(ui.ctx());
    let space = shortcuts && ui.input(|i| i.key_down(Key::Space));

    // Navigation: two-finger scroll (or the wheel) pans; pinch or Ctrl/Cmd +
    // scroll zooms about the cursor.  (egui turns Cmd/Ctrl + scroll into a
    // zoom delta itself; a plain Ctrl on macOS is handled here.)
    if response.hovered()
        && let Some(cursor) = response.hover_pos()
    {
        let (scroll, pinch, ctrl) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.modifiers.ctrl || i.modifiers.command,
            )
        });
        let mut factor = pinch;
        if ctrl {
            if scroll.y != 0.0 {
                factor *= (scroll.y * 0.0025).exp();
            }
        } else {
            view.pan += scroll;
        }
        if (factor - 1.0).abs() > 1e-4 {
            view.zoom_about(rect.min, cursor, factor);
        }
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        view.pan += response.drag_delta();
    }

    // Fan overlapping edges out for this frame's view, before anything
    // hit-tests or draws them.
    st.router.route(&mut scene, view, rect.min);
    scene.orient_hx_pass_labels();
    let scene = scene;

    let pointer = response
        .hover_pos()
        .or_else(|| ui.input(|i| i.pointer.interact_pos()));
    let world_at = |v: &View, s: Pos2| v.to_world(rect.min, s);

    // Hover (not while dragging).
    st.hover = if st.drag.is_none() && response.hovered() {
        pointer.and_then(|s| hit_test(&scene, world_at(&view, s), view.zoom, true))
    } else {
        None
    };

    // ── primary-button interactions ─────────────────────────────────────
    let shift = ui.input(|i| i.modifiers.shift);
    let any_tool = store.view.branch_tool.is_some()
        || store.view.conductor_tool.is_some()
        || store.view.interface_tool.is_some();

    if response.drag_started_by(PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        st.connect_error = None;
        st.chooser = None;
        st.context = None;
        let world = world_at(&view, origin);
        let port = if space {
            None
        } else {
            port_at(&scene, view, rect, origin)
        };
        if space {
            st.drag = Some(Drag::Pan);
        } else if let Some((from, from_center)) = port {
            st.drag = Some(Drag::Connect {
                from,
                from_center,
                start: origin,
            });
        } else if physical {
            // Selection drag is disabled in 3D: a primary drag orbits.
            st.drag = Some(Drag::Orbit);
        } else {
            let resize = scene.notes.iter().find(|n| {
                store.selection().contains(EntityKind::Note, &n.id)
                    && (view.to_screen(rect.min, n.rect().max) - origin).length() < 14.0
            });
            if let Some(n) = resize {
                st.drag = Some(Drag::ResizeNote {
                    id: n.id.clone(),
                    start_size: n.size,
                    start_pointer: world,
                });
            } else {
                match hit_test(&scene, world, view.zoom, false) {
                    Some(hit @ (Hit::Node(_) | Hit::Group(_) | Hit::Note(_) | Hit::Tank(_)))
                        if !any_tool && store.view.tank_pick.is_none() =>
                    {
                        let id = hit.id().to_string();
                        let already = selected_item_keys(store, &scene).contains(&id);
                        if !already {
                            select_hit(store, &scene, &hit, shift);
                        }
                        let items: Vec<(String, Pos2)> = selected_item_keys(store, &scene)
                            .into_iter()
                            .filter_map(|k| element_origin(&scene, &k).map(|o| (k, o)))
                            .collect();
                        st.drag = Some(Drag::Move {
                            start_pointer: world,
                            items,
                            current: HashMap::new(),
                            moved: false,
                        });
                    }
                    Some(_) => {}
                    None => {
                        st.drag = Some(Drag::Marquee {
                            start: origin,
                            additive: shift,
                        });
                    }
                }
            }
        }
    }

    if response.dragged_by(PointerButton::Primary) && matches!(st.drag, Some(Drag::Pan)) {
        view.pan += response.drag_delta();
    }
    if response.dragged_by(PointerButton::Primary) && matches!(st.drag, Some(Drag::Orbit)) {
        let d = response.drag_delta();
        store.orbit_camera(d.x as f64, d.y as f64);
    }

    if response.dragged_by(PointerButton::Primary)
        && let Some(cur) = pointer
    {
        let world_now = world_at(&view, cur);
        match &mut st.drag {
            Some(Drag::Move {
                start_pointer,
                items,
                current,
                moved,
            }) => {
                let delta = world_now - *start_pointer;
                if delta.length() * view.zoom > 3.0 {
                    *moved = true;
                }
                if *moved {
                    *current = items.iter().map(|(k, o)| (k.clone(), *o + delta)).collect();
                }
            }
            Some(Drag::ResizeNote {
                id,
                start_size,
                start_pointer,
            }) => {
                let delta = world_now - *start_pointer;
                let w = (start_size.x + delta.x).max(NOTE_MIN_WIDTH as f32);
                let h = (start_size.y + delta.y).max(NOTE_MIN_HEIGHT as f32);
                let target = id.clone();
                store.update_note(&target, |n| {
                    n.width = Some(w as f64);
                    n.height = Some(h as f64);
                });
            }
            _ => {}
        }
    }

    // Escape abandons a port drag in flight.
    if shortcuts
        && matches!(st.drag, Some(Drag::Connect { .. }))
        && ui.input(|i| i.key_pressed(Key::Escape))
    {
        st.drag = None;
    }

    // Drop / release.
    if response.drag_stopped()
        && let Some(drag) = st.drag.take()
    {
        match drag {
            Drag::Move { current, moved, .. } if moved => {
                let updates: Vec<(String, f64, f64)> = current
                    .iter()
                    .map(|(k, pos)| {
                        let s = snapped(&scene, k, *pos);
                        (k.clone(), s.x as f64, s.y as f64)
                    })
                    .collect();
                store.move_elements(&updates);
            }
            Drag::Connect { from, start, .. } => {
                if let Some(cur) = pointer {
                    match drop_target(&scene, view, rect, cur) {
                        Some(Hit::Node(to) | Hit::Ghost(to)) => {
                            overlays::connect_nodes(store, st, &from, &to)
                        }
                        Some(Hit::Group(gid)) => {
                            overlays::connect_to_group(store, st, &from, &gid, cur)
                        }
                        Some(_) => {}
                        None if !physical && (cur - start).length() >= MIN_EXTEND_DRAG => {
                            overlays::extend_into_space(
                                store,
                                st,
                                &from,
                                world_at(&view, cur),
                                group_tab,
                            )
                        }
                        None => {}
                    }
                }
            }
            Drag::Marquee { start, additive } => {
                if let Some(cur) = pointer {
                    let sel = Rect::from_two_pos(start, cur);
                    let w = Rect::from_two_pos(world_at(&view, sel.min), world_at(&view, sel.max));
                    let boxed: Vec<MultiItem> = scene
                        .nodes
                        .iter()
                        .filter(|n| w.intersects(n.rect()))
                        .map(|n| {
                            if n.shape.is_thermal() {
                                MultiItem::SolidNode(n.id.clone().into())
                            } else {
                                MultiItem::Node(n.id.clone().into())
                            }
                        })
                        .collect();
                    select_items(store, boxed, additive);
                }
            }
            _ => {}
        }
    }

    // Clicks (no drag): selection, armed placement / connection, double-clicks.
    if response.clicked_by(PointerButton::Primary)
        && let Some(cur) = pointer
    {
        st.connect_error = None;
        st.context = None;
        let world = world_at(&view, cur);
        let hit = hit_test(&scene, world, view.zoom, true);
        if let Some(kind) = st.place_armed.take() {
            if !physical {
                overlays::place(
                    store,
                    kind,
                    Placement::Pointer(world.x as f64, world.y as f64),
                    group_tab,
                );
            }
        } else if store.view.hx_pick.is_some() {
            // An exchanger waits for the branch of its other stream.
            match hit {
                Some(Hit::Branch(id)) => {
                    if let Err(e) = store.hx_pick_click(&id) {
                        st.connect_error = Some(e);
                    }
                }
                None => store.set_hx_pick(None),
                Some(_) => st.connect_error = Some(crate::state::hx_ui::PICK_A_BRANCH.to_string()),
            }
        } else if store.view.tank_pick.is_some() {
            // A tank wall band waits for its solid node or a conductor.
            match hit {
                Some(Hit::Node(id) | Hit::Conductor(id)) => {
                    if let Err(e) = store.tank_pick_click(&id) {
                        st.connect_error = Some(e);
                    }
                }
                None => store.set_tank_pick(None),
                Some(_) => {
                    let slot = store.view.tank_pick.as_ref().map(|p| p.slot);
                    st.connect_error = Some(
                        match slot {
                            Some(crate::state::tank_ui::BandSlot::Solid) => {
                                crate::state::tank_ui::PICK_A_SOLID
                            }
                            _ => crate::state::tank_ui::PICK_A_CONDUCTOR,
                        }
                        .to_string(),
                    );
                }
            }
        } else if store.view.shaft_tool {
            // The shaft tool takes machines; a shaft picks which one they join.
            match hit {
                Some(Hit::Branch(id)) => {
                    if let Err(e) = store.shaft_tool_pick(&id) {
                        st.connect_error = Some(e);
                    }
                }
                Some(Hit::Shaft(id)) => store.set_selection(Selection::Shaft(id)),
                None => {
                    // The next machine starts a new shaft.
                    store.set_selection(Selection::None);
                    store.set_canvas_selection(vec![]);
                }
                Some(_) => {
                    st.connect_error = Some(crate::state::shaft_ui::NOT_A_MACHINE.to_string());
                }
            }
        } else {
            match hit {
                Some(Hit::Node(id)) if any_tool => {
                    overlays::armed_click(store, st, &id);
                }
                Some(Hit::Group(gid)) if any_tool => {
                    let members = overlays::group_members(store, &gid);
                    overlays::armed_group_click(store, st, &members, cur);
                }
                Some(hit) => {
                    select_hit(store, &scene, &hit, shift);
                    st.chooser = None;
                }
                None => {
                    st.chooser = None;
                    // Empty click clears selection and a pending source (the
                    // tool stays armed).
                    store.set_pending_source_node_id(None);
                    store.set_pending_conductor_source_id(None);
                    if !shift {
                        store.set_selection(Selection::None);
                        store.set_canvas_selection(vec![]);
                    }
                }
            }
        }
    }
    if response.secondary_clicked()
        && let Some(cur) = pointer
    {
        match hit_test(&scene, world_at(&view, cur), view.zoom, true) {
            Some(
                hit @ (Hit::Branch(_)
                | Hit::Conductor(_)
                | Hit::Interface(_)
                | Hit::Shaft(_)
                | Hit::Tank(_)
                | Hit::Node(_)),
            ) => {
                if !selected_item_keys(store, &scene).contains(&hit.id().to_string())
                    && !store.selection().contains(
                        match hit {
                            Hit::Branch(_) => EntityKind::Branch,
                            Hit::Conductor(_) => EntityKind::Conductor,
                            Hit::Interface(_) => EntityKind::Interface,
                            Hit::Shaft(_) => EntityKind::Shaft,
                            Hit::Tank(_) => EntityKind::Tank,
                            _ => EntityKind::Node,
                        },
                        hit.id(),
                    )
                {
                    select_hit(store, &scene, &hit, false);
                }
                st.context = Some(overlays::ContextMenu { pos: cur, hit });
            }
            _ => st.context = None,
        }
    }
    if response.double_clicked_by(PointerButton::Primary)
        && let Some(cur) = pointer
    {
        match hit_test(&scene, world_at(&view, cur), view.zoom, true) {
            Some(Hit::Group(gid)) => store.open_group_tab(&gid),
            Some(Hit::Note(id)) => {
                st.editing_note = Some(id);
            }
            Some(Hit::Branch(id)) => {
                store.set_selection(Selection::Branch(id.clone().into()));
                st.type_chip = Some(TypeChip::new(&id, false, true));
            }
            Some(Hit::Conductor(id)) => {
                store.set_selection(Selection::Conductor(id.clone().into()));
                st.type_chip = Some(TypeChip::new(&id, true, true));
            }
            Some(Hit::Interface(id)) => {
                store.set_selection(Selection::Interface(id.clone().into()));
                st.type_chip = Some(TypeChip::interface(&id, true));
            }
            _ => {}
        }
    }

    // Keyboard (never while a text field has focus or a dialog is open).
    if shortcuts {
        keys(
            ui, store, st, &mut view, &scene, rect, pointer, group_tab, requests,
        );
    }

    // Cursor feedback.
    if response.hovered() {
        if space || matches!(st.drag, Some(Drag::Pan)) {
            ui.ctx().set_cursor_icon(if response.dragged() {
                CursorIcon::Grabbing
            } else {
                CursorIcon::Grab
            });
        } else if st.place_armed.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        } else if let Some(cur) = pointer
            && port_at(&scene, view, rect, cur).is_some()
        {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
    }

    // Ports: on the node the pointer is near (within PORT_REVEAL of its
    // outline), on the selected node, and on the source of a port drag.
    let mut port_nodes: Vec<String> = Vec::new();
    if let Some(Drag::Connect { from, .. }) = &st.drag {
        port_nodes.push(from.clone());
    } else if !any_tool && !space && !matches!(st.drag, Some(Drag::Move { moved: true, .. })) {
        if response.hovered()
            && let Some(cur) = pointer
            && let Some(n) = nearest_node(&scene, view, rect, cur, PORT_REVEAL + 9.0)
        {
            port_nodes.push(n);
        }
        if let Selection::Node(id) | Selection::SolidNode(id) = store.selection()
            && !port_nodes.iter().any(|v| *v == *id)
        {
            port_nodes.push(id.to_string());
        }
    }
    // ── painting ────────────────────────────────────────────────────────
    let show_grid = store.prefs.show_grid;
    st.grid_lines_2d = draw_grid(&painter, rect, view, show_grid && projected.is_none());
    match &projected {
        Some(p) if show_grid => {
            ground_grid(
                &p.ground,
                store.view.camera3d,
                f64::from(view.zoom),
                &mut st.ground,
            );
            draw_ground_grid(&painter, rect, view, &st.ground);
        }
        _ => st.ground.clear(),
    }
    let eligible: Option<HashSet<String>> = overlays::eligible_targets(store, &scene);
    let result_paint = st.result_paint.get(store);
    {
        let hover = st.hover.clone();
        let pc = PaintCtx {
            colors: result_paint.colors.as_ref(),
            readouts: result_paint.readouts.as_ref(),
            painter: &painter,
            rect,
            view,
            selection: store.selection(),
            canvas_selection: store.canvas_selection(),
            hover: hover.as_ref(),
            show_labels: store.prefs.show_labels,
            eligible: eligible.as_ref(),
            pending_source: store
                .view
                .pending_source_node_id
                .as_deref()
                .or(store.view.pending_conductor_source_id.as_deref()),
            editing_note: st.editing_note.as_deref(),
            ports: &port_nodes,
        };
        draw_scene(&pc, &scene, &mut st.labels, &mut st.edge_paths);
    }

    // A heat exchanger's hover card: its passes and, after a run, its duty.
    if st.drag.is_none()
        && let Some(Hit::Branch(id)) = st.hover.as_ref()
        && let Some(l) = scene.hx_link_of(id)
    {
        let result = (!store.result_stale())
            .then(|| store.results().result.as_deref())
            .flatten();
        let rows =
            crate::state::hx_ui::hx_card_rows(store.config(), result, &store.prefs.units, &l.hx);
        let title = store
            .config()
            .branches
            .iter()
            .find(|b| b.id == l.hx)
            .and_then(|b| b.label.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| l.hx.clone());
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(260.0);
            ui.label(crate::ui::theme::text(
                &crate::ui::tokens::font::HEADING_01,
                format!("Heat exchanger · {title}"),
                crate::ui::tokens::color::TEXT_PRIMARY,
            ));
            egui::Grid::new("hx-hover-card")
                .num_columns(2)
                .spacing(vec2(
                    crate::ui::tokens::space::S03,
                    crate::ui::tokens::space::S01,
                ))
                .show(ui, |ui| {
                    for (k, v) in &rows {
                        ui.label(crate::ui::theme::text(
                            &crate::ui::tokens::font::LABEL,
                            *k,
                            crate::ui::tokens::color::TEXT_SECONDARY,
                        ));
                        ui.label(crate::ui::theme::text(
                            &crate::ui::tokens::font::LABEL,
                            v,
                            crate::ui::tokens::color::TEXT_PRIMARY,
                        ));
                        ui.end_row();
                    }
                });
        });
    }

    for id in &port_nodes {
        if let Some(n) = scene.nodes.iter().find(|n| &n.id == id) {
            let c = view.to_screen(rect.min, n.center());
            draw_handles(
                &painter,
                c,
                n.size() * view.zoom / 2.0,
                matches!(st.drag, Some(Drag::Connect { .. })),
            );
        }
    }

    // Rubber band / marquee.
    match &st.drag {
        Some(Drag::Connect {
            from, from_center, ..
        }) => {
            if let Some(cur) = pointer {
                let a = view.to_screen(rect.min, *from_center);
                match drop_target(&scene, view, rect, cur) {
                    Some(Hit::Node(id) | Hit::Ghost(id)) => {
                        draw_preview(&painter, &scene, from, &id, a, cur);
                        if let Some(n) = scene.nodes.iter().find(|n| n.id == id) {
                            painter.circle_stroke(
                                view.to_screen(rect.min, n.center()),
                                n.size() * view.zoom / 2.0 + 7.0,
                                theme::stroke(2.0, theme::SELECT),
                            );
                        }
                    }
                    Some(_) => {
                        painter.line_segment([a, cur], theme::stroke(2.0, theme::SELECT));
                    }
                    None => {
                        painter.extend(egui::Shape::dashed_line(
                            &[a, cur],
                            theme::stroke(2.0, theme::LINE_FOCUS),
                            6.0,
                            4.0,
                        ));
                        if !physical {
                            painter.circle_stroke(
                                cur,
                                FLUID_INTERNAL_SIZE as f32 * view.zoom / 2.0,
                                theme::stroke(1.5, theme::LINE_FOCUS),
                            );
                            overlays::extend_hint(ui, store, &scene, cur);
                        }
                    }
                }
            }
        }
        Some(Drag::Marquee { start, .. }) => {
            if let Some(cur) = pointer {
                let r = Rect::from_two_pos(*start, cur);
                painter.rect_filled(r, 0.0, theme::with_alpha(theme::ACCENT, 40));
                painter.rect_stroke(
                    r,
                    0.0,
                    theme::stroke(1.0, theme::ACCENT),
                    egui::StrokeKind::Inside,
                );
            }
        }
        _ => {}
    }

    // An armed placement follows the pointer.
    if let (Some(kind), Some(cur)) = (st.place_armed, pointer)
        && response.hovered()
    {
        painter.circle_stroke(
            cur,
            crate::ui::tokens::space::S04,
            crate::ui::tokens::stroke::focus(crate::ui::tokens::color::SELECTION),
        );
        painter.text(
            cur + vec2(crate::ui::tokens::space::S05, 0.0),
            egui::Align2::LEFT_CENTER,
            format!("{} — click to place, Esc cancels", kind.label()),
            crate::ui::tokens::font::LABEL.font_id(),
            crate::ui::tokens::color::TEXT_PRIMARY,
        );
    }

    // Empty canvas: the start card.
    if scene.nodes.is_empty()
        && scene.notes.is_empty()
        && scene.groups.is_empty()
        && group_tab.is_none()
        && st.placing.is_none()
    {
        header::start_card(ui, rect, requests);
    }

    st.views.insert(key, view);

    // Overlays: view cluster, selection menu, type chip, banners, minimap, note editor.
    overlays::show_overlays(ui, store, st, &scene, group_tab, rect, requests);
    result_panels::color_panel(
        ui,
        store,
        result_paint.colors.as_ref(),
        header_rect,
        header_used,
        group_tab,
    );
    overlays::note_editor(ui, store, st, &scene, rect, group_tab);

    // Parts-panel drag-in: draw a ghost under the pointer and drop on release.
    overlays::finish_placing(ui, store, st, &scene, group_tab, rect);

    // Copy / cut / paste through the system clipboard.
    let events = ui.input(|i| i.events.clone());
    if shortcuts {
        for ev in events {
            match ev {
                egui::Event::Copy | egui::Event::Cut => {
                    if let Some(clip) = store.copy_selection() {
                        ui.ctx().copy_text(clip.to_text());
                        if matches!(ev, egui::Event::Cut) {
                            store.delete_selection();
                        }
                    }
                }
                egui::Event::Paste(text) => {
                    if let Some(clip) = crate::state::store::ClipPayload::from_text(&text) {
                        store.paste_clip(&clip);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The port-drag line onto node `to`: straight, or, when `from` and `to`
/// are joined already, bowed out to where the new edge's lane of the
/// bundle will be, so the drag shows the fan it is about to make.
fn draw_preview(painter: &egui::Painter, scene: &Scene, from: &str, to: &str, a: Pos2, b: Pos2) {
    let (kf, kt) = (scene::id_key(from), scene::id_key(to));
    let joined = scene
        .edges
        .iter()
        .filter(|e| {
            let (x, y) = (e.a.owner, e.b.owner);
            (x == kf && y == kt) || (x == kt && y == kf)
        })
        .count();
    let stroke = theme::stroke(2.0, theme::SELECT);
    if joined == 0 {
        painter.line_segment([a, b], stroke);
        return;
    }
    // A bundle of `joined + 1` keeps lanes ±joined/2 apart from its centre.
    let bow = joined as f32 / 2.0 * crate::ui::tokens::diagram::EDGE_BOW_SPACING;
    let dir = (b - a).normalized();
    let ctrl = a + (b - a) * 0.5 + vec2(-dir.y, dir.x) * (2.0 * bow);
    let n = scene::segments_for(bow);
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| scene::quad(a, ctrl, b, i as f32 / n as f32))
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

/// Replace (or with `additive`, extend) the selection with `items`.
fn select_items(store: &mut Store, items: Vec<MultiItem>, additive: bool) {
    let mut all: Vec<MultiItem> = if additive {
        match store.selection().clone() {
            Selection::Multi(items) => items,
            Selection::Node(id) => vec![MultiItem::Node(id)],
            Selection::SolidNode(id) => vec![MultiItem::SolidNode(id)],
            Selection::Branch(id) => vec![MultiItem::Branch(id)],
            Selection::Conductor(id) => vec![MultiItem::Conductor(id)],
            Selection::Interface(id) => vec![MultiItem::Interface(id)],
            _ => vec![],
        }
    } else {
        vec![]
    };
    for i in items {
        if !all.contains(&i) {
            all.push(i);
        }
    }
    let nodes: Vec<NodeId> = all
        .iter()
        .filter_map(|i| match i {
            MultiItem::Node(id) | MultiItem::SolidNode(id) => Some(id.clone()),
            _ => None,
        })
        .collect();
    store.set_canvas_selection(nodes);
    store.set_selection(match all.len() {
        0 => Selection::None,
        1 => all[0].as_selection(),
        _ => Selection::Multi(all),
    });
}

/// The node whose outline is within `reach` screen px of `screen`, nearest first.
fn nearest_node(scene: &Scene, view: View, rect: Rect, screen: Pos2, reach: f32) -> Option<String> {
    scene
        .nodes
        .iter()
        .filter_map(|n| {
            let c = view.to_screen(rect.min, n.center());
            let d = (c - screen).length() - n.size() * view.zoom / 2.0;
            (d <= reach).then_some((d, &n.id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone())
}

/// The port under `screen` (within [`PORT_HIT`]) of a node near the pointer,
/// with the node's world centre.  A press inside a node's body is a move, so a
/// port only wins outside the glyph.
fn port_at(scene: &Scene, view: View, rect: Rect, screen: Pos2) -> Option<(String, Pos2)> {
    scene.nodes.iter().find_map(|n| {
        let c = view.to_screen(rect.min, n.center());
        let half = n.size() * view.zoom / 2.0;
        let body = Rect::from_center_size(c, vec2(half * 2.0, half * 2.0));
        if body.contains(screen) {
            return None;
        }
        handle_points(c, half)
            .iter()
            .any(|(_, hp)| (*hp - screen).length() <= PORT_HIT)
            .then(|| (n.id.clone(), n.center()))
    })
}

/// What a port drag released at `screen` lands on: the element under it, or a
/// node whose outline is within [`DROP_SNAP`] (so a near miss joins instead of
/// creating a node).
fn drop_target(scene: &Scene, view: View, rect: Rect, screen: Pos2) -> Option<Hit> {
    let world = view.to_world(rect.min, screen);
    match hit_test(scene, world, view.zoom, false) {
        Some(Hit::Note(_)) | None => {
            nearest_node(scene, view, rect, screen, DROP_SNAP).map(Hit::Node)
        }
        other => other,
    }
}

/// Bare-key and command shortcuts of the canvas (§4.3 of the redesign): B N S
/// A T place at the pointer, P V O arm a component, `/` searches parts, F fits,
/// Ctrl/Cmd+Enter runs, Delete, Ctrl/Cmd+G, Escape unwinds one level.
#[allow(clippy::too_many_arguments)]
fn keys(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    view: &mut View,
    scene: &Scene,
    rect: Rect,
    pointer: Option<Pos2>,
    group_tab: Option<&str>,
    requests: &mut Vec<CanvasRequest>,
) {
    use egui::Modifiers;
    let (delete, escape) = ui.input(|i| {
        (
            i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            i.key_pressed(Key::Escape),
        )
    });
    if delete && !matches!(store.selection(), Selection::None)
        || delete && !store.canvas_selection().is_empty()
    {
        store.delete_selection();
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G)) {
        store.create_subnetwork();
    }
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter)) {
        requests.push(CanvasRequest::Run);
    }
    if escape {
        // One level per press: type list → member picker → context menu →
        // armed placement → pending source → armed tool → error.
        if st.type_chip.as_ref().is_some_and(|c| c.open) {
            if let Some(c) = st.type_chip.as_mut() {
                c.open = false;
            }
        } else if st.chooser.is_some() {
            st.chooser = None;
        } else if st.context.is_some() {
            st.context = None;
        } else if st.place_armed.is_some() {
            st.place_armed = None;
        } else if store.view.pending_source_node_id.is_some()
            || store.view.pending_conductor_source_id.is_some()
        {
            store.set_pending_source_node_id(None);
            store.set_pending_conductor_source_id(None);
        } else if store.view.branch_tool.is_some()
            || store.view.conductor_tool.is_some()
            || store.view.interface_tool.is_some()
            || store.view.shaft_tool
            || store.view.hx_pick.is_some()
            || store.view.tank_pick.is_some()
        {
            store.set_branch_tool(None);
            store.set_conductor_tool(None);
            store.set_interface_tool(None);
            store.set_shaft_tool(false);
            store.set_hx_pick(None);
            store.set_tank_pick(None);
        } else if st.connect_error.is_some() {
            st.connect_error = None;
        }
    }
    // Bare keys: no modifier at all, so Ctrl/Cmd chords never place parts.
    let pressed = |ui: &mut Ui, key: Key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    if pressed(ui, Key::F) {
        st.refit = true;
    }
    if pressed(ui, Key::G) {
        store.set_show_grid(!store.prefs.show_grid);
    }
    if pressed(ui, Key::Slash) {
        st.parts.focus_search = true;
        requests.push(CanvasRequest::ShowParts);
    }
    let physical = store.view.canvas_view == CanvasView::Physical;
    let parts = parts_catalog(&store.library().components);
    for (key, ch) in [
        (Key::B, 'B'),
        (Key::N, 'N'),
        (Key::S, 'S'),
        (Key::A, 'A'),
        (Key::T, 'T'),
        (Key::P, 'P'),
        (Key::V, 'V'),
        (Key::O, 'O'),
    ] {
        if !pressed(ui, key) {
            continue;
        }
        let Some(part) = part_for_shortcut(&parts, ch) else {
            continue;
        };
        match &part.kind {
            PartKind::Place(kind) if !physical => {
                let at = match pointer.filter(|p| rect.contains(*p)) {
                    Some(p) => {
                        let w = view.to_world(rect.min, p);
                        Placement::Pointer(w.x as f64, w.y as f64)
                    }
                    None => {
                        let c = view.to_world(rect.min, rect.center());
                        Placement::Free(c.x as f64, c.y as f64)
                    }
                };
                overlays::place(store, *kind, at, group_tab);
            }
            PartKind::Branch(tool) => {
                store.set_conductor_tool(None);
                store.set_branch_tool(Some(tool.clone()));
            }
            _ => {}
        }
    }
    let _ = scene;
}

/// The visible world centre of the canvas for the palette.
pub fn drop_position(st: &mut CanvasState, group: Option<&str>) -> (f64, f64) {
    let rect = st.rect;
    let v = *st.view_for(group);
    let c = v.to_world(rect.min, rect.center());
    (c.x as f64, c.y as f64)
}

/// A flow part's icon for the Parts panel: the canvas P&ID symbol of
/// `component` on a short run across `rect`.
pub fn paint_flow_icon(painter: &egui::Painter, rect: Rect, component: &str) {
    let y = rect.center().y;
    let mut buf = [Pos2::ZERO; 2];
    glyphs::draw_branch(
        painter,
        glyphs::EdgePath::straight(
            egui::pos2(rect.left(), y),
            egui::pos2(rect.right(), y),
            &mut buf,
        ),
        component,
        1.0,
        0.62,
        false,
        false,
        None,
    );
}
