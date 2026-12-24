//! Canvas overlays: the view cluster, the selection-actions menu, the branch
//! type chip, the member picker, the context menu, hint / error banners, the
//! note editor and the global map.  Also the connection gestures (port drops,
//! armed-tool clicks) and placement from the Parts panel.

use std::collections::HashSet;

use egui::{Align2, Area, Frame, Id, Order, Pos2, Rect, RichText, Role, Sense, Ui, vec2};
use openflume_core::schema::{
    BranchId, ConductorId, InterfaceId, InterfaceKind, NodeKind, SolidKind,
};

use super::CanvasState;
use super::scene::Scene;
use crate::state::component_library::{ResolvedTool, resolve_branch_tool};
use crate::state::component_registry::{
    component_label, conductor_label, default_conductor, interface_label,
};
use crate::state::connection_rules::{
    ConductorKind, can_start_conductor, can_start_fluid_branch, compatible_conductor_kinds,
    conductor_endpoint_error, fluid_branch_endpoint_error, interface_endpoint_error,
};
pub use crate::state::parts::PlaceKind;
use crate::state::parts::{PartKind, filter_type_choices, type_choices};
use crate::state::repeat_selection::{analyze_repeat_selection, analyze_split_selection};
use crate::state::selection::{EntityKind, Selection};
use crate::state::store::{CanvasView, Placement, Store};
use crate::ui::components::{self as c, ButtonKind};
use crate::ui::icons::{
    Icon, eye_toggle, icon_button, icon_button_small, icon_menu, icon_text_button,
    icon_text_button_kind, icon_toggle, relabel,
};
use crate::ui::theme;
use crate::ui::tokens::{color, font, size, space, stroke};

/// Things the canvas asks the app shell to open or do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CanvasRequest {
    Repeat,
    Split(String),
    TextView,
    TableView,
    /// Open the component authoring dialog; with a connection, the new
    /// component is placed on it when created.
    NewComponent(Option<(String, String)>),
    /// Rescan the component library.
    RefreshLibrary,
    /// Open the component library window.
    LibraryWindow,
    /// Show the Parts panel and focus its search (`/`).
    ShowParts,
    /// Start a run (Ctrl/Cmd+Enter, the status pill).
    Run,
    /// Load a bundled example by name (the empty state).
    LoadExample(String),
    /// Start a new model from a problem template id (the empty state).
    NewTemplate(String),
    /// Open the validation issues list (the status pill).
    ShowIssues,
}

/// An open member picker: a connection dropped on a subnetwork container with
/// several qualifying members.
#[derive(Debug, Clone)]
pub struct ChooserState {
    pub pos: Pos2,
    pub kind: ChooserKind,
}

#[derive(Debug, Clone)]
pub enum ChooserKind {
    /// "Select member node": a group endpoint with several qualifying members.
    Members {
        from: String,
        members: Vec<String>,
        tool: Option<ArmedTool>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArmedTool {
    Branch(String),
    Conductor(ConductorKind),
    Interface(InterfaceKind),
}

/// The type chip on a newly created connection ("Pipe ▾"): one click lists
/// the common types plus a search.  It lives while its connection stays
/// selected and fades out when the user moves on; the context menu and a
/// double-click bring it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeChip {
    pub edge: String,
    /// What the edge is: `Branch`, `Conductor` or `Interface`.
    pub kind: EntityKind,
    /// The type list is open.
    pub open: bool,
    pub query: String,
    /// "All components…" was picked: list everything, not the short list.
    pub all: bool,
}

impl TypeChip {
    pub fn new(edge: &str, conductor: bool, open: bool) -> Self {
        Self::of(
            edge,
            if conductor {
                EntityKind::Conductor
            } else {
                EntityKind::Branch
            },
            open,
        )
    }

    /// The chip of an interface: it lists the interface types.
    pub fn interface(edge: &str, open: bool) -> Self {
        Self::of(edge, EntityKind::Interface, open)
    }

    fn of(edge: &str, kind: EntityKind, open: bool) -> Self {
        TypeChip {
            edge: edge.to_string(),
            kind,
            open,
            query: String::new(),
            all: false,
        }
    }

    fn for_tool(edge: &str, tool: &ArmedTool, open: bool) -> Self {
        let kind = match tool {
            ArmedTool::Branch(_) => EntityKind::Branch,
            ArmedTool::Conductor(_) => EntityKind::Conductor,
            ArmedTool::Interface(_) => EntityKind::Interface,
        };
        Self::of(edge, kind, open)
    }
}

/// A right-click menu on an element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenu {
    pub pos: Pos2,
    pub hit: super::paint::Hit,
}

fn conductor_kind_of(name: &str) -> Option<ConductorKind> {
    crate::state::connection_rules::CONDUCTOR_KINDS
        .iter()
        .copied()
        .find(|k| k.as_str() == name)
}

pub(super) fn armed(store: &Store) -> Option<ArmedTool> {
    if let Some(k) = store.view.interface_tool {
        return Some(ArmedTool::Interface(k));
    }
    if let Some(c) = &store.view.conductor_tool {
        return conductor_kind_of(c).map(ArmedTool::Conductor);
    }
    store.view.branch_tool.clone().map(ArmedTool::Branch)
}

/// What the user calls a branch tool: a built-in label or the library
/// component's label.
pub(crate) fn branch_tool_label(store: &Store, tool: &str) -> String {
    match resolve_branch_tool(Some(tool), &store.library().components) {
        ResolvedTool::Local(c) => c.display_label().to_string(),
        ResolvedTool::StaleLocal(key) => key.unwrap_or_else(|| tool.to_string()),
        _ => component_label(tool).to_string(),
    }
}

/// The tool id of a branch's current component (`userComponent:<key>` for a
/// library component).
fn branch_tool_of(store: &Store, id: &str) -> Option<String> {
    use openflume_core::schema::BranchComponent;
    let b = store.config().branches.iter().find(|b| b.id == id)?;
    Some(match &b.component {
        BranchComponent::UserComponent { component, .. } => {
            crate::state::component_library::local_component_tool_id(component)
        }
        c => c.type_name().to_string(),
    })
}

/// Members of a group a connection could land on.
pub fn group_members(store: &Store, gid: &str) -> Vec<String> {
    store
        .config()
        .nodes
        .iter()
        .filter(|n| n.group.as_deref() == Some(gid))
        .map(|n| n.id.to_string())
        .chain(
            store
                .config()
                .solid_nodes
                .iter()
                .flatten()
                .filter(|n| n.group.as_deref() == Some(gid))
                .map(|n| n.id.to_string()),
        )
        .collect()
}

