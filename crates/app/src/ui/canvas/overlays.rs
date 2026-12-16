//! Canvas overlays: the tool rail, the selection-actions menu, the connection
//! chooser, hint / error banners, the note editor and the global map.

use std::collections::HashSet;

use egui::{
    Align2, Area, Color32, Frame, Id, Order, Pos2, Rect, RichText, Sense, Ui, WidgetType, vec2,
};
use openflume_core::schema::{NodeKind, SolidKind};

use super::scene::{Scene, SceneNode};
use super::{CanvasState, CanvasTool};
use crate::state::component_library::{ResolvedTool, local_component_tool_id, resolve_branch_tool};
use crate::state::component_registry::{
    BRANCH_COMPONENTS, CONDUCTORS, ComponentCategory, component_label, conductor_label,
};
use crate::state::connection_rules::{
    ConductorKind, can_start_conductor, can_start_fluid_branch, compatible_conductor_kinds,
    conductor_endpoint_error, fluid_branch_endpoint_error,
};
use crate::state::repeat_selection::{analyze_repeat_selection, analyze_split_selection};
use crate::state::selection::{EntityKind, Selection};
use crate::state::store::{CanvasView, Placement, Store};
use crate::ui::icons::{Icon, icon_button_small, icon_text_button, icon_text_button_with, relabel};
use crate::ui::theme;

/// Things the canvas asks the app shell to open.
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Internal,
    Boundary,
    Solid,
    Ambient,
    Note,
}

impl PlaceKind {
    fn label(self) -> &'static str {
        match self {
            PlaceKind::Internal => "Internal node",
            PlaceKind::Boundary => "Boundary node",
            PlaceKind::Solid => "Solid node",
            PlaceKind::Ambient => "Ambient node",
            PlaceKind::Note => "Text note",
        }
    }
}

/// An open connection menu.
#[derive(Debug, Clone)]
pub struct ChooserState {
    pub pos: Pos2,
    pub kind: ChooserKind,
}

#[derive(Debug, Clone)]
pub enum ChooserKind {
    /// "Connect with": pick the component or tie for `from → to`.
    Connect { from: String, to: String },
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
}

fn conductor_kind_of(name: &str) -> Option<ConductorKind> {
    crate::state::connection_rules::CONDUCTOR_KINDS
        .iter()
        .copied()
        .find(|k| k.as_str() == name)
}

fn armed(store: &Store) -> Option<ArmedTool> {
    if let Some(c) = &store.view.conductor_tool {
        return conductor_kind_of(c).map(ArmedTool::Conductor);
    }
    store.view.branch_tool.clone().map(ArmedTool::Branch)
}

/// What the user calls an armed branch tool: a built-in label or the library
/// component's label.
fn branch_tool_label(store: &Store, tool: &str) -> String {
    match resolve_branch_tool(Some(tool), &store.library().components) {
        ResolvedTool::Local(c) => c.display_label().to_string(),
        ResolvedTool::StaleLocal(key) => key.unwrap_or_else(|| tool.to_string()),
        _ => component_label(tool).to_string(),
    }
}

/// One button per library component; returns the clicked component's tool id.
fn library_buttons(ui: &mut Ui, store: &Store) -> Option<String> {
    let mut picked = None;
    for c in &store.library().components {
        let r = ui
            .button(c.display_label())
            .on_hover_text(format!("{} — {}", c.key, c.path));
        if r.clicked() {
            picked = Some(local_component_tool_id(&c.key));
        }
    }
    picked
}

