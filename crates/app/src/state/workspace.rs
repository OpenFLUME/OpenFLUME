//! Workspace tabs, Setup sections and which views get contextual canvas chrome
//! (ports of `workspaceLayout.ts`, `settingsTabs.ts` and the tab types of
//! `store.ts`).

/// Workspace views, in tab-strip order.  `Config` is the Setup tab: a centre
/// view like the others, not a modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppTab {
    #[default]
    Editor,
    Config,
    Sweep,
    Results,
}

impl AppTab {
    pub fn label(self) -> &'static str {
        match self {
            AppTab::Editor => "Model",
            AppTab::Config => "Setup",
            AppTab::Sweep => "Sweep",
            AppTab::Results => "Results",
        }
    }
}

/// True iff the workspace tab hosts an editable canvas (the main Model tab and
/// every subnetwork tab, which keeps `Editor` active and distinguishes the
/// canvas by the active group tab).
pub fn show_canvas_sidebars(tab: AppTab) -> bool {
    tab == AppTab::Editor
}

/// Horizontal sections of the Setup workspace tab.  `Solver` is the landing
/// section, so opening the tab always shows the basics first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SettingsTab {
    #[default]
    Solver,
    Physics,
    Fluids,
    Species,
    Units,
    Extensibility,
}

pub struct SettingsTabInfo {
    pub id: SettingsTab,
    pub label: &'static str,
    pub title: &'static str,
}

pub const SETTINGS_TABS: [SettingsTabInfo; 6] = [
    SettingsTabInfo {
        id: SettingsTab::Solver,
        label: "Solver",
        title: "Mode, convergence, time stepping",
    },
    SettingsTabInfo {
        id: SettingsTab::Physics,
        label: "Physics",
        title: "Compressible formulation and closure calibration",
    },
    SettingsTabInfo {
        id: SettingsTab::Fluids,
        label: "Fluids",
        title: "Default fluid and named continua",
    },
    SettingsTabInfo {
        id: SettingsTab::Species,
        label: "Species",
        title: "Multi-species transport and reactions",
    },
    SettingsTabInfo {
        id: SettingsTab::Units,
        label: "Units",
        title: "Display units and presets",
    },
    SettingsTabInfo {
        id: SettingsTab::Extensibility,
        label: "Extensibility",
        title: "Registers, logic rules, and controllers",
    },
];