/// Nodes that may be the next click of the armed tool: before a source is
/// picked, "can start this connection"; after, "legal partner".
pub fn eligible_targets(store: &Store, scene: &Scene) -> Option<HashSet<String>> {
    let tool = armed(store)?;
    let cfg = store.config();
    let pending = store
        .view
        .pending_source_node_id
        .as_deref()
        .or(store.view.pending_conductor_source_id.as_deref());
    Some(
        scene
            .nodes
            .iter()
            .filter(|n| match (&tool, pending) {
                (ArmedTool::Branch(_) | ArmedTool::Interface(_), None) => {
                    can_start_fluid_branch(cfg, &n.id)
                }
                (ArmedTool::Branch(_), Some(src)) => {
                    n.id != src && fluid_branch_endpoint_error(cfg, src, &n.id).is_none()
                }
                (ArmedTool::Interface(_), Some(src)) => {
                    n.id != src && interface_endpoint_error(cfg, src, &n.id).is_none()
                }
                (ArmedTool::Conductor(k), None) => can_start_conductor(cfg, *k, &n.id),
                (ArmedTool::Conductor(k), Some(src)) => {
                    n.id != src && conductor_endpoint_error(cfg, *k, src, &n.id).is_none()
                }
            })
            .map(|n| n.id.clone())
            .collect(),
    )
}

/// Create a connection with an explicit tool; a created branch becomes the
/// type remembered for the next port drag and carries the type chip.
fn create(store: &mut Store, st: &mut CanvasState, from: &str, to: &str, tool: &ArmedTool) {
    let result = match tool {
        ArmedTool::Branch(component) => store
            .connect_branch_with_tool(from, to, component)
            .map(BranchId::into_string),
        ArmedTool::Conductor(kind) => store
            .connect_conductor(from, to, *kind)
            .map(ConductorId::into_string),
        ArmedTool::Interface(kind) => store
            .connect_interface(from, to, *kind)
            .map(InterfaceId::into_string),
    };
    match result {
        Ok(id) => {
            if let ArmedTool::Branch(component) = tool {
                store.set_last_component(component);
            }
            st.type_chip = Some(TypeChip::for_tool(&id, tool, false));
        }
        Err(e) => st.connect_error = Some(e),
    }
}

/// The pending click-click source of `tool`: interfaces join fluid nodes and
/// share the branch's.
fn pending_source(store: &Store, tool: &ArmedTool) -> Option<String> {
    match tool {
        ArmedTool::Branch(_) | ArmedTool::Interface(_) => store.view.pending_source_node_id.clone(),
        ArmedTool::Conductor(_) => store.view.pending_conductor_source_id.clone(),
    }
}

/// Click-click creation with an armed tool.
pub fn armed_click(store: &mut Store, st: &mut CanvasState, id: &str) {
    let Some(tool) = armed(store) else { return };
    let pending = pending_source(store, &tool);
    let set_pending = |store: &mut Store, v: Option<String>| match &tool {
        ArmedTool::Branch(_) | ArmedTool::Interface(_) => store.set_pending_source_node_id(v),
        ArmedTool::Conductor(_) => store.set_pending_conductor_source_id(v),
    };
    match pending {
        None => {
            let cfg = store.config();
            let ok = match &tool {
                ArmedTool::Branch(_) | ArmedTool::Interface(_) => can_start_fluid_branch(cfg, id),
                ArmedTool::Conductor(k) => can_start_conductor(cfg, *k, id),
            };
            if ok {
                set_pending(store, Some(id.to_string()));
            } else {
                st.connect_error = Some(match &tool {
                    ArmedTool::Branch(_) => {
                        "Fluid branches can connect only fluid nodes".to_string()
                    }
                    ArmedTool::Interface(_) => {
                        "Interfaces can connect only fluid nodes".to_string()
                    }
                    ArmedTool::Conductor(k) => conductor_endpoint_error(cfg, *k, id, id)
                        .unwrap_or("This node cannot start that connection")
                        .to_string(),
                });
            }
        }
        // Clicking the armed source a second time releases it.
        Some(src) if src == id => set_pending(store, None),
        Some(src) => {
            create(store, st, &src, id, &tool);
            set_pending(store, None);
        }
    }
}

/// Click on a group container with a tool armed: one qualifying member
/// connects straight through, several open the member picker.
pub fn armed_group_click(store: &mut Store, st: &mut CanvasState, members: &[String], at: Pos2) {
    let Some(tool) = armed(store) else { return };
    let Some(src) = pending_source(store, &tool) else {
        return;
    };
    let cfg = store.config();
    let qualifying: Vec<String> = members
        .iter()
        .filter(|m| match &tool {
            ArmedTool::Branch(_) => fluid_branch_endpoint_error(cfg, &src, m).is_none(),
            ArmedTool::Conductor(k) => conductor_endpoint_error(cfg, *k, &src, m).is_none(),
            ArmedTool::Interface(_) => interface_endpoint_error(cfg, &src, m).is_none(),
        })
        .cloned()
        .collect();
    match qualifying.as_slice() {
        [] => {
            st.connect_error =
                Some("No member of that subnetwork can accept this connection".into())
        }
        [only] => {
            create(store, st, &src, only, &tool);
            match &tool {
                ArmedTool::Branch(_) | ArmedTool::Interface(_) => {
                    store.set_pending_source_node_id(None)
                }
                ArmedTool::Conductor(_) => store.set_pending_conductor_source_id(None),
            }
        }
        _ => {
            st.chooser = Some(ChooserState {
                pos: at,
                kind: ChooserKind::Members {
                    from: src,
                    members: qualifying,
                    tool: Some(tool),
                },
            })
        }
    }
}

/// The connection a port drag dropped on `to` makes, with no chooser: the
/// armed tool when one is armed, else a fluid branch of the last-used type,
/// else the first thermal tie the two nodes allow.  An illegal pair shows the
/// most specific rule that was broken.
pub fn connect_nodes(store: &mut Store, st: &mut CanvasState, from: &str, to: &str) {
    if to == from {
        return;
    }
    if let Some(tool) = armed(store) {
        create(store, st, from, to, &tool);
        return;
    }
    let cfg = store.config();
    if fluid_branch_endpoint_error(cfg, from, to).is_none() {
        let tool = store.last_component().to_string();
        create(store, st, from, to, &ArmedTool::Branch(tool));
        return;
    }
    if let Some(kind) = compatible_conductor_kinds(cfg, from, to).first().copied() {
        create(store, st, from, to, &ArmedTool::Conductor(kind));
        return;
    }
    let err =
        fluid_branch_endpoint_error(cfg, from, to).unwrap_or("These nodes cannot be connected");
    st.connect_error = Some(err.to_string());
}

/// A port drag was released over a subnetwork container: one qualifying
/// member connects straight through, several open the member picker.
pub fn connect_to_group(store: &mut Store, st: &mut CanvasState, from: &str, gid: &str, at: Pos2) {
    let members = group_members(store, gid);
    let cfg = store.config();
    let qualifying: Vec<String> = members
        .into_iter()
        .filter(|m| {
            fluid_branch_endpoint_error(cfg, from, m).is_none()
                || !compatible_conductor_kinds(cfg, from, m).is_empty()
        })
        .collect();
    match qualifying.as_slice() {
        [] => {
            st.connect_error =
                Some("No member of that subnetwork can accept this connection".into());
        }
        [only] => {
            let only = only.clone();
            connect_nodes(store, st, from, &only);
        }
        _ => {
            st.chooser = Some(ChooserState {
                pos: at,
                kind: ChooserKind::Members {
                    from: from.to_string(),
                    members: qualifying,
                    tool: armed(store),
                },
            });
        }
    }
}

