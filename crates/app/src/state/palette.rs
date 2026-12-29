//! Command-palette command list and filtering.  The palette itself (overlay,
//! keyboard navigation) is presentation; the commands and the match rule live
//! here.

use openflume_core::schema::{NetworkConfig, NodeKind, SolidKind};

use super::cli_tool::CliToolAction;
use super::selection::Selection;
use super::workspace::AppTab;

/// What a command does.  The UI maps these onto store actions; keeping them as
/// data makes the list testable and lets other surfaces (shortcuts, menus)
/// share them.
#[derive(Debug, Clone, PartialEq)]
pub enum CommandAction {
    Run,
    CancelRun,
    PlaceFluidNode(NodeKind),
    PlaceSolidNode(SolidKind),
    PlaceNote,
    /// Arm a branch component for the next connection (P, V, O).
    ArmBranch(String),
    /// Focus the Parts panel's search (`/`).
    SearchParts,
    /// Fit the canvas to the model (F).
    FitView,
    /// Show or hide the canvas grid (G).
    ToggleGrid,
    OpenSetup,
    GoTab(AppTab),
    Jump(Selection),
    /// Open the design-system specimen (a developer page, hidden until typed).
    OpenSpecimen,
    /// Install or remove the `openflume` command (`state::cli_tool`).
    CliTool(CliToolAction),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub id: String,
    pub label: String,
    pub hint: Option<String>,
    pub keywords: String,
    pub action: CommandAction,
    /// Listed only when the query matches it, never in the unfiltered list.
    pub hidden: bool,
}

fn cmd(id: &str, label: &str, hint: &str, keywords: &str, action: CommandAction) -> Command {
    Command {
        id: id.into(),
        label: label.into(),
        hint: Some(hint.into()),
        keywords: keywords.into(),
        action,
        hidden: false,
    }
}

