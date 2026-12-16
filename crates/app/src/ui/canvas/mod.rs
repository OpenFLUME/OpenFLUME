//! The node-and-branch canvas: pan / zoom, selection, drag-to-move, connect
//! handles with connection rules, marquee multi-select, notes, subnetwork
//! containers and tabs.  Geometry and painting live in the sibling modules; this
//! one owns the interaction state machine.

mod glyphs;
mod overlays;
mod paint;
mod physical;
mod result_panels;
mod scene;
mod view;

use std::collections::{HashMap, HashSet};

use egui::{Id, Key, PointerButton, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use openflume_core::schema::NodeKind;

pub use overlays::{CanvasRequest, ChooserState};
use paint::{Hit, PaintCtx, draw_grid, draw_handles, draw_scene, handle_points};
use scene::{EdgeKind, Scene};
pub use view::View;
use view::p;

use crate::state::canvas_geometry::*;
use crate::state::canvas_readouts::build_readouts;
use crate::state::color_data::{ColorInputs, resolve_color_data, resolve_snapshot};
use crate::state::connection_rules::{ConductorKind, can_start_conductor, can_start_fluid_branch};
use crate::state::selection::{EntityKind, MultiItem, Selection};
use crate::state::store::{CanvasView, Placement, Store};
use crate::ui::theme;

/// Pointer tool of the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasTool {
    /// Drag on empty canvas pans (the default).
    #[default]
    Pan,
    /// Drag on empty canvas draws a marquee.
    Select,
}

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
    Connect {
        from: String,
        from_center: Pos2,
    },
    Marquee {
        start: Pos2,
    },
    /// Spinning the 3D camera (a primary drag in the physical view).
    Orbit,
    ResizeNote {
        id: String,
        start_size: Vec2,
        start_pointer: Pos2,
    },
}

/// Per-canvas transient state (one instance per app; views are per tab).
pub struct CanvasState {
    views: HashMap<Option<String>, View>,
    /// `(epoch, physical)` each tab was last fitted for: a wholesale
    /// replacement and entering / leaving the 3D view both refit.
    fitted_epoch: HashMap<Option<String>, (u64, bool)>,
    /// A camera preset or view toggle asked for a refit.
    pub refit: bool,
    drag: Option<Drag>,
    hover: Option<Hit>,
    pub tool: CanvasTool,
    pub chooser: Option<ChooserState>,
    pub connect_error: Option<String>,
    editing_note: Option<String>,
    /// Inspect mode (rail toggle): read every result property of the selection.
    pub inspect: bool,
    /// Time scrubber playback.
    playing: bool,
    play_accum: f32,
    /// The result the scrubber last showed (its `Arc` address; a new result
    /// stops playback) and the width of its widest time label.
    scrub_result: usize,
    scrub_label: Option<(String, usize, f32)>,
    /// Element being dragged in from the rail.
    pub placing: Option<overlays::PlaceKind>,
    pub rect: Rect,
    last_focus_nonce: u64,
}

impl Default for CanvasState {
    fn default() -> Self {
        CanvasState {
            views: HashMap::new(),
            fitted_epoch: HashMap::new(),
            refit: false,
            drag: None,
            hover: None,
            tool: CanvasTool::default(),
            chooser: None,
            connect_error: None,
            editing_note: None,
            inspect: false,
            playing: false,
            play_accum: 0.0,
            scrub_result: 0,
            scrub_label: None,
            placing: None,
            rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            last_focus_nonce: 0,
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
        let tol = EDGE_INTERACTION_WIDTH as f32 / 2.0 / zoom;
        for e in scene.edges.iter().rev() {
            let (a, b) = e.run();
            if glyphs::near_segment(world, a, b, tol.max(6.0 / zoom)) {
                return Some(match e.kind {
                    EdgeKind::Branch(_) => Hit::Branch(e.id.clone()),
                    EdgeKind::Conductor(_) => Hit::Conductor(e.id.clone()),
                });
            }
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
                MultiItem::SolidNode(id.clone())
            } else {
                MultiItem::Node(id.clone())
            }
        }),
        Hit::Branch(id) => Some(MultiItem::Branch(id.clone())),
        Hit::Conductor(id) => Some(MultiItem::Conductor(id.clone())),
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
                _ => vec![],
            },
        };
        if let Some(i) = items.iter().position(|x| x == &item) {
            items.remove(i);
        } else {
            items.push(item);
        }
        let nodes: Vec<String> = items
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
                Selection::SolidNode(id.clone())
            } else {
                Selection::Node(id.clone())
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
                Selection::SolidNode(id.clone())
            } else {
                Selection::Node(id.clone())
            }
        }
        Hit::Group(id) => Selection::Group(id.clone()),
        Hit::Note(id) => Selection::Note(id.clone()),
        Hit::Branch(id) => Selection::Branch(id.clone()),
        Hit::Conductor(id) => Selection::Conductor(id.clone()),
    };
    store.set_selection(sel);
}