/// A port drag released over empty canvas at `world`: a new node plus the
/// connection, in one undo step (see `Store::extend_from`).
pub fn extend_into_space(
    store: &mut Store,
    st: &mut CanvasState,
    from: &str,
    world: Pos2,
    group_tab: Option<&str>,
) {
    let tool = match armed(store) {
        Some(ArmedTool::Branch(t)) => t,
        Some(ArmedTool::Interface(_)) => {
            st.connect_error = Some("Drop an interface on a second fluid node".into());
            return;
        }
        _ => store.last_component().to_string(),
    };
    match store.extend_from(from, (world.x as f64, world.y as f64), &tool, group_tab) {
        Ok(ext) => {
            if !ext.edge.is_conductor() {
                store.set_last_component(&tool);
            }
            st.type_chip = Some(TypeChip::new(
                ext.edge.as_str(),
                ext.edge.is_conductor(),
                false,
            ));
            st.reveal = Some((ext.node.into_string(), 3));
        }
        Err(e) => st.connect_error = Some(e),
    }
}

fn chooser_popup(ui: &mut Ui, store: &mut Store, st: &mut CanvasState) {
    let Some(chooser) = st.chooser.clone() else {
        return;
    };
    let mut close = false;
    Area::new(Id::unique("canvas-chooser"))
        .order(Order::Foreground)
        .fixed_pos(chooser.pos)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(210.0);
                match &chooser.kind {
                    ChooserKind::Members {
                        from,
                        members,
                        tool,
                    } => {
                        ui.label(RichText::new("Select member node").strong());
                        for m in members {
                            if ui.button(m).clicked() {
                                match tool {
                                    Some(t) => create(store, st, from, m, t),
                                    None => connect_nodes(store, st, from, m),
                                }
                                store.set_pending_source_node_id(None);
                                store.set_pending_conductor_source_id(None);
                                close = true;
                            }
                        }
                    }
                }
                ui.separator();
                if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                    close = true;
                }
            });
        });
    if close {
        st.chooser = None;
    }
}

// ── the type chip ───────────────────────────────────────────────────────

/// Screen middle of a connection's drawn curve.
fn edge_mid(
    scene: &Scene,
    st: &mut CanvasState,
    id: &str,
    kind: EntityKind,
    rect: Rect,
    group: Option<&str>,
) -> Option<Pos2> {
    let e = scene
        .edges
        .iter()
        .find(|e| e.id == id && super::edge_entity(&e.kind) == kind)?;
    let v = *st.view_for(group);
    Some(v.to_screen(rect.min, e.mid_point()))
}

/// The display name of a connection's current type ("Pipe", "Radiation").
fn edge_type_label(store: &Store, id: &str, kind: EntityKind) -> Option<String> {
    match kind {
        EntityKind::Conductor => store
            .config()
            .conductors
            .iter()
            .flatten()
            .find(|c| c.id == id)
            .map(|c| conductor_label(c.spec.kind()).to_string()),
        EntityKind::Interface => interface_of(store, id).map(|i| interface_label(i).to_string()),
        _ => branch_tool_of(store, id).map(|t| branch_tool_label(store, &t)),
    }
}

/// The type of interface `id`, if it exists.
fn interface_of(store: &Store, id: &str) -> Option<InterfaceKind> {
    store
        .config()
        .interfaces
        .iter()
        .flatten()
        .find(|i| i.id == id)
        .map(|i| i.kind)
}

/// Whether connection `id` of `kind` exists in the model.
fn edge_exists(store: &Store, id: &str, kind: EntityKind) -> bool {
    let c = store.config();
    match kind {
        EntityKind::Conductor => c.conductors.iter().flatten().any(|k| k.id == id),
        EntityKind::Interface => c.interfaces.iter().flatten().any(|i| i.id == id),
        _ => c.branches.iter().any(|b| b.id == id),
    }
}

/// The chip over a fresh (or re-opened) connection and its type list.
fn type_chip(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    group_tab: Option<&str>,
    rect: Rect,
) {
    let Some(mut chip) = st.type_chip.clone() else {
        return;
    };
    // Branch and conductor ids are separate namespaces: the chip belongs to
    // the selection only if the kinds match too.
    let selected = store.selection().kind() == Some(chip.kind)
        && store.selection().id() == Some(chip.edge.as_str());
    let fade_id = Id::unique(("type-chip-fade", &chip.edge));
    let alpha = ui.ctx().animate_bool_with_time(fade_id, selected, 0.25);
    if !selected {
        chip.open = false;
    }
    if alpha <= 0.0 && !selected {
        st.type_chip = None;
        return;
    }
    let Some(mid) = edge_mid(scene, st, &chip.edge, chip.kind, rect, group_tab) else {
        // Created this frame (the scene predates it): drawn from the next.
        let exists = edge_exists(store, &chip.edge, chip.kind);
        st.type_chip = exists.then_some(chip);
        return;
    };
    if !rect.contains(mid) {
        // Scrolled out of view (or under a dock): keep it for when it returns.
        st.type_chip = Some(chip);
        return;
    }
    let Some(current_label) = edge_type_label(store, &chip.edge, chip.kind) else {
        st.type_chip = None;
        return;
    };
    let chip_pos = mid + vec2(0.0, -26.0);
    let area = Area::new(Id::unique(("type-chip", group_tab)))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(chip_pos)
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            ui.set_opacity(alpha);
            let r = ui.add(c::select_button(&current_label).selected(chip.open));
            relabel(
                &r,
                Role::Button,
                &format!("Change type: {current_label}"),
                Some(chip.open),
            );
            let r = r.on_hover_text("Change the type of this connection (keeps its endpoints)");
            if r.clicked() {
                chip.open = !chip.open;
                chip.query.clear();
                chip.all = false;
            }
            r.rect
        });
    let chip_rect = area.inner;
    if chip.open {
        let mut pick: Option<String> = None;
        let resp = Area::new(Id::unique(("type-chip-list", group_tab)))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_TOP)
            .fixed_pos(chip_rect.center_bottom() + vec2(0.0, 4.0))
            .constrain_to(rect)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(190.0);
                    if chip.kind == EntityKind::Interface {
                        for kind in InterfaceKind::ALL {
                            let label = interface_label(kind);
                            if ui.selectable_label(label == current_label, label).clicked() {
                                pick = Some(kind.as_str().to_string());
                            }
                        }
                        return;
                    }
                    if chip.kind == EntityKind::Conductor {
                        let (from, to) = store
                            .config()
                            .conductors
                            .iter()
                            .flatten()
                            .find(|c| c.id == chip.edge)
                            .map(|c| (c.from.clone(), c.to.clone()))
                            .unwrap_or_default();
                        for kind in
                            compatible_conductor_kinds(store.config(), from.as_str(), to.as_str())
                        {
                            let label = conductor_label(kind.as_str());
                            if ui.selectable_label(label == current_label, label).clicked() {
                                pick = Some(kind.as_str().to_string());
                            }
                        }
                        return;
                    }
                    let search = crate::ui::components::text_edit(
                        ui,
                        egui::TextEdit::singleline(&mut chip.query)
                            .id(Id::unique("type-chip-search"))
                            .hint_text("Change to…"),
                        180.0,
                    );
                    if !search.has_focus() && chip.query.is_empty() && !chip.all {
                        search.request_focus();
                    }
                    let choices = type_choices(&store.library().components);
                    let shown: Vec<&(String, String)> = if chip.all && chip.query.trim().is_empty()
                    {
                        choices.iter().collect()
                    } else {
                        filter_type_choices(&choices, &chip.query)
                    };
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for (tool, label) in &shown {
                                if ui
                                    .selectable_label(label == &current_label, label.as_str())
                                    .clicked()
                                {
                                    pick = Some(tool.clone());
                                }
                            }
                            if shown.is_empty() {
                                ui.label(RichText::new("No match").small().color(theme::TEXT_3));
                            }
                        });
                    if (search.has_focus() || search.lost_focus())
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && let Some((tool, _)) = shown.first()
                    {
                        pick = Some(tool.clone());
                    }
                    if !chip.all && chip.query.trim().is_empty() {
                        let more = choices.len().saturating_sub(shown.len());
                        if more > 0
                            && ui
                                .link(format!("All {} components…", choices.len()))
                                .clicked()
                        {
                            chip.all = true;
                        }
                    }
                });
            });
        let list_rect = Some(resp.response.rect);
        if let Some(tool) = pick {
            match chip.kind {
                EntityKind::Conductor => {
                    if let Some(spec) = default_conductor(&tool) {
                        let edge = chip.edge.clone();
                        store.update_conductor(&edge, |c| c.spec = spec);
                    }
                }
                EntityKind::Interface => {
                    if let Some(kind) = InterfaceKind::from_name(&tool) {
                        store.set_interface_type(&chip.edge, kind);
                    }
                }
                _ => match store.set_branch_type(&chip.edge, &tool) {
                    Ok(()) => store.set_last_component(&tool),
                    Err(e) => st.connect_error = Some(e),
                },
            }
            chip.open = false;
        }
        // A click outside the chip and its list closes the list.
        let outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer.interact_pos().is_some_and(|p| {
                    !chip_rect.contains(p) && !list_rect.is_some_and(|r| r.contains(p))
                })
        });
        if outside {
            chip.open = false;
        }
    }
    st.type_chip = Some(chip);
}

