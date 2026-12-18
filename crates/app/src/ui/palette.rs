//! Command palette overlay (Ctrl/Cmd+K): a flat, filterable list.

use egui::{Align2, Id, Key};

use crate::state::cli_tool::CliToolAction;
use crate::state::palette::{Command, CommandAction, build_commands, filter_commands};
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::state::workspace::AppTab;
use crate::ui::components::{self as c, ListRow};
use crate::ui::icons::Icon;
use crate::ui::theme;
use crate::ui::tokens::{color, font, size, space};

/// The palette's width (the spec: centred, 560 px).
const PALETTE_WIDTH: f32 = 560.0;

#[derive(Default)]
pub struct PaletteState {
    pub query: String,
    pub active: usize,
    opened: bool,
}

/// What the palette asks the shell to do beyond store-level actions.
pub enum PaletteOutcome {
    None,
    OpenSpecimen,
    Run,
    CancelRun,
    /// Focus the Parts panel's search.
    SearchParts,
    /// Fit the canvas to the model.
    FitView,
    /// Install or remove the `openflume` command.
    CliTool(CliToolAction),
}

pub fn show(
    ctx: &egui::Context,
    store: &mut Store,
    st: &mut PaletteState,
    running: bool,
) -> PaletteOutcome {
    if !store.view.show_command_palette {
        st.opened = false;
        return PaletteOutcome::None;
    }
    if !st.opened {
        st.opened = true;
        st.query.clear();
        st.active = 0;
    }
    let commands: Vec<Command> = build_commands(store.config(), running);
    let filtered: Vec<Command> = filter_commands(&commands, &st.query)
        .into_iter()
        .cloned()
        .collect();
    st.active = st.active.min(filtered.len().saturating_sub(1));

    let (down, up, enter, escape) = ctx.input(|i| {
        (
            i.key_pressed(Key::ArrowDown),
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::Enter),
            i.key_pressed(Key::Escape),
        )
    });
    if down && !filtered.is_empty() {
        st.active = (st.active + 1) % filtered.len();
    }
    if up && !filtered.is_empty() {
        st.active = (st.active + filtered.len() - 1) % filtered.len();
    }
    let mut run: Option<Command> = None;
    // Closes on Escape and when the window loses focus (Escape is also consumed
    // before the canvas sees it, in the shell).
    let blurred = ctx.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::WindowFocused(false)))
    });
    let mut close = escape || blurred;
    // A modal: its backdrop swallows the click that dismisses it, so a click
    // outside closes the palette and never reaches the widget underneath.
    let modal =
        super::surface::modal_dialog(ctx, Id::unique("command-palette"), space::m(space::S03))
            .area(
                egui::Modal::default_area(Id::unique("command-palette"))
                    .anchor(Align2::CENTER_TOP, [0.0, space::S09 + space::S07]),
            )
            .show(ctx, |ui| {
                ui.set_width(PALETTE_WIDTH.min(ctx.content_rect().width() - 2.0 * space::S05));
                let resp = c::Field::bare()
                    .id(Id::unique("palette-input"))
                    .placeholder(&Icon::Search.with("Type a command or an element id…"))
                    .show(ui, &mut st.query);
                resp.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Search commands")
                });
                resp.request_focus();
                if resp.changed() {
                    st.active = 0;
                }
                ui.add_space(space::S02);
                egui::ScrollArea::vertical()
                    .max_height(size::MENU_MAX_HEIGHT)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        if filtered.is_empty() {
                            c::list_hint(ui, 0, "No matching commands.");
                        }
                        for (i, cmd) in filtered.iter().enumerate() {
                            let r = ListRow {
                                selected: i == st.active,
                                ..ListRow::new(&cmd.label)
                            }
                            .show(ui, Id::unique(("palette-row", i)), |ui| {
                                if let Some(h) = &cmd.hint {
                                    ui.label(theme::text(&font::LABEL, h, color::TEXT_HELPER));
                                }
                            })
                            .response;
                            if r.clicked() {
                                run = Some(cmd.clone());
                            }
                            if i == st.active && (down || up) {
                                r.scroll_to_me(None);
                            }
                        }
                    });
            });
    if modal.backdrop_response.clicked() {
        close = true;
    }
    if enter && run.is_none() {
        run = filtered.get(st.active).cloned();
    }
    let mut outcome = PaletteOutcome::None;
    if let Some(cmd) = run {
        close = true;
        outcome = apply(store, &cmd.action);
    }
    if close {
        store.set_show_command_palette(false);
    }
    outcome
}

fn apply(store: &mut Store, action: &CommandAction) -> PaletteOutcome {
    match action {
        CommandAction::Run => return PaletteOutcome::Run,
        CommandAction::CancelRun => return PaletteOutcome::CancelRun,
        CommandAction::PlaceFluidNode(kind) => {
            store.set_active_tab(AppTab::Editor);
            let (x, y) = store.free_drop_position(300.0, 200.0, &[]);
            let id =
                store.place_fluid_node(*kind, crate::state::store::Placement::Free(x, y), None);
            store.set_selection(Selection::Node(id));
        }
        CommandAction::PlaceSolidNode(kind) => {
            store.set_active_tab(AppTab::Editor);
            let (x, y) = store.free_drop_position(300.0, 200.0, &[]);
            let id =
                store.place_solid_node(*kind, crate::state::store::Placement::Free(x, y), None);
            store.set_selection(Selection::SolidNode(id));
        }
        CommandAction::PlaceNote => {
            store.set_active_tab(AppTab::Editor);
            let (x, y) = store.free_drop_position(300.0, 200.0, &[]);
            store.place_note((x, y), None);
        }
        CommandAction::ArmBranch(tool) => {
            store.set_active_tab(AppTab::Editor);
            store.set_conductor_tool(None);
            store.set_branch_tool(Some(tool.clone()));
        }
        CommandAction::SearchParts => {
            store.set_active_tab(AppTab::Editor);
            return PaletteOutcome::SearchParts;
        }
        CommandAction::FitView => {
            store.set_active_tab(AppTab::Editor);
            return PaletteOutcome::FitView;
        }
        CommandAction::ToggleGrid => {
            store.set_active_tab(AppTab::Editor);
            store.set_show_grid(!store.prefs.show_grid);
        }
        CommandAction::OpenSetup => store.set_active_tab(AppTab::Config),
        CommandAction::GoTab(tab) => store.set_active_tab(*tab),
        CommandAction::Jump(sel) => store.jump_to(sel.clone()),
        CommandAction::OpenSpecimen => return PaletteOutcome::OpenSpecimen,
        CommandAction::CliTool(action) => return PaletteOutcome::CliTool(*action),
    }
    PaletteOutcome::None
}