/// Built on open: static actions, then one "Go to …" entry per element.
pub fn build_commands(config: &NetworkConfig, running: bool) -> Vec<Command> {
    let mut commands = vec![
        if running {
            cmd(
                "cancel-run",
                "Cancel run",
                "solver",
                "",
                CommandAction::CancelRun,
            )
        } else {
            cmd(
                "run",
                "Run simulation",
                "solver",
                "solve start",
                CommandAction::Run,
            )
        },
        cmd(
            "place-internal",
            "Place internal node",
            "model · N",
            "add fluid node",
            CommandAction::PlaceFluidNode(NodeKind::Internal),
        ),
        cmd(
            "place-boundary",
            "Place boundary node",
            "model · B",
            "add fluid node",
            CommandAction::PlaceFluidNode(NodeKind::Boundary),
        ),
        cmd(
            "place-solid",
            "Place solid node",
            "model · S",
            "add thermal node",
            CommandAction::PlaceSolidNode(SolidKind::Solid),
        ),
        cmd(
            "place-ambient",
            "Place ambient node",
            "model · A",
            "add thermal node",
            CommandAction::PlaceSolidNode(SolidKind::Ambient),
        ),
        cmd(
            "place-note",
            "Place text note",
            "model · T",
            "add annotation comment",
            CommandAction::PlaceNote,
        ),
        cmd(
            "search-parts",
            "Add part… (search the Parts panel)",
            "model · /",
            "insert component library",
            CommandAction::SearchParts,
        ),
        cmd(
            "arm-pipe",
            "Connect with a pipe (click two nodes)",
            "model · P",
            "arm tool branch",
            CommandAction::ArmBranch("pipe".into()),
        ),
        cmd(
            "arm-valve",
            "Connect with a valve (click two nodes)",
            "model · V",
            "arm tool branch",
            CommandAction::ArmBranch("valve".into()),
        ),
        cmd(
            "arm-orifice",
            "Connect with an orifice (click two nodes)",
            "model · O",
            "arm tool branch restrictor",
            CommandAction::ArmBranch("orifice".into()),
        ),
        cmd(
            "fit-view",
            "Fit the canvas to the model",
            "view · F",
            "zoom extents",
            CommandAction::FitView,
        ),
        cmd(
            "toggle-grid",
            "Show / hide the canvas grid",
            "view · G",
            "grid lines background ground plane toggle",
            CommandAction::ToggleGrid,
        ),
        cmd(
            "open-settings",
            "Go to Setup",
            "view",
            "settings configuration solver physics fluids species units",
            CommandAction::OpenSetup,
        ),
        cmd(
            "tab-model",
            "Go to Model canvas",
            "view",
            "",
            CommandAction::GoTab(AppTab::Editor),
        ),
        cmd(
            "tab-results",
            "Go to Results",
            "view",
            "runs analysis plots history",
            CommandAction::GoTab(AppTab::Results),
        ),
        cmd(
            "tab-sweep",
            "Go to Sweep",
            "view",
            "parameter exploration",
            CommandAction::GoTab(AppTab::Sweep),
        ),
        Command {
            hidden: true,
            ..cmd(
                "design-specimen",
                "Design system specimen",
                "developer",
                "tokens colors type components",
                CommandAction::OpenSpecimen,
            )
        },
    ];
    // The desktop app carries the CLI; on Windows and Linux the command
    // answers with where the installer put it.
    if cfg!(not(target_arch = "wasm32")) {
        commands.push(cmd(
            "install-cli",
            "Install command-line tool",
            "app",
            "openflume cli terminal shell path command line",
            CommandAction::CliTool(CliToolAction::Install),
        ));
    }
    if cfg!(target_os = "macos") {
        commands.push(cmd(
            "uninstall-cli",
            "Uninstall command-line tool",
            "app",
            "openflume cli terminal shell path command line remove",
            CommandAction::CliTool(CliToolAction::Uninstall),
        ));
    }
    for n in &config.nodes {
        let label = match n.label.as_deref().filter(|l| !l.is_empty() && *l != n.id) {
            Some(l) => format!("Go to node {} ({l})", n.id),
            None => format!("Go to node {}", n.id),
        };
        let hint = match n.node_type {
            NodeKind::Internal => "internal",
            NodeKind::Boundary => "boundary",
        };
        commands.push(cmd(
            &format!("goto-node-{}", n.id),
            &label,
            hint,
            "select jump",
            CommandAction::Jump(Selection::Node(n.id.clone())),
        ));
    }
    for b in &config.branches {
        commands.push(cmd(
            &format!("goto-branch-{}", b.id),
            &format!("Go to branch {} ({} → {})", b.id, b.from, b.to),
            b.component.type_name(),
            "select jump",
            CommandAction::Jump(Selection::Branch(b.id.clone())),
        ));
    }
    for n in config.solid_nodes.iter().flatten() {
        let hint = match n.solid_type {
            SolidKind::Solid => "solid",
            SolidKind::Ambient => "ambient",
        };
        commands.push(cmd(
            &format!("goto-solid-{}", n.id),
            &format!("Go to solid node {}", n.id),
            hint,
            "select jump thermal",
            CommandAction::Jump(Selection::SolidNode(n.id.clone())),
        ));
    }
    for c in config.conductors.iter().flatten() {
        commands.push(cmd(
            &format!("goto-conductor-{}", c.id),
            &format!("Go to conductor {} ({} ↔ {})", c.id, c.from, c.to),
            c.spec.kind(),
            "select jump thermal",
            CommandAction::Jump(Selection::Conductor(c.id.clone())),
        ));
    }
    for i in config.interfaces.iter().flatten() {
        commands.push(cmd(
            &format!("goto-interface-{}", i.id),
            &format!("Go to interface {} ({} → {})", i.id, i.from, i.to),
            i.kind.as_str(),
            "select jump interface moving boundary",
            CommandAction::Jump(Selection::Interface(i.id.clone())),
        ));
    }
    for s in config.shafts.iter().flatten() {
        let members: Vec<&str> = s.members.iter().map(|m| m.branch.as_str()).collect();
        commands.push(cmd(
            &format!("goto-shaft-{}", s.id),
            &format!("Go to shaft {} ({})", s.id, members.join(", ")),
            "shaft",
            "select jump shaft rotor spool turbopump",
            CommandAction::Jump(Selection::Shaft(s.id.clone())),
        ));
    }
    for t in config.tanks.iter().flatten() {
        commands.push(cmd(
            &format!("goto-tank-{}", t.id),
            &format!("Go to tank {} ({} / {})", t.id, t.liquid, t.ullage),
            t.kind.as_str(),
            "select jump tank two-zone liquid ullage vessel",
            CommandAction::Jump(Selection::Tank(t.id.clone())),
        ));
    }
    commands
}

/// The palette shows at most this many rows.
pub const MAX_PALETTE_ROWS: usize = 30;

/// Case-insensitive substring match over `label + keywords`; an empty query
/// lists the first rows that are not hidden.
pub fn filter_commands<'a>(commands: &'a [Command], query: &str) -> Vec<&'a Command> {
    let q = query.trim().to_lowercase();
    commands
        .iter()
        .filter(|c| {
            if q.is_empty() {
                !c.hidden
            } else {
                format!("{} {}", c.label, c.keywords)
                    .to_lowercase()
                    .contains(&q)
            }
        })
        .take(MAX_PALETTE_ROWS)
        .collect()
}