fn selected_item_keys(store: &Store, scene: &Scene) -> Vec<String> {
    let mut keys: Vec<String> = store.canvas_selection().to_vec();
    match store.selection() {
        Selection::Group(id) | Selection::Note(id) => keys.push(id.clone()),
        Selection::Node(id) | Selection::SolidNode(id) if !keys.contains(id) => {
            keys.push(id.clone())
        }
        Selection::Multi(items) => {
            for i in items {
                if let MultiItem::Node(id) | MultiItem::SolidNode(id) = i
                    && !keys.contains(id)
                {
                    keys.push(id.clone());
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
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    requests: &mut Vec<CanvasRequest>,
) {
    let rect = ui.available_rect_before_wrap();
    st.rect = rect;
    let response = ui.interact(
        rect,
        Id::new(("canvas", group_tab)),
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
    let scene = Scene::build(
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
            EntityKind::Branch | EntityKind::Conductor => {
                scene.edges.iter().find(|e| e.id == req.id).map(|e| {
                    let (a, b) = e.run();
                    a + (b - a) * 0.5
                })
            }
        };
        if let Some(t) = target {
            let v = st.views.entry(key.clone()).or_default();
            v.zoom = v.zoom.max(0.6);
            v.center_on(t, rect.size());
        }
        store.clear_canvas_focus_request();
    }
    let mut view = *st.views.entry(key.clone()).or_default();

    // Zoom (wheel / pinch) about the cursor; pan with middle / secondary drag.
    if response.hovered()
        && let Some(cursor) = response.hover_pos()
    {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let mut factor = pinch;
        if scroll != 0.0 {
            factor *= (scroll * 0.0025).exp();
        }
        if (factor - 1.0).abs() > 1e-4 {
            view.zoom_about(rect.min, cursor, factor);
        }
    }
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        view.pan += response.drag_delta();
    }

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
    let any_tool = store.view.branch_tool.is_some() || store.view.conductor_tool.is_some();

    if response.drag_started_by(PointerButton::Primary)
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
    {
        st.connect_error = None;
        st.chooser = None;
        let world = world_at(&view, origin);
        // A connect handle of a selected / hovered node wins over everything.
        let handle_hit = scene.nodes.iter().find_map(|n| {
            let near = st
                .hover
                .as_ref()
                .is_some_and(|h| h == &Hit::Node(n.id.clone()))
                || {
                    let c = view.to_screen(rect.min, n.center());
                    (c - origin).length() < n.size() * view.zoom / 2.0 + 16.0
                };
            if !near {
                return None;
            }
            let c = view.to_screen(rect.min, n.center());
            handle_points(c, n.size() * view.zoom / 2.0)
                .iter()
                .any(|(_, hp)| (*hp - origin).length() <= 8.0)
                .then(|| (n.id.clone(), n.center()))
        });
        if let Some((from, from_center)) = handle_hit {
            st.drag = Some(Drag::Connect { from, from_center });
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
                    Some(hit @ (Hit::Node(_) | Hit::Group(_) | Hit::Note(_))) if !any_tool => {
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
                        if st.tool == CanvasTool::Select || shift {
                            st.drag = Some(Drag::Marquee { start: origin });
                        }
                        // Pan tool: the drag pans (handled below).
                    }
                }
            }
        }
    }

    // Pan by dragging the empty canvas with the pan tool.
    if response.dragged_by(PointerButton::Primary) && st.drag.is_none() {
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
            Drag::Connect { from, .. } => {
                if let Some(cur) = pointer {
                    let world = world_at(&view, cur);
                    let target = hit_test(&scene, world, view.zoom, false);
                    overlays::connect_dropped(store, st, &scene, &from, target, cur);
                }
            }
            Drag::Marquee { start } => {
                if let Some(cur) = pointer {
                    let sel = Rect::from_two_pos(start, cur);
                    let w = Rect::from_two_pos(world_at(&view, sel.min), world_at(&view, sel.max));
                    let mut items = Vec::new();
                    for n in &scene.nodes {
                        if w.intersects(n.rect()) {
                            items.push(if n.shape.is_thermal() {
                                MultiItem::SolidNode(n.id.clone())
                            } else {
                                MultiItem::Node(n.id.clone())
                            });
                        }
                    }
                    let nodes: Vec<String> = items.iter().map(|i| i.id().to_string()).collect();
                    store.set_canvas_selection(nodes);
                    store.set_selection(match items.len() {
                        0 => Selection::None,
                        1 => items[0].as_selection(),
                        _ => Selection::Multi(items),
                    });
                }
            }
            _ => {}
        }
    }

    // Clicks (no drag): selection, armed-tool connection, double-clicks.
    if response.clicked_by(PointerButton::Primary)
        && let Some(cur) = pointer
    {
        st.connect_error = None;
        let hit = hit_test(&scene, world_at(&view, cur), view.zoom, true);
        match hit {
            Some(Hit::Node(id)) if any_tool => {
                overlays::armed_click(store, st, &scene, &id);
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
                // Empty click clears selection and a pending source (the tool
                // stays armed).
                store.set_pending_source_node_id(None);
                store.set_pending_conductor_source_id(None);
                store.set_selection(Selection::None);
                store.set_canvas_selection(vec![]);
            }
        }
    }
    if response.double_clicked_by(PointerButton::Primary)
        && let Some(cur) = pointer
    {
        match hit_test(&scene, world_at(&view, cur), view.zoom, false) {
            Some(Hit::Group(gid)) => store.open_group_tab(&gid),
            Some(Hit::Note(id)) => {
                st.editing_note = Some(id);
            }
            _ => {}
        }
    }

    // Keyboard (never while a text field has focus).
    if crate::ui::ctx::shortcuts_allowed(ui.ctx()) {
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
        if ui.input(|i| i.modifiers.command && i.key_pressed(Key::G)) {
            store.create_subnetwork();
        }
        if escape {
            // One level per press: chooser → pending source → armed tool.
            if st.chooser.is_some() {
                st.chooser = None;
            } else if store.view.pending_source_node_id.is_some()
                || store.view.pending_conductor_source_id.is_some()
            {
                store.set_pending_source_node_id(None);
                store.set_pending_conductor_source_id(None);
            } else if store.view.branch_tool.is_some() || store.view.conductor_tool.is_some() {
                store.set_branch_tool(None);
                store.set_conductor_tool(None);
            } else if st.connect_error.is_some() {
                st.connect_error = None;
            }
        }
    }

    // ── painting ────────────────────────────────────────────────────────
    draw_grid(&painter, rect, view);
    let eligible: Option<HashSet<String>> = overlays::eligible_targets(store, &scene);
    // Result colouring and readouts (editing values until a fresh result exists).
    let (color_data, readouts) = {
        let r = store.results();
        let cd = r.color_by.map(|f| {
            resolve_color_data(&ColorInputs {
                config: store.config(),
                result: r.result.as_deref(),
                live_result: r.live_result.as_deref(),
                running: r.is_running(),
                color_by: Some(f),
                time_index: r.time_index,
                result_stale: store.result_stale(),
                domain_override: r.color_domain_overrides.get(&f).copied(),
            })
        });
        let fresh = (r.result.is_some() || (r.is_running() && r.live_result.is_some()))
            && !store.result_stale();
        let ro = fresh.then(|| {
            let snap = resolve_snapshot(
                store.config(),
                r.result.as_deref(),
                r.live_result.as_deref(),
                r.is_running(),
                r.time_index,
            );
            build_readouts(
                store.config(),
                &snap,
                &store.prefs.units,
                store.prefs.sig_figs,
            )
        });
        (cd, ro.filter(|r| !r.is_empty()))
    };
    {
        let hover = st.hover.clone();
        let pc = PaintCtx {
            colors: color_data.as_ref(),
            readouts: readouts.as_ref(),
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
        };
        draw_scene(&pc, &scene);
    }

    // Connect handles on the hovered / selected node.
    let handle_node = match &st.hover {
        Some(Hit::Node(id)) => Some(id.clone()),
        _ => match store.selection() {
            Selection::Node(id) | Selection::SolidNode(id) => Some(id.clone()),
            _ => None,
        },
    };
    if let Some(id) = handle_node
        && let Some(n) = scene.nodes.iter().find(|n| n.id == id)
        && !any_tool
        && !matches!(st.drag, Some(Drag::Move { moved: true, .. }))
    {
        let c = view.to_screen(rect.min, n.center());
        draw_handles(
            &painter,
            c,
            n.size() * view.zoom / 2.0,
            matches!(st.drag, Some(Drag::Connect { .. })),
        );
    }

    // Rubber band / marquee.
    match &st.drag {
        Some(Drag::Connect { from_center, .. }) => {
            if let Some(cur) = pointer {
                let a = view.to_screen(rect.min, *from_center);
                painter.line_segment([a, cur], theme::stroke(2.0, theme::SELECT));
                let hit = hit_test(&scene, world_at(&view, cur), view.zoom, false);
                if let Some(Hit::Node(id) | Hit::Ghost(id)) = hit
                    && let Some(n) = scene.nodes.iter().find(|n| n.id == id)
                {
                    painter.circle_stroke(
                        view.to_screen(rect.min, n.center()),
                        n.size() * view.zoom / 2.0 + 7.0,
                        theme::stroke(2.0, theme::SELECT),
                    );
                }
            }
        }
        Some(Drag::Marquee { start }) => {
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

    // Empty-canvas hint.
    if scene.nodes.is_empty()
        && scene.notes.is_empty()
        && scene.groups.is_empty()
        && group_tab.is_none()
    {
        painter.text(
            rect.center() - vec2(0.0, 12.0),
            egui::Align2::CENTER_CENTER,
            "Get started",
            egui::FontId::proportional(18.0),
            theme::TEXT_2,
        );
        painter.text(
            rect.center() + vec2(0.0, 10.0),
            egui::Align2::CENTER_CENTER,
            "Start with a boundary and an internal node from the rail, then connect them.",
            egui::FontId::proportional(12.0),
            theme::TEXT_3,
        );
    }

    st.views.insert(key, view);

    // Overlays: rail, selection menu, chooser, banners, minimap, note editor.
    overlays::show_overlays(ui, store, st, &scene, group_tab, rect, requests);
    result_panels::color_panel(ui, store, color_data.as_ref(), rect, group_tab);
    result_panels::scrubber(ui, store, st, rect, group_tab);
    result_panels::inspect_panel(ui, store, st, rect, group_tab);
    overlays::note_editor(ui, store, st, &scene, rect, group_tab);

    // Rail drag-in placement: draw a ghost under the pointer and drop on release.
    overlays::finish_placing(ui, store, st, group_tab, rect);

    // Copy / cut / paste through the system clipboard.
    let events = ui.input(|i| i.events.clone());
    if crate::ui::ctx::shortcuts_allowed(ui.ctx()) {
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

    // Placement helpers for toolbar-driven creation ("place at centre").
    let _ = (
        NodeKind::Internal,
        ConductorKind::Conduction,
        can_start_fluid_branch,
        can_start_conductor,
        Placement::Free(0.0, 0.0),
        pos2(0.0, 0.0),
    );
}

/// The visible world centre of the canvas for rail clicks and the palette.
pub fn drop_position(st: &mut CanvasState, group: Option<&str>) -> (f64, f64) {
    let rect = st.rect;
    let v = *st.view_for(group);
    let c = v.to_world(rect.min, rect.center());
    (c.x as f64, c.y as f64)
}
