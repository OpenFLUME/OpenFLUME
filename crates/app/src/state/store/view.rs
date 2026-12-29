//! Session view state: tabs, armed tools, palette, canvas focus requests, and
//! the setters of persisted preferences.  Session-only (not persisted) except
//! the preferences in [`Prefs`](crate::state::persistence::Prefs).

use openflume_core::schema::{InterfaceKind, NodeId};

use super::Store;
use crate::state::persistence::CanvasVisibility;
use crate::state::projection3d::{Camera3D, DEFAULT_CAMERA, normalize_camera, orbit};
use crate::state::selection::{EntityKind, Selection};
use crate::state::units::{QuantityKind, UnitPreferences, preset_by_name};
use crate::state::workspace::{AppTab, SettingsTab};

/// A tool armed for click-click creation: a branch component type or a
/// conductor kind (persisted `type` / `kind` names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingTool {
    Branch(String),
    Conductor(String),
}

/// Pending canvas pan/zoom-to-element request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasFocusRequest {
    pub kind: EntityKind,
    pub id: String,
    pub nonce: u64,
}

/// Schematic pixels (the P&ID) vs projected physical metres (the 3D view).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasView {
    #[default]
    Schematic,
    Physical,
}

#[derive(Debug, Clone)]
pub struct ViewState {
    pub active_tab: AppTab,
    pub settings_tab: SettingsTab,
    /// Command-palette visibility lives here so any surface can drive it.
    pub show_command_palette: bool,
    /// Armed component type when adding a branch.
    pub branch_tool: Option<String>,
    /// Armed conductor kind when adding a conductor.
    pub conductor_tool: Option<String>,
    /// Armed interface type when adding an interface (its click-click source
    /// is `pending_source_node_id`, as for a branch).
    pub interface_tool: Option<InterfaceKind>,
    /// The shaft tool is armed: a click on a pump, turbine or compressor puts
    /// it on the selected shaft, or on a new one when no shaft is selected.
    pub shaft_tool: bool,
    /// The exchanger waiting for its other stream: a click on a branch makes
    /// it the exchanger's `otherBranch`.
    pub hx_pick: Option<String>,
    /// The tank wall-band field waiting for a click on its solid node or
    /// conductor.
    pub tank_pick: Option<crate::state::tank_ui::BandPick>,
    /// A two-zone tank waiting for its fill limits and interfacial
    /// coefficients (the New two-zone tank dialog).
    pub new_tank: Option<NewTank>,
    /// First click of click-click branch / conductor creation.
    pub pending_source_node_id: Option<String>,
    pub pending_conductor_source_id: Option<String>,
    pub open_group_tabs: Vec<String>,
    pub active_group_tab: Option<String>,
    pub canvas_focus_request: Option<CanvasFocusRequest>,
    /// An inspector field to focus and scroll to, by its parameter path
    /// (`branch 'p1'.lockedRotorK`); the inspector takes it.
    pub field_focus_request: Option<String>,
    /// The 3D view is a projection of the SAME model, not a second model, and
    /// is session-only: toggling it, or orbiting, never dirties the document.
    pub canvas_view: CanvasView,
    pub camera3d: Camera3D,
    /// The plot series' colour slots for the session (presentation only):
    /// an element keeps its categorical colour in every view.
    pub series_slots: crate::state::chart_math::SeriesSlots,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            active_tab: AppTab::default(),
            settings_tab: SettingsTab::default(),
            show_command_palette: false,
            branch_tool: None,
            conductor_tool: None,
            interface_tool: None,
            shaft_tool: false,
            hx_pick: None,
            tank_pick: None,
            new_tank: None,
            pending_source_node_id: None,
            pending_conductor_source_id: None,
            open_group_tabs: Vec::new(),
            active_group_tab: None,
            canvas_focus_request: None,
            field_focus_request: None,
            canvas_view: CanvasView::default(),
            camera3d: DEFAULT_CAMERA,
            series_slots: Default::default(),
        }
    }
}

impl ViewState {
    /// What a new model forgets: group tabs, armed tools, back to the Model tab.
    pub(super) fn reset_for_new_document(&mut self) {
        self.open_group_tabs.clear();
        self.active_group_tab = None;
        self.active_tab = AppTab::Editor;
        self.branch_tool = None;
        self.conductor_tool = None;
        self.interface_tool = None;
        self.shaft_tool = false;
        self.hx_pick = None;
        self.tank_pick = None;
        self.new_tank = None;
        self.pending_source_node_id = None;
        self.pending_conductor_source_id = None;
        self.canvas_focus_request = None;
        self.field_focus_request = None;
        // A camera is only meaningful for the model it was framed against: a
        // steep orbit carried into a freshly loaded model can open the 3D view
        // edge-on.  (Toggling the view, by contrast, keeps the orbit.)
        self.camera3d = DEFAULT_CAMERA;
    }
}

/// A tank placed on the canvas whose required values are being entered.
#[derive(Debug, Clone, PartialEq)]
pub struct NewTank {
    pub at: super::Placement,
    pub group: Option<String>,
    pub draft: crate::state::tank_ui::TankDraft,
    /// Why the last Create did not go through.
    pub error: Option<String>,
}