/// Members of a group a connection could land on.
pub fn group_members(store: &Store, gid: &str) -> Vec<String> {
    store
        .config()
        .nodes
        .iter()
        .filter(|n| n.group.as_deref() == Some(gid))
        .map(|n| n.id.clone())
        .chain(
            store
                .config()
                .solid_nodes
                .iter()
                .flatten()
                .filter(|n| n.group.as_deref() == Some(gid))
                .map(|n| n.id.clone()),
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
                (ArmedTool::Branch(_), None) => can_start_fluid_branch(cfg, &n.id),
                (ArmedTool::Branch(_), Some(src)) => {
                    n.id != src && fluid_branch_endpoint_error(cfg, src, &n.id).is_none()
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

fn create(store: &mut Store, st: &mut CanvasState, from: &str, to: &str, tool: &ArmedTool) {
    let result = match tool {
        ArmedTool::Branch(component) => store.connect_branch_with_tool(from, to, component),
        ArmedTool::Conductor(kind) => store.connect_conductor(from, to, *kind),
    };
    if let Err(e) = result {
        st.connect_error = Some(e);
    }
}

/// Click-click creation with an armed tool.
pub fn armed_click(store: &mut Store, st: &mut CanvasState, _scene: &Scene, id: &str) {
    let Some(tool) = armed(store) else { return };
    let pending = match &tool {
        ArmedTool::Branch(_) => store.view.pending_source_node_id.clone(),
        ArmedTool::Conductor(_) => store.view.pending_conductor_source_id.clone(),
    };
    let set_pending = |store: &mut Store, v: Option<String>| match &tool {
        ArmedTool::Branch(_) => store.set_pending_source_node_id(v),
        ArmedTool::Conductor(_) => store.set_pending_conductor_source_id(v),
    };
    match pending {
        None => {
            let cfg = store.config();
            let ok = match &tool {
                ArmedTool::Branch(_) => can_start_fluid_branch(cfg, id),
                ArmedTool::Conductor(k) => can_start_conductor(cfg, *k, id),
            };
            if ok {
                set_pending(store, Some(id.to_string()));
            } else {
                st.connect_error = Some(match &tool {
                    ArmedTool::Branch(_) => {
                        "Fluid branches can connect only fluid nodes".to_string()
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
    let pending = match &tool {
        ArmedTool::Branch(_) => store.view.pending_source_node_id.clone(),
        ArmedTool::Conductor(_) => store.view.pending_conductor_source_id.clone(),
    };
    let Some(src) = pending else { return };
    let cfg = store.config();
    let qualifying: Vec<String> = members
        .iter()
        .filter(|m| match &tool {
            ArmedTool::Branch(_) => fluid_branch_endpoint_error(cfg, &src, m).is_none(),
            ArmedTool::Conductor(k) => conductor_endpoint_error(cfg, *k, &src, m).is_none(),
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
                ArmedTool::Branch(_) => store.set_pending_source_node_id(None),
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

/// A handle drag was released over `target`.
pub fn connect_dropped(
    store: &mut Store,
    st: &mut CanvasState,
    _scene: &Scene,
    from: &str,
    target: Option<super::paint::Hit>,
    at: Pos2,
) {
    use super::paint::Hit;
    let Some(target) = target else { return };
    let to = match target {
        Hit::Node(id) | Hit::Ghost(id) => id,
        Hit::Group(gid) => {
            let members = group_members(store, &gid);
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
                    return;
                }
                [only] => only.clone(),
                _ => {
                    st.chooser = Some(ChooserState {
                        pos: at,
                        kind: ChooserKind::Members {
                            from: from.to_string(),
                            members: qualifying,
                            tool: None,
                        },
                    });
                    return;
                }
            }
        }
        _ => return,
    };
    if to == from {
        return;
    }
    if let Some(tool) = armed(store) {
        create(store, st, from, &to, &tool);
        return;
    }
    open_connect_chooser(store, st, from, &to, at);
}

fn open_connect_chooser(store: &Store, st: &mut CanvasState, from: &str, to: &str, at: Pos2) {
    let cfg = store.config();
    let fluid_ok = fluid_branch_endpoint_error(cfg, from, to).is_none();
    let ties = compatible_conductor_kinds(cfg, from, to);
    if !fluid_ok && ties.is_empty() {
        // Surface the most specific rule that was broken.
        let err =
            fluid_branch_endpoint_error(cfg, from, to).unwrap_or("These nodes cannot be connected");
        st.connect_error = Some(err.to_string());
        return;
    }
    st.chooser = Some(ChooserState {
        pos: at,
        kind: ChooserKind::Connect {
            from: from.to_string(),
            to: to.to_string(),
        },
    });
}

fn chooser_popup(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    requests: &mut Vec<CanvasRequest>,
) {
    let Some(chooser) = st.chooser.clone() else {
        return;
    };
    let mut close = false;
    Area::new(Id::new("canvas-chooser"))
        .order(Order::Foreground)
        .fixed_pos(chooser.pos)
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_min_width(210.0);
                match &chooser.kind {
                    ChooserKind::Connect { from, to } => {
                        ui.label(RichText::new("Connect with").strong());
                        let cfg = store.config().clone();
                        if fluid_branch_endpoint_error(&cfg, from, to).is_none() {
                            for cat in [
                                ComponentCategory::Common,
                                ComponentCategory::Advanced,
                                ComponentCategory::Custom,
                            ] {
                                ui.label(
                                    RichText::new(format!("{} flow", cat.label()).to_lowercase())
                                        .size(10.0)
                                        .color(theme::TEXT_3),
                                );
                                for def in BRANCH_COMPONENTS
                                    .iter()
                                    .filter(|d| d.category == cat && d.id != "userComponent")
                                {
                                    if ui.button(def.label).clicked() {
                                        create(
                                            store,
                                            st,
                                            from,
                                            to,
                                            &ArmedTool::Branch(def.id.to_string()),
                                        );
                                        close = true;
                                    }
                                }
                                if cat == ComponentCategory::Custom
                                    && let Some(tool) = library_buttons(ui, store)
                                {
                                    create(store, st, from, to, &ArmedTool::Branch(tool));
                                    close = true;
                                }
                            }
                            ui.horizontal(|ui| {
                                if icon_text_button(ui, Icon::Add, "Create custom component")
                                    .clicked()
                                {
                                    requests.push(CanvasRequest::NewComponent(Some((
                                        from.clone(),
                                        to.clone(),
                                    ))));
                                    close = true;
                                }
                                if ui
                                    .add(egui::Button::new(Icon::Refresh.glyph()))
                                    .on_hover_text("Refresh local components")
                                    .clicked()
                                {
                                    requests.push(CanvasRequest::RefreshLibrary);
                                }
                            });
                        }
                        let ties = compatible_conductor_kinds(&cfg, from, to);
                        if !ties.is_empty() {
                            ui.label(
                                RichText::new("thermal ties")
                                    .size(10.0)
                                    .color(theme::TEXT_3),
                            );
                            for kind in ties {
                                if ui.button(conductor_label(kind.as_str())).clicked() {
                                    create(store, st, from, to, &ArmedTool::Conductor(kind));
                                    close = true;
                                }
                            }
                        }
                    }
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
                                    None => open_connect_chooser(store, st, from, m, chooser.pos),
                                }
                                if tool.is_some() {
                                    store.set_pending_source_node_id(None);
                                    store.set_pending_conductor_source_id(None);
                                }
                                if tool.is_some() || st.chooser.is_none() {
                                    close = true;
                                }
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
        // A member pick may have opened the connect chooser: only clear the one
        // we just handled.
        if matches!(chooser.kind, ChooserKind::Connect { .. })
            || st
                .chooser
                .as_ref()
                .is_some_and(|c| matches!(c.kind, ChooserKind::Members { .. }))
        {
            st.chooser = None;
        }
    }
}

fn rail_button(ui: &mut Ui, icon: Icon, text: &str, selected: bool, tip: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(icon.with(text)).size(11.5))
        .selected(selected)
        .min_size(vec2(RAIL_BUTTON_WIDTH, 24.0));
    let r = ui.add(b);
    relabel(&r, WidgetType::Button, text, Some(selected));
    r.on_hover_text(tip)
}

const RAIL_BUTTON_WIDTH: f32 = 112.0;

fn rail(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    Area::new(Id::new(("canvas-rail", group_tab)))
        .order(Order::Foreground)
        .fixed_pos(rect.min + vec2(8.0, 8.0))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(6.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
                ui.label(RichText::new("CANVAS TOOLS").size(9.5).color(theme::TEXT_3));
                if rail_button(
                    ui,
                    Icon::Pan,
                    "Pan",
                    st.tool == CanvasTool::Pan,
                    "Drag to move the canvas",
                )
                .clicked()
                {
                    st.tool = CanvasTool::Pan;
                }
                if rail_button(
                    ui,
                    Icon::BoxZoom,
                    "Select",
                    st.tool == CanvasTool::Select,
                    "Drag a marquee to multi-select",
                )
                .clicked()
                {
                    st.tool = CanvasTool::Select;
                }
                let inspectable =
                    crate::state::selection_inspect::has_inspectable_result(store.results().result.as_deref());
                if !inspectable {
                    st.inspect = false;
                }
                ui.add_enabled_ui(inspectable, |ui| {
                    if rail_button(
                        ui,
                        Icon::Search,
                        "Inspect",
                        st.inspect,
                        "Read every result property of the selection",
                    )
                    .clicked()
                    {
                        st.inspect = !st.inspect;
                    }
                })
                .response
                .on_disabled_hover_text("Needs a converged run");
                let physical = store.view.canvas_view == CanvasView::Physical;
                if rail_button(
                    ui,
                    Icon::Cube,
                    if physical { "Schematic view" } else { "3D view" },
                    physical,
                    "Project the same model onto its physical positions (metres), or back to the schematic",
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
                if rail_button(
                    ui,
                    if labels { Icon::EyeOff } else { Icon::Eye },
                    if labels { "Hide labels" } else { "Show labels" },
                    false,
                    "Names and readouts on the canvas (a pure P&ID when off)",
                )
                .clicked()
                {
                    store.set_show_labels(!labels);
                }
                // A check list: toggling a box keeps it open; a click outside
                // or Escape closes it (§2.1).
                let keep_open = egui::containers::menu::MenuConfig::new()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                egui::containers::menu::MenuButton::new(
                    RichText::new(Icon::Sliders.with("View")).size(11.5),
                )
                .config(keep_open)
                .ui(ui, |ui| {
                    let mut v = store.prefs.canvas_visibility;
                    ui.label(RichText::new("Elements").small().color(theme::TEXT_3));
                    ui.checkbox(&mut v.fluid_nodes, "Fluid nodes");
                    ui.checkbox(&mut v.thermal_nodes, "Thermal nodes");
                    ui.label(RichText::new("Connections").small().color(theme::TEXT_3));
                    ui.checkbox(&mut v.fluid_branches, "Fluid branches");
                    ui.checkbox(&mut v.conduction, "Conduction ties");
                    ui.checkbox(&mut v.convection, "Convection ties");
                    ui.checkbox(&mut v.radiation, "Radiation ties");
                    if !v.all_shown() && icon_text_button(ui, Icon::Refresh, "Reset").clicked() {
                        v = Default::default();
                    }
                    if v != store.prefs.canvas_visibility {
                        store.set_canvas_visibility(v);
                    }
                });
                ui.menu_button(
                    RichText::new(match armed(store) {
                        Some(ArmedTool::Branch(c)) => {
                            Icon::Link.with(&format!("Connect: {}", branch_tool_label(store, &c)))
                        }
                        Some(ArmedTool::Conductor(k)) => {
                            Icon::Link.with(&format!("Connect: {}", conductor_label(k.as_str())))
                        }
                        None => Icon::Link.with("Connect"),
                    })
                    .size(11.5),
                    |ui| {
                        ui.label(
                            RichText::new("Arm a component, then click source and target nodes")
                                .small()
                                .color(theme::TEXT_3),
                        );
                        if ui.button("None (drag handles)").clicked() {
                            store.set_branch_tool(None);
                            store.set_conductor_tool(None);
                            ui.close();
                        }
                        for cat in [
                            ComponentCategory::Common,
                            ComponentCategory::Advanced,
                            ComponentCategory::Custom,
                        ] {
                            ui.label(RichText::new(cat.label()).small().color(theme::TEXT_3));
                            for def in BRANCH_COMPONENTS
                                .iter()
                                .filter(|d| d.category == cat && d.id != "userComponent")
                            {
                                if ui.button(def.label).clicked() {
                                    store.set_conductor_tool(None);
                                    store.set_branch_tool(Some(def.id.to_string()));
                                    ui.close();
                                }
                            }
                            if cat == ComponentCategory::Custom {
                                if let Some(tool) = library_buttons(ui, store) {
                                    store.set_conductor_tool(None);
                                    store.set_branch_tool(Some(tool));
                                    ui.close();
                                }
                                ui.horizontal(|ui| {
                                    if icon_text_button(ui, Icon::Add, "New component…").clicked() {
                                        requests.push(CanvasRequest::NewComponent(None));
                                        ui.close();
                                    }
                                    if icon_text_button(ui, Icon::Package, "Library…").clicked() {
                                        requests.push(CanvasRequest::LibraryWindow);
                                        ui.close();
                                    }
                                });
                            }
                        }
                        ui.label(RichText::new("Thermal ties").small().color(theme::TEXT_3));
                        for c in CONDUCTORS {
                            if ui.button(c.label).clicked() {
                                store.set_branch_tool(None);
                                store.set_conductor_tool(Some(c.id.to_string()));
                                ui.close();
                            }
                        }
                    },
                );
                ui.add_space(2.0);
                ui.label(RichText::new("FLUID NODES").size(9.5).color(theme::TEXT_3));
                place_button(
                    ui,
                    store,
                    st,
                    group_tab,
                    PlaceKind::Internal,
                    "Internal node",
                );
                place_button(
                    ui,
                    store,
                    st,
                    group_tab,
                    PlaceKind::Boundary,
                    "Boundary node",
                );
                ui.label(
                    RichText::new("THERMAL NODES")
                        .size(9.5)
                        .color(theme::TEXT_3),
                );
                place_button(ui, store, st, group_tab, PlaceKind::Solid, "Solid node");
                place_button(ui, store, st, group_tab, PlaceKind::Ambient, "Ambient node");
                ui.label(RichText::new("ANNOTATIONS").size(9.5).color(theme::TEXT_3));
                place_button(ui, store, st, group_tab, PlaceKind::Note, "Text note");
                ui.label(RichText::new("MODEL VIEWS").size(9.5).color(theme::TEXT_3));
                if rail_button(ui, Icon::Text, "Text view", false, "The .fn source of the model").clicked() {
                    requests.push(CanvasRequest::TextView);
                }
                if rail_button(ui, Icon::Table, "Table view", false, "Every element in sortable tables")
                    .clicked()
                {
                    requests.push(CanvasRequest::TableView);
                }
            });
        });
}

fn place_button(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    kind: PlaceKind,
    tip: &str,
) {
    let r = ui
        .add(
            egui::Button::new(
                RichText::new(Icon::Add.with(&kind.label().replace(" node", ""))).size(11.5),
            )
            .min_size(vec2(RAIL_BUTTON_WIDTH, 24.0))
            .sense(Sense::click_and_drag()),
        )
        .on_hover_text(format!(
            "{tip}: click to place at the centre, or drag onto the canvas"
        ));
    if r.drag_started() {
        st.placing = Some(kind);
    }
    if r.clicked() {
        let (x, y) = super::drop_position(st, group_tab);
        place(store, kind, Placement::Free(x, y), group_tab);
    }
}

fn place(store: &mut Store, kind: PlaceKind, at: Placement, group_tab: Option<&str>) {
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
    }
}

/// Drop an element dragged in from the rail.
pub fn finish_placing(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
) {
    let Some(kind) = st.placing else { return };
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let down = ui.input(|i| i.pointer.primary_down());
    if let Some(p) = pointer {
        ui.painter()
            .circle_stroke(p, 12.0, theme::stroke(1.5, theme::SELECT));
        ui.painter().text(
            p + vec2(16.0, 0.0),
            Align2::LEFT_CENTER,
            kind.label(),
            egui::FontId::proportional(11.0),
            theme::TEXT_1,
        );
    }
    if !down {
        st.placing = None;
        if let Some(p) = pointer.filter(|p| rect.contains(*p) && p.x > rect.min.x + 110.0) {
            let w = st.view_for(group_tab).to_world(rect.min, p);
            place(
                store,
                kind,
                Placement::Pointer(w.x as f64, w.y as f64),
                group_tab,
            );
        }
    }
}

fn selection_menu(
    ui: &mut Ui,
    store: &mut Store,
    st: &CanvasState,
    group_tab: Option<&str>,
    rect: Rect,
    requests: &mut Vec<CanvasRequest>,
) {
    if store.selection().is_none() && store.canvas_selection().is_empty() {
        return;
    }
    let cfg = store.config().clone();
    let repeat = analyze_repeat_selection(&cfg, store.selection(), store.canvas_selection());
    let split = analyze_split_selection(&cfg, store.selection(), store.canvas_selection());
    let eligible = store.eligible_subnetwork_members();
    let _ = st;
    Area::new(Id::new(("selection-menu", group_tab)))
        .order(Order::Foreground)
        .fixed_pos(pos2c(rect))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(4.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icon_text_button(ui, Icon::Duplicate, "Duplicate")
                        .on_hover_text("Ctrl/Cmd+D")
                        .clicked()
                    {
                        store.duplicate_selection();
                    }
                    if group_tab.is_none() {
                        let r = ui
                            .add_enabled_ui(repeat.can_repeat, |ui| {
                                icon_text_button(ui, Icon::Stack, "Repeat…")
                            })
                            .inner;
                        if repeat.can_repeat {
                            if r.clicked() {
                                requests.push(CanvasRequest::Repeat);
                            }
                        } else {
                            r.on_disabled_hover_text(repeat.reason.clone().unwrap_or_default());
                        }
                    }
                    if let Some(branch) = &split.branch_id
                        && icon_text_button(ui, Icon::Pipe, "Split…").clicked()
                    {
                        requests.push(CanvasRequest::Split(branch.clone()));
                    }
                    if group_tab.is_none() {
                        let r = ui
                            .add_enabled_ui(eligible.len() >= 2, |ui| {
                                icon_text_button(ui, Icon::Tree, "Create subnetwork")
                            })
                            .inner;
                        if eligible.len() >= 2 {
                            if r.clicked() {
                                store.create_subnetwork();
                            }
                        } else {
                            r.on_disabled_hover_text("Select at least two ungrouped nodes");
                        }
                    }
                    if icon_text_button_with(ui, Icon::Delete, "Delete", None, Some(theme::DANGER))
                        .on_hover_text("Delete / Backspace")
                        .clicked()
                    {
                        store.delete_selection();
                    }
                });
            });
        });
}