/// Right-click menu on an element: Change type… on a connection, Duplicate,
/// Delete, then the same structural actions as the selection bar's overflow.
fn context_menu(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    use super::paint::Hit;
    let Some(menu) = st.context.clone() else {
        return;
    };
    let mut close = false;
    let resp = Area::new(Id::unique("canvas-context-menu"))
        .order(Order::Foreground)
        .fixed_pos(menu.pos)
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(160.0);
                if let Hit::Branch(id) | Hit::Conductor(id) | Hit::Interface(id) = &menu.hit
                    && icon_text_button(ui, Icon::Rename, "Change type…").clicked()
                {
                    st.type_chip = Some(match menu.hit {
                        Hit::Conductor(_) => TypeChip::new(id, true, true),
                        Hit::Interface(_) => TypeChip::interface(id, true),
                        _ => TypeChip::new(id, false, true),
                    });
                    close = true;
                }
                if icon_text_button(ui, Icon::Duplicate, "Duplicate")
                    .on_hover_text("Duplicate (Ctrl/Cmd+D): one copy beside the original")
                    .clicked()
                {
                    store.duplicate_selection();
                    close = true;
                }
                if icon_text_button_kind(ui, ButtonKind::DangerGhost, Icon::Delete, "Delete")
                    .on_hover_text("Delete / Backspace")
                    .clicked()
                {
                    store.delete_selection();
                    close = true;
                }
                ui.separator();
                if structural_actions(ui, store, group_tab, requests) {
                    close = true;
                }
            });
        });
    let outside = ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !resp.response.rect.contains(p))
    });
    if close || outside {
        st.context = None;
    }
}

// ── placement ───────────────────────────────────────────────────────────

/// Place a node-like part with its canvas defaults.
pub fn place(store: &mut Store, kind: PlaceKind, at: Placement, group_tab: Option<&str>) {
    match kind {
        PlaceKind::Internal => {
            store.place_fluid_node(NodeKind::Internal, at, group_tab);
        }
        PlaceKind::Boundary => {
            store.place_fluid_node(NodeKind::Boundary, at, group_tab);
        }
        PlaceKind::Solid => {
            store.place_solid_node(SolidKind::Solid, at, group_tab);
        }
        PlaceKind::Ambient => {
            store.place_solid_node(SolidKind::Ambient, at, group_tab);
        }
        PlaceKind::Note => {
            let (x, y) = match at {
                Placement::Pointer(x, y) | Placement::Free(x, y) => (x, y),
            };
            store.place_note((x, y), group_tab);
        }
        // The tank's fill limits and interfacial coefficients come from
        // the user: the New two-zone tank dialog asks for them.
        PlaceKind::Tank => store.request_new_tank(at, group_tab),
    }
}