impl Store {
    /// Open the New two-zone tank dialog for a tank at `at`.
    pub fn request_new_tank(&mut self, at: super::Placement, group: Option<&str>) {
        self.view.new_tank = Some(NewTank {
            at,
            group: group.map(str::to_string),
            draft: Default::default(),
            error: None,
        });
    }

    /// Create the tank the dialog is open for from its draft.  On a field
    /// that is not a number the dialog stays open with the reason.
    pub fn confirm_new_tank(&mut self) -> Option<openflume_core::schema::TankId> {
        let pending = self.view.new_tank.as_mut()?;
        match pending.draft.parse(&self.prefs.units) {
            Ok(entry) => {
                let (at, group) = (pending.at, pending.group.clone());
                self.view.new_tank = None;
                Some(self.place_tank(at, group.as_deref(), entry))
            }
            Err(e) => {
                pending.error = Some(e);
                None
            }
        }
    }

    pub fn set_selection(&mut self, sel: Selection) {
        self.canvas_selection = match &sel {
            Selection::Multi(_) => std::mem::take(&mut self.canvas_selection),
            Selection::Node(id) | Selection::SolidNode(id) => vec![id.clone()],
            _ => Vec::new(),
        };
        self.selection = sel;
    }

    pub fn set_canvas_selection(&mut self, ids: Vec<NodeId>) {
        self.canvas_selection = ids;
    }

    /// Setting the tab also clears the active group tab (Model returns to the
    /// main canvas) and returns Setup to its landing section when it is left.
    pub fn set_active_tab(&mut self, tab: AppTab) {
        self.view.active_tab = tab;
        self.view.active_group_tab = None;
        if tab != AppTab::Config {
            self.view.settings_tab = SettingsTab::Solver;
        }
    }

    pub fn set_settings_tab(&mut self, tab: SettingsTab) {
        self.view.settings_tab = tab;
    }

    pub fn set_canvas_view(&mut self, view: CanvasView) {
        self.view.canvas_view = view;
    }

    /// Yaw is wrapped and pitch clamped on the way in, so callers can pass raw
    /// accumulated drag deltas.
    pub fn set_camera3d(&mut self, camera: Camera3D) {
        self.view.camera3d = normalize_camera(camera);
    }

    /// Orbit by a drag of `(dx, dy)` pixels.
    pub fn orbit_camera(&mut self, dx: f64, dy: f64) {
        self.view.camera3d = orbit(self.view.camera3d, dx, dy);
    }

    pub fn set_show_command_palette(&mut self, show: bool) {
        self.view.show_command_palette = show;
    }

    /// Arm / disarm a branch component tool.  Clears the pending source.
    pub fn set_branch_tool(&mut self, tool: Option<String>) {
        // A library tool whose component is no longer in the library cannot be
        // armed.
        let stale = matches!(
            crate::state::component_library::resolve_branch_tool(
                tool.as_deref(),
                &self.library().components
            ),
            crate::state::component_library::ResolvedTool::StaleLocal(_)
        );
        self.view.branch_tool = if stale { None } else { tool };
        self.view.interface_tool = None;
        self.view.shaft_tool = false;
        self.view.hx_pick = None;
        self.view.tank_pick = None;
        self.view.pending_source_node_id = None;
    }

    pub fn set_conductor_tool(&mut self, tool: Option<String>) {
        self.view.conductor_tool = tool;
        self.view.interface_tool = None;
        self.view.shaft_tool = false;
        self.view.hx_pick = None;
        self.view.tank_pick = None;
        self.view.pending_conductor_source_id = None;
    }

    /// Arm / disarm an interface tool.  Arming disarms the branch and
    /// conductor tools; either of those setters disarms this one.
    pub fn set_interface_tool(&mut self, tool: Option<InterfaceKind>) {
        if tool.is_some() {
            self.set_branch_tool(None);
            self.set_conductor_tool(None);
        }
        self.view.interface_tool = tool;
        self.view.pending_source_node_id = None;
    }

    /// Arm / disarm the shaft tool (disarms the connection tools).
    pub fn set_shaft_tool(&mut self, armed: bool) {
        if armed {
            self.set_branch_tool(None);
            self.set_conductor_tool(None);
            self.set_interface_tool(None);
        }
        self.view.shaft_tool = armed;
    }

    /// Wait for a click on the branch carrying the other stream of exchanger
    /// `hx` (`None` stops waiting).  Disarms the connection and shaft tools.
    pub fn set_hx_pick(&mut self, hx: Option<String>) {
        if hx.is_some() {
            self.set_branch_tool(None);
            self.set_conductor_tool(None);
            self.set_interface_tool(None);
            self.set_shaft_tool(false);
        }
        self.view.hx_pick = hx;
    }