fn pos2c(rect: Rect) -> Pos2 {
    Pos2::new(rect.center().x - 200.0, rect.min.y + 8.0)
}

fn banners(ui: &mut Ui, store: &mut Store, st: &mut CanvasState, rect: Rect) {
    let pos = Pos2::new(rect.center().x, rect.max.y - 18.0);
    if let Some(err) = st.connect_error.clone() {
        Area::new(Id::new("connect-error"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style())
                    .fill(theme::with_alpha(theme::DANGER, 60))
                    .show(ui, |ui| {
                        ui.label(RichText::new(err).color(theme::TEXT_1));
                    });
            });
    } else if let Some(tool) = armed(store) {
        let name = match &tool {
            ArmedTool::Branch(c) => branch_tool_label(store, c),
            ArmedTool::Conductor(k) => conductor_label(k.as_str()).to_string(),
        };
        let pending = store.view.pending_source_node_id.is_some()
            || store.view.pending_conductor_source_id.is_some();
        Area::new(Id::new("connect-hint"))
            .order(Order::Foreground)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(pos)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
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
    }
    if !store.notice().is_empty() {
        let notice = store.notice().to_string();
        Area::new(Id::new("canvas-notice"))
            .order(Order::Foreground)
            .anchor(Align2::LEFT_BOTTOM, vec2(8.0, -8.0))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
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
    Area::new(Id::new(("global-map", group_tab)))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(rect.max - vec2(8.0, 8.0))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).inner_margin(4.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("GLOBAL MAP").size(9.5).color(theme::TEXT_3));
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
    rail(ui, store, st, group_tab, rect, requests);
    selection_menu(ui, store, st, group_tab, rect, requests);
    chooser_popup(ui, store, st, requests);
    if store.view.canvas_view == CanvasView::Physical
        && let Some(preset) = super::physical::controls(ui, rect, store.view.camera3d)
    {
        store.set_camera3d(preset.camera());
        st.refit = true;
    }
    banners(ui, store, st, rect);
    minimap(ui, store, st, scene, group_tab, rect);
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
    let buf_id = Id::new(("note-buf", &id));
    let mut text: String = ui
        .data_mut(|d| d.get_temp(buf_id))
        .unwrap_or_else(|| note.text.clone());
    let mut finish: Option<bool> = None;
    Area::new(Id::new(("note-editor", &id)))
        .order(Order::Foreground)
        .fixed_pos(r.min)
        .show(ui.ctx(), |ui| {
            Frame::new()
                .fill(theme::NOTE_PAPER)
                .stroke(theme::stroke(2.0, theme::SELECT))
                .inner_margin(6.0)
                .show(ui, |ui| {
                    let te = egui::TextEdit::multiline(&mut text)
                        .id(Id::new(("note-text", &id)))
                        .desired_width((r.width() - 14.0).max(80.0))
                        .desired_rows(3)
                        .hint_text("Write a note…");
                    let resp = ui.add(te);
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
                    ui.label(
                        RichText::new("Ctrl/Cmd+Enter commits · Esc discards")
                            .size(9.5)
                            .color(theme::TEXT_3),
                    );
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

#[allow(dead_code)]
fn unused(_: &SceneNode, _: Color32, _: EntityKind) {}
