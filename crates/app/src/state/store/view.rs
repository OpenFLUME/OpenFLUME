//! Session view state: tabs, armed tools, palette, canvas focus requests, and
//! the setters of persisted preferences.  Session-only (not persisted) except
//! the preferences in [`Prefs`](crate::state::persistence::Prefs).

use super::Store;
use crate::state::persistence::CanvasVisibility;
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

#[derive(Debug, Clone, Default)]
pub struct ViewState {
    pub active_tab: AppTab,
    pub settings_tab: SettingsTab,
    /// Command-palette visibility lives here so any surface can drive it.
    pub show_command_palette: bool,
    /// Armed component type when adding a branch.
    pub branch_tool: Option<String>,
    /// Armed conductor kind when adding a conductor.
    pub conductor_tool: Option<String>,
    /// First click of click-click branch / conductor creation.
    pub pending_source_node_id: Option<String>,
    pub pending_conductor_source_id: Option<String>,
    pub open_group_tabs: Vec<String>,
    pub active_group_tab: Option<String>,
    pub canvas_focus_request: Option<CanvasFocusRequest>,
}

impl ViewState {
    /// What a new model forgets: group tabs, armed tools, back to the Model tab.
    pub(super) fn reset_for_new_document(&mut self) {
        self.open_group_tabs.clear();
        self.active_group_tab = None;
        self.active_tab = AppTab::Editor;
        self.branch_tool = None;
        self.conductor_tool = None;
        self.pending_source_node_id = None;
        self.pending_conductor_source_id = None;
        self.canvas_focus_request = None;
    }
}

impl Store {
    pub fn set_selection(&mut self, sel: Selection) {
        self.canvas_selection = match &sel {
            Selection::Multi(_) => std::mem::take(&mut self.canvas_selection),
            Selection::Node(id) | Selection::SolidNode(id) => vec![id.clone()],
            _ => Vec::new(),
        };
        self.selection = sel;
    }

    pub fn set_canvas_selection(&mut self, ids: Vec<String>) {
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
        self.view.pending_source_node_id = None;
    }

    pub fn set_conductor_tool(&mut self, tool: Option<String>) {
        self.view.conductor_tool = tool;
        self.view.pending_conductor_source_id = None;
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
}