/// Finish a drag from the Parts panel: draw the part under the pointer, and on
/// release over the canvas place a node there, or retype the connection under
/// the pointer with a flow or thermal part (dropped elsewhere, the part is
/// armed for click-click connecting instead).
pub fn finish_placing(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    group_tab: Option<&str>,
    rect: Rect,
) {
    let Some(kind) = st.placing.clone() else {
        return;
    };
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let down = ui.input(|i| i.pointer.primary_down());
    let label = match &kind {
        PartKind::Place(k) => k.label().to_string(),
        PartKind::Branch(t) => branch_tool_label(store, t),
        PartKind::Conductor(k) => conductor_label(k.as_str()).to_string(),
        PartKind::Interface(k) => interface_label(*k).to_string(),
        PartKind::Shaft => "Shaft".to_string(),
    };
    if let Some(p) = pointer {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            Order::Tooltip,
            Id::unique("part-drag-ghost"),
        ));
        painter.circle_stroke(p, space::S04, stroke::focus(color::SELECTION));
        painter.text(
            p + vec2(space::S05, 0.0),
            Align2::LEFT_CENTER,
            &label,
            font::LABEL.font_id(),
            color::TEXT_PRIMARY,
        );
    }
    if down {
        return;
    }
    st.placing = None;
    let Some(p) = pointer.filter(|p| rect.contains(*p)) else {
        return;
    };
    let view = *st.view_for(group_tab);
    let w = view.to_world(rect.min, p);
    match kind {
        PartKind::Place(k) => place(
            store,
            k,
            Placement::Pointer(w.x as f64, w.y as f64),
            group_tab,
        ),
        PartKind::Branch(tool) => {
            let hit = super::hit_test(scene, w, view.zoom, true);
            if let Some(super::paint::Hit::Branch(id)) = hit {
                match store.set_branch_type(&id, &tool) {
                    Ok(()) => {
                        store.set_last_component(&tool);
                        store.set_selection(Selection::Branch(id.clone().into()));
                        st.type_chip = Some(TypeChip::new(&id, false, false));
                    }
                    Err(e) => st.connect_error = Some(e),
                }
            } else {
                store.set_conductor_tool(None);
                store.set_branch_tool(Some(tool));
            }
        }
        PartKind::Conductor(k) => {
            let hit = super::hit_test(scene, w, view.zoom, true);
            let edge = match hit {
                Some(super::paint::Hit::Conductor(id)) => scene
                    .edges
                    .iter()
                    .find(|e| e.id == id)
                    .map(|e| (id.clone(), e.from.clone(), e.to.clone())),
                _ => None,
            };
            match edge {
                Some((id, from, to))
                    if compatible_conductor_kinds(store.config(), &from, &to).contains(&k) =>
                {
                    if let Some(spec) = default_conductor(k.as_str()) {
                        store.update_conductor(&id, |c| c.spec = spec);
                        store.set_selection(Selection::Conductor(id.into()));
                    }
                }
                _ => {
                    store.set_branch_tool(None);
                    store.set_conductor_tool(Some(k.as_str().to_string()));
                }
            }
        }
        PartKind::Interface(k) => {
            let hit = super::hit_test(scene, w, view.zoom, true);
            if let Some(super::paint::Hit::Interface(id)) = hit {
                store.set_interface_type(&id, k);
                store.set_selection(Selection::Interface(id.into()));
            } else {
                store.set_interface_tool(Some(k));
            }
        }
        PartKind::Shaft => {
            // Dropped on a machine: link it (on the selected shaft, or a new
            // one); elsewhere: arm the tool.
            match super::hit_test(scene, w, view.zoom, true) {
                Some(super::paint::Hit::Branch(id)) => {
                    if let Err(e) = store.shaft_tool_pick(&id) {
                        st.connect_error = Some(e);
                    }
                }
                _ => store.set_shaft_tool(true),
            }
        }
    }
}

// ── the view cluster ────────────────────────────────────────────────────

/// Bottom-left, icon-only: zoom − / % / + / Fit, 3D, labels, grid, view options
/// (visibility), the global map and an overflow with the model views and the
/// component library.
fn view_cluster(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    let resp = Area::new(Id::unique(("canvas-view-cluster", group_tab)))
        .order(Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(rect.left_bottom() + vec2(8.0, -8.0))
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            crate::ui::surface::floating(ui.style())
                .inner_margin(space::m(space::S02))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::S01;
                        let physical = store.view.canvas_view == CanvasView::Physical;
                        let zoom_by = |st: &mut CanvasState, f: f32| {
                            let v = st.view_for(group_tab);
                            v.zoom_about(rect.min, rect.center(), f);
                        };
                        // A narrow canvas keeps Fit and drops the step buttons
                        // (pinch and Ctrl/Cmd + scroll still zoom).
                        if rect.width() >= 340.0 {
                            if icon_button(
                                ui,
                                Icon::ZoomOut,
                                "Zoom out (Ctrl/Cmd + scroll, or pinch)",
                            )
                            .clicked()
                            {
                                zoom_by(st, 1.0 / 1.25);
                            }
                            let pct = (st.view_for(group_tab).zoom * 100.0).round() as i32;
                            ui.label(
                                RichText::new(format!("{pct}%"))
                                    .small()
                                    .color(theme::TEXT_2),
                            );
                            if icon_button(
                                ui,
                                Icon::ZoomIn,
                                "Zoom in (Ctrl/Cmd + scroll, or pinch)",
                            )
                            .clicked()
                            {
                                zoom_by(st, 1.25);
                            }
                        }
                        if icon_button(ui, Icon::Fit, "Fit to view (F)").clicked() {
                            st.refit = true;
                        }
                        ui.separator();
                        if icon_toggle(
                            ui,
                            Icon::Cube,
                            physical,
                            "3D view: project the model onto its physical positions (meters)",
                        )
                        .clicked()
                        {
                            store.set_canvas_view(if physical {
                                CanvasView::Schematic
                            } else {
                                CanvasView::Physical
                            });
                            st.refit = true;
                        }
                        let labels = store.prefs.show_labels;
                        let mut b = egui::Button::new(theme::text(
                            &font::BODY,
                            "Aa",
                            if labels {
                                color::TEXT_ON_HIGHLIGHT
                            } else {
                                color::ICON_SECONDARY
                            },
                        ))
                        .min_size(vec2(size::CONTROL_XS, size::CONTROL_XS))
                        .frame_when_inactive(labels);
                        if labels {
                            b = b
                                .fill(theme::with_alpha(theme::ACCENT, 110))
                                .stroke(theme::stroke(1.0, theme::LINE_FOCUS));
                        }
                        let r = ui.add(b);
                        relabel(&r, Role::Button, "Labels", Some(labels));
                        if r.on_hover_text(
                            "Labels: names and readouts on the canvas (a pure P&ID when off)",
                        )
                        .clicked()
                        {
                            store.set_show_labels(!labels);
                        }
                        let grid = store.prefs.show_grid;
                        if icon_toggle(
                            ui,
                            Icon::Grid,
                            grid,
                            if grid {
                                "Grid: hide the canvas grid (G)"
                            } else {
                                "Grid: show the canvas grid (G)"
                            },
                        )
                        .clicked()
                        {
                            store.set_show_grid(!grid);
                        }
                        // A show / hide list: toggling an eye keeps it open; a click outside
                        // or Escape closes it (§2.1).
                        icon_menu(
                            ui,
                            Icon::Sliders,
                            "View options: which elements and ties are shown",
                            true,
                            |ui| {
                                let mut v = store.prefs.canvas_visibility;
                                let eye = |ui: &mut Ui, shown: &mut bool, label: &str| {
                                    if eye_toggle(ui, *shown, label).clicked() {
                                        *shown = !*shown;
                                    }
                                };
                                ui.label(RichText::new("Elements").small().color(theme::TEXT_3));
                                eye(ui, &mut v.fluid_nodes, "Fluid nodes");
                                eye(ui, &mut v.thermal_nodes, "Thermal nodes");
                                ui.label(RichText::new("Connections").small().color(theme::TEXT_3));
                                eye(ui, &mut v.fluid_branches, "Fluid branches");
                                eye(ui, &mut v.conduction, "Conduction ties");
                                eye(ui, &mut v.convection, "Convection ties");
                                eye(ui, &mut v.radiation, "Radiation ties");
                                if !v.all_shown()
                                    && icon_text_button(ui, Icon::Refresh, "Reset").clicked()
                                {
                                    v = Default::default();
                                }
                                if v != store.prefs.canvas_visibility {
                                    store.set_canvas_visibility(v);
                                }
                            },
                        );
                        let map = store.prefs.global_map_open;
                        if icon_toggle(
                            ui,
                            Icon::Map,
                            map,
                            "Global map: an overview of the whole network",
                        )
                        .clicked()
                        {
                            store.set_global_map_open(!map);
                        }
                        icon_menu(ui, Icon::More, "More canvas tools", false, |ui| {
                            if icon_text_button(ui, Icon::Text, "Text view")
                                .on_hover_text("The .fn source of the model")
                                .clicked()
                            {
                                requests.push(CanvasRequest::TextView);
                                ui.close();
                            }
                            if icon_text_button(ui, Icon::Table, "Table view")
                                .on_hover_text("Every element in sortable tables")
                                .clicked()
                            {
                                requests.push(CanvasRequest::TableView);
                                ui.close();
                            }
                            ui.separator();
                            if icon_text_button(ui, Icon::Add, "New component…").clicked() {
                                requests.push(CanvasRequest::NewComponent(None));
                                ui.close();
                            }
                            if icon_text_button(ui, Icon::Package, "Component library…").clicked()
                            {
                                requests.push(CanvasRequest::LibraryWindow);
                                ui.close();
                            }
                        });
                    });
                });
        });
    st.cluster_rect = resp.response.rect;
}