    /// Wait for a click on the solid node or conductor of a tank wall band
    /// (`None` stops waiting).  Disarms the connection and shaft tools and
    /// an exchanger's pick.
    pub fn set_tank_pick(&mut self, pick: Option<crate::state::tank_ui::BandPick>) {
        if pick.is_some() {
            self.set_branch_tool(None);
            self.set_conductor_tool(None);
            self.set_interface_tool(None);
            self.set_shaft_tool(false);
            self.set_hx_pick(None);
        }
        self.view.tank_pick = pick;
    }

    pub fn set_pending_source_node_id(&mut self, id: Option<String>) {
        self.view.pending_source_node_id = id;
    }

    pub fn set_pending_conductor_source_id(&mut self, id: Option<String>) {
        self.view.pending_conductor_source_id = id;
    }

    pub fn open_group_tab(&mut self, group_id: &str) {
        if !self.view.open_group_tabs.iter().any(|t| t == group_id) {
            self.view.open_group_tabs.push(group_id.to_string());
        }
        self.view.active_group_tab = Some(group_id.to_string());
        self.view.active_tab = AppTab::Editor;
    }

    /// Closing the active tab lands on the most recently opened remaining one.
    pub fn close_group_tab(&mut self, group_id: &str) {
        self.view.open_group_tabs.retain(|t| t != group_id);
        if self.view.active_group_tab.as_deref() == Some(group_id) {
            self.view.active_group_tab = self.view.open_group_tabs.last().cloned();
        }
    }

    pub fn set_active_group_tab(&mut self, group_id: Option<String>) {
        self.view.active_group_tab = group_id;
    }

    /// Select an element, switch to the Model tab, clear the group tab and ask
    /// the canvas to focus it (the outline / palette / issue-list "jump").
    pub fn jump_to(&mut self, sel: Selection) {
        let focus = sel.kind().zip(sel.id().map(str::to_string));
        self.set_selection(sel);
        self.view.active_tab = AppTab::Editor;
        self.view.active_group_tab = None;
        if let Some((kind, id)) = focus {
            self.request_canvas_focus(kind, id);
        }
    }

    /// Go to the element a validation message names, focusing the field it
    /// names there.  False when the message names no element.
    pub fn jump_to_issue(&mut self, message: &str) -> bool {
        use crate::state::validation::{match_field_from_error, match_selection_from_error};
        let Some(sel) = match_selection_from_error(message, &self.config) else {
            return false;
        };
        let field = match_field_from_error(message, &self.config, &sel);
        self.jump_to(sel);
        self.view.field_focus_request = field;
        true
    }

    /// Focus the inspector field at parameter path `path`.
    pub fn request_field_focus(&mut self, path: impl Into<String>) {
        self.view.field_focus_request = Some(path.into());
    }

    pub fn request_canvas_focus(&mut self, kind: EntityKind, id: String) {
        let nonce = self
            .view
            .canvas_focus_request
            .as_ref()
            .map_or(0, |r| r.nonce)
            + 1;
        self.view.canvas_focus_request = Some(CanvasFocusRequest { kind, id, nonce });
    }

    pub fn clear_canvas_focus_request(&mut self) {
        self.view.canvas_focus_request = None;
    }

    // ── persisted preferences ────────────────────────────────────────────

    pub fn set_unit_preferences(&mut self, prefs: UnitPreferences) {
        self.prefs.units = prefs;
        self.prefs.save_units(self.storage.as_ref());
    }

    pub fn set_unit_preference(&mut self, kind: QuantityKind, unit_id: &str) {
        self.prefs.units.set(kind, unit_id);
        self.prefs.save_units(self.storage.as_ref());
    }

    /// Unknown preset names are ignored.
    pub fn set_unit_preset(&mut self, preset_name: &str) {
        if let Some(preset) = preset_by_name(preset_name) {
            self.set_unit_preferences(preset);
        }
    }

    pub fn set_sig_figs(&mut self, n: usize) {
        self.prefs.sig_figs = n.clamp(3, 6);
        self.prefs.save_sig_figs(self.storage.as_ref());
    }

    pub fn set_show_labels(&mut self, show: bool) {
        self.prefs.show_labels = show;
        self.prefs.save_show_labels(self.storage.as_ref());
    }

    pub fn set_canvas_visibility(&mut self, visibility: CanvasVisibility) {
        self.prefs.canvas_visibility = visibility;
        self.prefs.save_canvas_visibility(self.storage.as_ref());
    }

    pub fn set_global_map_open(&mut self, open: bool) {
        self.prefs.global_map_open = open;
        self.prefs.save_global_map(self.storage.as_ref());
    }

    pub fn set_show_grid(&mut self, show: bool) {
        self.prefs.show_grid = show;
        self.prefs.save_show_grid(self.storage.as_ref());
    }

    /// Remember the branch type a port drag creates next.
    pub fn set_last_component(&mut self, tool: &str) {
        if self.prefs.last_component.as_deref() == Some(tool) {
            return;
        }
        self.prefs.last_component = Some(tool.to_string());
        self.prefs.save_last_component(self.storage.as_ref());
    }

    /// The branch type a port drag creates: the last one used, a pipe at first.
    pub fn last_component(&self) -> &str {
        self.prefs.last_component.as_deref().unwrap_or("pipe")
    }
}