/// The selection's screen bounds: its nodes, groups and notes, and the runs
/// of selected connections.
fn selection_bounds(
    store: &Store,
    scene: &Scene,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
) -> Option<Rect> {
    let view = *st.view_for(group_tab);
    let keys = super::selected_item_keys(store, scene);
    let mut world: Option<Rect> = None;
    let mut add = |r: Rect| world = Some(world.map_or(r, |w| w.union(r)));
    for n in scene.nodes.iter().filter(|n| keys.contains(&n.id)) {
        add(n.rect());
    }
    for g in scene.groups.iter().filter(|g| keys.contains(&g.id)) {
        add(g.rect());
    }
    for n in scene.notes.iter().filter(|n| keys.contains(&n.id)) {
        add(n.rect());
    }
    for e in &scene.edges {
        if store
            .selection()
            .contains(super::edge_entity(&e.kind), &e.id)
        {
            add(e.bounds());
        }
    }
    for s in &scene.shafts {
        if store.selection().contains(EntityKind::Shaft, &s.id) {
            let (badge, _) = scene.shaft_geometry(s);
            add(Rect::from_center_size(badge, vec2(24.0, 24.0)));
        }
    }
    let w = world?;
    let mut screen = Rect::from_two_pos(
        view.to_screen(rect.min, w.min),
        view.to_screen(rect.min, w.max),
    );
    // The selection's own names and readouts belong to it too: the bar must
    // not cover them.
    for l in st.drawn_labels() {
        let mine = match l.owner {
            super::LabelOwner::Node(i) => scene.nodes.get(i).is_some_and(|n| keys.contains(&n.id)),
            super::LabelOwner::Edge(i) => scene.edges.get(i).is_some_and(|e| {
                store
                    .selection()
                    .contains(super::edge_entity(&e.kind), &e.id)
            }),
            super::LabelOwner::Ghost(_) => false,
        };
        if mine {
            screen = screen.union(l.rect);
        }
    }
    Some(screen)
}

/// Height of the selection bar (its frame and one row of icon buttons).
const SELECTION_BAR_H: f32 = 30.0;
/// Gap between the selection (with its labels) and the bar.
const SELECTION_BAR_GAP: f32 = 6.0;

/// The top of the selection bar for a selection spanning `bounds` (screen,
/// labels included) in the canvas `rect`: above it, or below it when the
/// type chip sits above the run or there is no room; whichever side fits,
/// else the roomier one, kept inside the canvas.
fn selection_bar_top(bounds: Rect, rect: Rect, prefer_below: bool) -> f32 {
    let above = bounds.top() - SELECTION_BAR_GAP - SELECTION_BAR_H;
    let below = bounds.bottom() + SELECTION_BAR_GAP;
    let fits_above = above >= rect.top() + 4.0;
    let fits_below = below + SELECTION_BAR_H <= rect.bottom() - 4.0;
    let y = match (prefer_below, fits_above, fits_below) {
        (true, _, true) | (false, false, true) => below,
        (false, true, _) | (true, true, false) => above,
        _ => {
            if bounds.top() - rect.top() > rect.bottom() - bounds.bottom() {
                above
            } else {
                below
            }
        }
    };
    y.clamp(
        rect.top() + 4.0,
        (rect.bottom() - SELECTION_BAR_H - 4.0).max(rect.top() + 4.0),
    )
}

/// The selection's structural actions beyond Duplicate and Delete, shared by
/// the selection bar's overflow and the right-click menu: "Repeat as chain…"
/// (N chained instances, a different operation from Duplicate's one copy),
/// "Split…" for a pipe, "Create subnetwork".  Returns whether one was taken.
fn structural_actions(
    ui: &mut Ui,
    store: &mut Store,
    group_tab: Option<&str>,
    requests: &mut Vec<CanvasRequest>,
) -> bool {
    let cfg = store.config();
    let repeat = analyze_repeat_selection(cfg, store.selection(), store.canvas_selection());
    let split = analyze_split_selection(cfg, store.selection(), store.canvas_selection());
    let eligible = store.eligible_subnetwork_members();
    let machines = store.selected_free_machines();
    let mut acted = false;
    if !machines.is_empty()
        && icon_text_button(ui, Icon::Link, LINK_ON_SHAFT)
            .on_hover_text(LINK_ON_SHAFT_TIP)
            .clicked()
    {
        let _ = store.create_shaft(&machines);
        acted = true;
    }
    if group_tab.is_none() {
        let r = ui
            .add_enabled_ui(repeat.can_repeat, |ui| {
                icon_text_button(ui, Icon::Stack, REPEAT_AS_CHAIN)
            })
            .inner;
        if repeat.can_repeat {
            if r.on_hover_text(REPEAT_AS_CHAIN_TIP).clicked() {
                requests.push(CanvasRequest::Repeat);
                acted = true;
            }
        } else {
            r.on_disabled_hover_text(repeat.reason.clone().unwrap_or_default());
        }
    }
    if let Some(branch) = &split.branch_id
        && icon_text_button(ui, Icon::Pipe, "Split…")
            .on_hover_text("Divide this pipe into N equal series segments")
            .clicked()
    {
        requests.push(CanvasRequest::Split(branch.clone()));
        acted = true;
    }
    if group_tab.is_none() {
        let r = ui
            .add_enabled_ui(eligible.len() >= 2, |ui| {
                icon_text_button(ui, Icon::Tree, "Create subnetwork")
            })
            .inner;
        if eligible.len() >= 2 {
            if r.on_hover_text("Ctrl/Cmd+G").clicked() {
                store.create_subnetwork();
                acted = true;
            }
        } else {
            r.on_disabled_hover_text("Select at least two ungrouped nodes");
        }
    }
    acted
}

/// The name of the shaft-linking action everywhere it appears.
pub const LINK_ON_SHAFT: &str = "Link on a new shaft";
const LINK_ON_SHAFT_TIP: &str = "Put the selected pumps, turbines and compressors on one new shaft";

/// The name of the chain-repeat action everywhere it appears.
pub const REPEAT_AS_CHAIN: &str = "Repeat as chain…";
const REPEAT_AS_CHAIN_TIP: &str =
    "Chain the selected unit into N series instances (Duplicate makes one copy)";

/// A small bar just above the selection: for one connection its type
/// ("Pipe ▾", which opens the type chip's list), then Duplicate, Delete and
/// an overflow with the structural actions.  Kept inside the canvas.
fn selection_menu(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    if store.selection().is_none() && store.canvas_selection().is_empty() {
        return;
    }
    if st.type_chip.as_ref().is_some_and(|c| c.open) {
        return;
    }
    let Some(bounds) = selection_bounds(store, scene, st, group_tab, rect) else {
        return;
    };
    // Above the selection, or below it when there is no room; a fresh
    // connection's type chip sits above its run, so the bar goes below it.
    let chip = st.type_chip.is_some();
    let single_edge = match store.selection() {
        Selection::Branch(id) if store.canvas_selection().is_empty() => {
            Some((id.to_string(), EntityKind::Branch))
        }
        Selection::Conductor(id) if store.canvas_selection().is_empty() => {
            Some((id.to_string(), EntityKind::Conductor))
        }
        Selection::Interface(id) if store.canvas_selection().is_empty() => {
            Some((id.to_string(), EntityKind::Interface))
        }
        _ => None,
    };
    let chip_shown = st
        .type_chip
        .as_ref()
        .zip(single_edge.as_ref())
        .is_some_and(|(c, (id, _))| &c.edge == id);
    let anchor = egui::pos2(
        bounds.center().x.clamp(
            rect.left() + 60.0,
            (rect.right() - 60.0).max(rect.left() + 60.0),
        ),
        selection_bar_top(bounds, rect, chip),
    );
    Area::new(Id::unique(("selection-menu", group_tab)))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(anchor)
        .constrain_to(rect)
        .show(ui.ctx(), |ui| {
            crate::ui::surface::floating(ui.style())
                .inner_margin(space::m(space::S02))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = space::S01;
                        // One connection: its type leads the bar.  The list is the
                        // type chip's (short list first, then all), so the chip
                        // opens over the run; while a chip already shows for this
                        // connection it is the control and the bar leaves it out.
                        if let Some((id, kind)) = single_edge
                            && !chip_shown
                            && let Some(label) = edge_type_label(store, &id, kind)
                        {
                            let r = ui.add(
                                egui::Button::new(
                                    font::BODY
                                        .rich(format!("{label}  {}", Icon::CaretDown.glyph())),
                                )
                                .frame_when_inactive(false),
                            );
                            relabel(&r, Role::Button, &format!("Change type: {label}"), None);
                            if r.on_hover_text("Change type (keeps its endpoints)")
                                .clicked()
                            {
                                st.type_chip = Some(TypeChip::of(&id, kind, true));
                            }
                            ui.separator();
                        }
                        if !store.selected_free_machines().is_empty()
                            && icon_button(ui, Icon::Link, LINK_ON_SHAFT).clicked()
                        {
                            let machines = store.selected_free_machines();
                            let _ = store.create_shaft(&machines);
                        }
                        if icon_button(ui, Icon::Duplicate, "Duplicate (Ctrl/Cmd+D)").clicked() {
                            store.duplicate_selection();
                        }
                        if crate::ui::icons::icon_button_danger(
                            ui,
                            Icon::Delete,
                            "Delete (Delete / Backspace)",
                        )
                        .clicked()
                        {
                            store.delete_selection();
                        }
                        icon_menu(ui, Icon::More, "More selection actions", false, |ui| {
                            if structural_actions(ui, store, group_tab, requests) {
                                ui.close();
                            }
                        });
                    });
                });
        });
}

fn banners(ui: &mut Ui, store: &mut Store, st: &mut CanvasState, rect: Rect) {
    let pos = Pos2::new(rect.center().x, rect.max.y - 18.0);
    if let Some(err) = st.connect_error.clone() {
        Area::new(Id::unique("connect-error"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style())
                    .fill(theme::with_alpha(theme::DANGER, 60))
                    .show(ui, |ui| {
                        ui.label(RichText::new(err).color(theme::TEXT_1));
                    });
            });
    } else if let Some(tool) = armed(store) {
        let name = match &tool {
            ArmedTool::Branch(c) => branch_tool_label(store, c),
            ArmedTool::Conductor(k) => conductor_label(k.as_str()).to_string(),
            ArmedTool::Interface(k) => interface_label(*k).to_string(),
        };
        let pending = store.view.pending_source_node_id.is_some()
            || store.view.pending_conductor_source_id.is_some();
        Area::new(Id::unique("connect-hint"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                    ui.label(format!(
                        "{name}: {} — Esc releases",
                        if pending {
                            "now click the target node"
                        } else {
                            "click a source node, then click a target node to connect"
                        }
                    ));
                });
            });
    } else if let Some(hx) = store.view.hx_pick.clone() {
        Area::new(Id::unique("connect-hint"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                    ui.label(format!(
                        "Heat exchanger {hx}: click the branch that carries the other stream — Esc skips"
                    ));
                });
            });
    } else if let Some(pick) = store.view.tank_pick.clone() {
        let what = match pick.slot {
            crate::state::tank_ui::BandSlot::Solid => "click the wall's solid node",
            crate::state::tank_ui::BandSlot::LiquidConductor => {
                "click the convection conductor to the liquid"
            }
            crate::state::tank_ui::BandSlot::UllageConductor => {
                "click the convection conductor to the ullage"
            }
        };
        Area::new(Id::unique("connect-hint"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                    ui.label(format!(
                        "Tank {}, wall band {}: {what} — Esc cancels",
                        pick.tank,
                        pick.band + 1
                    ));
                });
            });
    } else if store.view.shaft_tool {
        let joining = match store.selection() {
            Selection::Shaft(id) => {
                format!("click a pump, turbine or compressor to put it on {id}")
            }
            _ => "click a pump, turbine or compressor to put it on a new shaft".to_string(),
        };
        Area::new(Id::unique("connect-hint"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                    ui.label(format!("Shaft: {joining} — Esc releases"));
                });
            });
    }
    if !store.notice().is_empty() {
        let notice = store.notice().to_string();
        Area::new(Id::unique("canvas-notice"))
            .order(Order::Foreground)
            .pivot(Align2::LEFT_BOTTOM)
            .fixed_pos(rect.left_bottom() + vec2(8.0, -48.0))
            .show(ui.ctx(), |ui| {
                crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(notice).small().color(theme::TEXT_2));
                        if icon_button_small(ui, Icon::Close, "Dismiss").clicked() {
                            store.set_notice("");
                        }
                    });
                });
            });
    }
}

fn minimap(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    group_tab: Option<&str>,
    rect: Rect,
) {
    let open = store.prefs.global_map_open;
    Area::new(Id::unique(("global-map", group_tab)))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(rect.max - vec2(8.0, 8.0))
        .show(ui.ctx(), |ui| {
            crate::ui::surface::floating(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Painted, not a label: the view cluster's toggle is
                    // the control called "Global map".
                    let g = ui.painter().layout_no_wrap(
                        "Global map".to_owned(),
                        font::HEADING_01.font_id(),
                        color::TEXT_PRIMARY,
                    );
                    let (r, _) =
                        ui.allocate_exact_size(vec2(g.size().x, size::CONTROL_XS), Sense::hover());
                    ui.painter().galley(
                        egui::pos2(r.left(), r.center().y - g.size().y / 2.0),
                        g,
                        color::TEXT_PRIMARY,
                    );
                    if ui
                        .add(
                            egui::Button::new(
                                if open {
                                    Icon::CaretDown
                                } else {
                                    Icon::CaretRight
                                }
                                .glyph(),
                            )
                            .frame(false),
                        )
                        .on_hover_text(if open {
                            "Collapse global map"
                        } else {
                            "Expand global map"
                        })
                        .clicked()
                    {
                        store.set_global_map_open(!open);
                    }
                });
                if !open {
                    return;
                }
                let Some(bounds) = scene.bounds() else {
                    ui.label(RichText::new("empty").small().color(theme::TEXT_3));
                    return;
                };
                let size = vec2(180.0, 110.0);
                let (r, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let p = ui.painter_at(r);
                p.rect_filled(r, 3.0, theme::BG_0);
                let b = bounds.expand(40.0);
                let scale = (size.x / b.width()).min(size.y / b.height());
                let to_map = |w: Pos2| r.min + ((w - b.min) * scale);
                for n in &scene.nodes {
                    p.circle_filled(to_map(n.center()), 2.5, super::glyphs::node_color(n.shape));
                }
                for g in &scene.groups {
                    p.rect_stroke(
                        Rect::from_min_max(to_map(g.rect().min), to_map(g.rect().max)),
                        1.0,
                        theme::stroke(1.0, theme::GROUP_LINE),
                        egui::StrokeKind::Middle,
                    );
                }
                for e in &scene.edges {
                    let (a, c) = e.run();
                    p.line_segment(
                        [to_map(a), to_map(c)],
                        theme::stroke(0.8, theme::EDGE_BRANCH),
                    );
                }
                let view = *st.view_for(group_tab);
                let vis = view.visible_world(rect.min, rect);
                p.rect_stroke(
                    Rect::from_min_max(to_map(vis.min), to_map(vis.max)).intersect(r),
                    0.0,
                    theme::stroke(1.0, theme::LINE_FOCUS),
                    egui::StrokeKind::Inside,
                );
                if (resp.clicked() || resp.dragged())
                    && let Some(pos) = resp.interact_pointer_pos()
                {
                    let world = b.min + (pos - r.min) / scale;
                    st.view_for(group_tab).center_on(world, rect.size());
                }
            });
        });
}

pub fn show_overlays(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    view_cluster(ui, store, st, group_tab, rect, requests);
    selection_menu(ui, store, st, scene, group_tab, rect, requests);
    type_chip(ui, store, st, scene, group_tab, rect);
    chooser_popup(ui, store, st);
    context_menu(ui, store, st, group_tab, rect, requests);
    if store.view.canvas_view == CanvasView::Physical
        && let Some(preset) = super::physical::controls(ui, rect, store.view.camera3d)
    {
        store.set_camera3d(preset.camera());
        st.refit = true;
    }
    banners(ui, store, st, rect);
    if store.prefs.global_map_open {
        minimap(ui, store, st, scene, group_tab, rect);
    }
}

/// In-place note editor over the double-clicked card.
pub fn note_editor(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    scene: &Scene,
    rect: Rect,
    group_tab: Option<&str>,
) {
    // A freshly placed, still-empty note opens its editor straight away.
    if st.editing_note.is_none()
        && let Selection::Note(id) = store.selection()
        && store
            .config()
            .notes
            .iter()
            .flatten()
            .any(|n| &n.id == id && n.text.is_empty())
        && st.placing.is_none()
        && !ui.memory(|m| m.focused().is_some())
    {
        st.editing_note = Some(id.clone());
    }
    let Some(id) = st.editing_note.clone() else {
        return;
    };
    let Some(note) = scene.notes.iter().find(|n| n.id == id) else {
        st.editing_note = None;
        return;
    };
    let view = *st.view_for(group_tab);
    let r = Rect::from_min_max(
        view.to_screen(rect.min, note.rect().min),
        view.to_screen(rect.min, note.rect().max),
    );
    let buf_id = Id::unique(("note-buf", &id));
    let mut text: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| note.text.clone());
    let mut finish: Option<bool> = None;
    Area::new(Id::unique(("note-editor", &id)))
        .order(Order::Foreground)
        .fixed_pos(r.min)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(theme::NOTE_PAPER)
                .stroke(theme::stroke(2.0, theme::SELECT))
                .inner_margin(6.0)
                .show(ui, |ui| {
                    let te = egui::TextEdit::multiline(&mut text)
                        .id(Id::unique(("note-text", &id)))
                        .desired_rows(3)
                        .hint_text("Write a note…");
                    let resp =
                        crate::ui::components::text_edit(ui, te, (r.width() - 14.0).max(80.0));
                    if !resp.has_focus() && !resp.lost_focus() {
                        resp.request_focus();
                    }
                    if resp.has_focus() {
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            finish = Some(false);
                        } else if ui
                            .input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
                        {
                            finish = Some(true);
                        }
                    } else if resp.lost_focus() {
                        finish = Some(true);
                    }
                    ui.label(theme::text(
                        &font::LABEL,
                        "Ctrl/Cmd+Enter commits · Esc discards",
                        color::TEXT_HELPER,
                    ));
                });
        });
    ui.data_mut(|d| d.insert_temp(buf_id, text.clone()));
    if let Some(commit) = finish {
        if commit {
            let new_text = text.clone();
            store.update_note(&id, |n| n.text = new_text);
        }
        ui.data_mut(|d| d.remove::<String>(buf_id));
        st.editing_note = None;
    }
}

/// The note beside a port drag over empty canvas: what releasing will create.
pub fn extend_hint(ui: &mut Ui, store: &Store, scene: &Scene, at: Pos2) {
    let _ = scene;
    let what = match armed(store) {
        Some(ArmedTool::Branch(t)) => branch_tool_label(store, &t),
        _ => branch_tool_label(store, store.last_component()),
    };
    Area::new(Id::unique("canvas-extend-hint"))
        .order(Order::Tooltip)
        .fixed_pos(at + vec2(space::S05, space::S04))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.label(theme::text(
                    &font::BODY,
                    format!("Release: add {what} + node"),
                    color::TEXT_PRIMARY,
                ));
                ui.label(theme::text(
                    &font::LABEL,
                    "drop on a node to join · Esc cancels",
                    color::TEXT_HELPER,
                ));
            });
        });
}
