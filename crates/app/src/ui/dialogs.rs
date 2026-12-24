//! Modal dialogs: confirm, New model, Repeat, Split, New two-zone tank and the
//! issues popover.
//! Escape cancels, Enter accepts (when no text field has focus), and the modal
//! backdrop keeps Tab inside the dialog.

use egui::{Id, Key, RichText, TextEdit, Ui};

use crate::state::cli_tool::CliToolAction;
use crate::state::problem_templates::{ProblemTemplate, problem_templates};
use crate::state::repeat_selection::*;
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::ui::components::ButtonKind;
use crate::ui::icons::{Icon, icon_text_button, icon_text_button_kind};
use crate::ui::theme;
use crate::ui::tokens::space;

/// What a confirmed action does (also what New / Load / Example ask first).
#[derive(Debug, Clone, PartialEq)]
pub enum PendingAction {
    NewBlank,
    NewTemplate(String),
    LoadExample(String),
    OpenFile {
        name: String,
        text: String,
    },
    /// Load a file whose embedded component code the user has just approved:
    /// remember the approvals (SHA-256 hashes), then load.
    TrustAndOpen {
        name: String,
        text: String,
        hashes: Vec<String>,
    },
    /// Discard one recorded run (not undoable; clears the storage mirror too).
    DiscardRun(String),
    /// Discard every recorded run and the displayed result.
    DiscardAllRuns,
}

#[derive(Debug, Clone)]
pub struct Confirm {
    pub title: String,
    pub message: String,
    pub accept: String,
    pub action: PendingAction,
}

/// Show a confirm dialog; `Some(true)` = accepted, `Some(false)` = cancelled.
pub fn confirm(ctx: &egui::Context, c: &Confirm) -> Option<bool> {
    let mut result = None;
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("confirm-dialog"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading(&c.title);
        ui.add_space(space::S03);
        ui.label(&c.message);
        ui.add_space(space::S04);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                result = Some(false);
            }
            if icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, &c.accept).clicked()
                || ui.input(|i| i.key_pressed(Key::Enter))
            {
                result = Some(true);
            }
        });
    });
    if m.should_close() && result.is_none() {
        result = Some(false);
    }
    result
}

/// The New-model dialog state: which starting point is chosen.
#[derive(Default)]
pub struct NewModelState {
    pub choice: Option<String>,
}

pub enum NewModelOutcome {
    Open,
    Cancel,
    Accept(PendingAction),
}

pub fn new_model(ctx: &egui::Context, st: &mut NewModelState) -> NewModelOutcome {
    let mut out = NewModelOutcome::Open;
    let templates: Vec<ProblemTemplate> = problem_templates();
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("new-model-dialog"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("New model");
        ui.label(RichText::new("Starting point").small().color(theme::TEXT_3));
        ui.add_space(space::S02);
        if ui
            .selectable_label(st.choice.is_none(), RichText::new("Blank network").strong())
            .clicked()
        {
            st.choice = None;
        }
        ui.label(
            RichText::new("An empty canvas with default solver settings.")
                .small()
                .color(theme::TEXT_3),
        );
        ui.add_space(space::S02);
        for t in &templates {
            let selected = st.choice.as_deref() == Some(t.id.as_str());
            if ui
                .selectable_label(selected, RichText::new(&t.label).strong())
                .clicked()
            {
                st.choice = Some(t.id.clone());
            }
            ui.label(RichText::new(t.description).small().color(theme::TEXT_3));
            if selected {
                for s in t.seeds {
                    ui.label(
                        RichText::new(format!("   • {s}"))
                            .small()
                            .color(theme::TEXT_2),
                    );
                }
            }
            ui.add_space(space::S01);
        }
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                out = NewModelOutcome::Cancel;
            }
            if icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, "Create").clicked() {
                out = NewModelOutcome::Accept(match &st.choice {
                    None => PendingAction::NewBlank,
                    Some(id) => PendingAction::NewTemplate(id.clone()),
                });
            }
        });
    });
    if m.should_close() {
        out = NewModelOutcome::Cancel;
    }
    out
}

/// Repeat dialog state (the fields stay text while typing).
pub struct RepeatDialogState {
    pub draft: RepeatDraft,
    pub submit_error: Option<String>,
}

impl RepeatDialogState {
    /// Seed from the current selection's derived spacing defaults.
    pub fn open(store: &Store) -> RepeatDialogState {
        let r =
            analyze_repeat_selection(store.config(), store.selection(), store.canvas_selection());
        let d = derive_repeat_defaults(store.config(), &r);
        let f = |v: f64| crate::state::units::format_number(v);
        RepeatDialogState {
            draft: RepeatDraft {
                count: REPEAT_COUNT_MIN.to_string(),
                link_params: true,
                canvas_x: f(d.canvas_offset.0),
                canvas_y: f(d.canvas_offset.1),
                phys_x: f(d.physical_offset.0),
                phys_y: f(d.physical_offset.1),
                phys_z: f(d.physical_offset.2),
            },
            submit_error: None,
        }
    }
}

/// Returns `true` while the dialog should stay open.
pub fn repeat(ctx: &egui::Context, store: &mut Store, st: &mut RepeatDialogState) -> bool {
    let r = analyze_repeat_selection(store.config(), store.selection(), store.canvas_selection());
    let parsed = build_repeat_args(&st.draft);
    let mut keep = true;
    let m = crate::ui::surface::modal_dialog(ctx, Id::unique("repeat-dialog"), crate::ui::tokens::space::m(crate::ui::tokens::space::S05)).show(ctx, |ui| {
        ui.set_width(420.0);
        ui.heading("Repeat as chain");
        ui.label(RichText::new(format!("Chains the selected unit into N total instances in series (original included), {REPEAT_COUNT_MIN}–{REPEAT_COUNT_MAX}. For one plain copy, use Duplicate (Ctrl/Cmd+D).")).small().color(theme::TEXT_3));
        if let Some(reason) = &r.reason {
            ui.label(RichText::new(reason).color(theme::DANGER));
        }
        egui::Grid::new("repeat-grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Total instances");
            crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.count), 80.0);
            ui.end_row();
            ui.label("Canvas offset X / Y (px)");
            ui.horizontal(|ui| {
                crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.canvas_x), 70.0);
                crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.canvas_y), 70.0);
            });
            ui.end_row();
            ui.label("Physical offset X / Y / Z (m)");
            ui.horizontal(|ui| {
                crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.phys_x), 54.0);
                crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.phys_y), 54.0);
                crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.phys_z), 54.0);
            });
            ui.end_row();
        });
        crate::ui::components::checkbox(ui, &mut st.draft.link_params, "Link parameters to the first instance");
        ui.label(RichText::new(if st.draft.link_params { "Copies follow instance 1: edit the first segment to retune them all." } else { "Copies are independent literals." }).small().color(theme::TEXT_3));
        match &parsed {
            Ok(args) => {
                if let Some(per) = per_instance_repeat_counts(store.config(), &r) {
                    ui.label(RichText::new(repeat_summary_text(args.count, &per)).color(theme::TEXT_2));
                }
            }
            Err(e) => {
                ui.label(RichText::new(e).color(theme::DANGER));
            }
        }
        for w in repeat_uncloned_warnings(store.config(), &r) {
            ui.label(RichText::new(w).small().color(theme::WARN));
        }
        if let Some(e) = &st.submit_error {
            ui.label(RichText::new(e).color(theme::DANGER));
        }
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                keep = false;
            }
            let enabled = r.can_repeat && parsed.is_ok();
            // The count is in the button so it reads as N chained instances,
            // never as Duplicate's single copy.
            let go_label = match &parsed {
                Ok(args) => format!("Repeat ×{}", args.count),
                Err(_) => "Repeat".to_string(),
            };
            let go = ui.add_enabled_ui(enabled, |ui| icon_text_button_kind(ui, ButtonKind::Primary, Icon::Stack, &go_label)).inner.clicked();
            let enter = enabled && ui.input(|i| i.key_pressed(Key::Enter));
            if (go || enter)
                && let Ok(args) = &parsed
            {
                match store.repeat_selection(args.count, args.link_params, Some(args.canvas_offset), Some(args.physical_offset)) {
                    Some(_) => keep = false,
                    None => st.submit_error = Some(store.notice().to_string()),
                }
            }
        });
    });
    keep && !m.should_close()
}

/// The New two-zone tank dialog (open while `store.view.new_tank` is set):
/// the values a tank needs and the editor does not choose.  Returns `true`
/// while it stays open.
pub fn new_tank(ctx: &egui::Context, store: &mut Store) -> bool {
    let unit = store
        .prefs
        .units
        .unit(crate::state::units::QuantityKind::HeatTransferCoeff)
        .symbol;
    let Some(mut pending) = store.view.new_tank.clone() else {
        return false;
    };
    let mut keep = true;
    let mut create = false;
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("new-tank-dialog"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(420.0);
        ui.heading("New two-zone tank");
        ui.label(
            RichText::new(
                "A liquid node, an ullage node and the tank over them. Enter the fill limits, \
                 the heat-transfer coefficients of the liquid surface and the acceleration \
                 along the tank axis: they depend on your case and have no default.",
            )
            .small()
            .color(theme::TEXT_3),
        );
        egui::Grid::new("new-tank-grid")
            .num_columns(2)
            .spacing([10.0, 6.0])
            .show(ui, |ui| {
                for (label, text) in [
                    ("Lower fill limit", &mut pending.draft.min_fill),
                    ("Upper fill limit", &mut pending.draft.max_fill),
                ] {
                    ui.label(label);
                    crate::ui::components::text_edit(
                        ui,
                        TextEdit::singleline(text).hint_text("0 to 1"),
                        120.0,
                    );
                    ui.end_row();
                }
                for (label, text) in [
                    (
                        format!("Liquid-side h ({unit})"),
                        &mut pending.draft.liquid_h,
                    ),
                    (format!("Vapor-side h ({unit})"), &mut pending.draft.vapor_h),
                ] {
                    ui.label(label);
                    crate::ui::components::text_edit(ui, TextEdit::singleline(text), 120.0);
                    ui.end_row();
                }
                ui.label("Acceleration (m/s²)");
                crate::ui::components::text_edit(
                    ui,
                    TextEdit::singleline(&mut pending.draft.acceleration)
                        .hint_text("9.80665 at standard gravity"),
                    120.0,
                );
                ui.end_row();
            });
        ui.label(
            RichText::new(
                "The new nodes start half full (0.1 m³ each) at 101325 Pa, saturated. Set the \
                 fluid, pressure and volumes on the nodes; the tank panel edits the geometry \
                 and the wall bands.",
            )
            .small()
            .color(theme::TEXT_3),
        );
        if let Some(e) = &pending.error {
            ui.label(RichText::new(e).color(theme::DANGER));
        }
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                keep = false;
            }
            let go = icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, "Create tank")
                .clicked();
            create = go || ui.input(|i| i.key_pressed(Key::Enter));
        });
    });
    if !keep || m.should_close() {
        store.view.new_tank = None;
        return false;
    }
    store.view.new_tank = Some(pending);
    if create {
        return store.confirm_new_tank().is_none();
    }
    true
}

pub struct SplitDialogState {
    pub branch: String,
    pub draft: SplitDraft,
}

impl SplitDialogState {
    pub fn open(branch: &str) -> Self {
        SplitDialogState {
            branch: branch.to_string(),
            draft: SplitDraft {
                segments: "2".into(),
                link_params: true,
            },
        }
    }
}

pub fn split(ctx: &egui::Context, store: &mut Store, st: &mut SplitDialogState) -> bool {
    let parsed = build_split_args(&st.draft);
    let length = resolved_branch_length(store.config(), &st.branch);
    let mut keep = true;
    let m = crate::ui::surface::modal_dialog(ctx, Id::unique("split-dialog"), crate::ui::tokens::space::m(crate::ui::tokens::space::S05)).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.heading(format!("Split {}", st.branch));
        ui.label(RichText::new(format!("Divides the pipe into N equal series segments, {REPEAT_COUNT_MIN}–{REPEAT_COUNT_MAX}. Length, elevation change and UA are divided, not duplicated.")).small().color(theme::TEXT_3));
        ui.horizontal(|ui| {
            ui.label("Segments");
            crate::ui::components::text_edit(ui, TextEdit::singleline(&mut st.draft.segments), 80.0);
        });
        crate::ui::components::checkbox(ui, &mut st.draft.link_params, "Link parameters");
        match &parsed {
            Ok(a) => {
                ui.label(RichText::new(split_summary_text(a.segments, length)).color(theme::TEXT_2));
            }
            Err(e) => {
                ui.label(RichText::new(e).color(theme::DANGER));
            }
        }
        for w in split_uncloned_warnings(store.config(), &st.branch) {
            ui.label(RichText::new(w).small().color(theme::WARN));
        }
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                keep = false;
            }
            let go = ui.add_enabled_ui(parsed.is_ok(), |ui| icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, "Split")).inner.clicked();
            let enter = parsed.is_ok() && ui.input(|i| i.key_pressed(Key::Enter));
            if (go || enter)
                && let Ok(a) = &parsed
                && store.split_branch(&st.branch, a.segments, a.link_params).is_some()
            {
                keep = false;
            }
        });
    });
    keep && !m.should_close()
}

/// The issues popover contents; returns true when closed.
pub fn issues(ctx: &egui::Context, store: &mut Store, issues: &[String]) -> bool {
    let mut close = false;
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("issues-panel"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading(format!("Validation issues ({})", issues.len()));
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .show(ui, |ui| {
                for issue in issues {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(issue).color(theme::TEXT_1))
                                .frame(false)
                                .wrap(),
                        )
                        .clicked()
                    {
                        // Select the element the issue names and go to the canvas.
                        if store.jump_to_issue(issue) {
                            close = true;
                        }
                    }
                }
            });
        ui.add_space(space::S03);
        if icon_text_button(ui, Icon::Close, "Close").clicked() {
            close = true;
        }
    });
    close || m.should_close()
}

/// The About box's credit lines (also checked by the UI smoke test).
pub const ABOUT_CREDITS: &[&str] = &[
    "OpenFLUME is free software under the MIT license.",
    "Fluid properties: pure-Rust port of CoolProp's HEOS (MIT, Bell et al.).",
    "Icons: Phosphor Icons (MIT).",
    "Text: your system's UI font; on the web, Inter and Noto Sans (SIL OFL 1.1).",
    "Combustion tables: generated with NASA CEA.",
];

/// What the About box asks for this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AboutOutcome {
    Open,
    Close,
    /// **Install command-line tool** (macOS: the app bundle carries the CLI).
    CliTool(CliToolAction),
}

/// The About box: version, licence and credits, and on macOS the
/// command-line tool.
pub fn about(ctx: &egui::Context) -> AboutOutcome {
    let mut outcome = AboutOutcome::Open;
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("about-openflume"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading(format!("OpenFLUME {}", env!("CARGO_PKG_VERSION")));
        ui.label(
            RichText::new("Thermal-fluid network solver: steady and transient.")
                .color(theme::TEXT_2),
        );
        ui.add_space(space::S03);
        for line in ABOUT_CREDITS {
            ui.label(*line);
        }
        ui.add_space(space::S03);
        ui.hyperlink_to(
            "Source and licenses",
            "https://github.com/OpenFLUME/OpenFLUME",
        );
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Close").clicked() {
                outcome = AboutOutcome::Close;
            }
            if cfg!(target_os = "macos")
                && icon_text_button(ui, Icon::Commands, "Install command-line tool")
                    .on_hover_text("Link /usr/local/bin/openflume to the CLI inside OpenFLUME.app")
                    .clicked()
            {
                outcome = AboutOutcome::CliTool(CliToolAction::Install);
            }
        });
    });
    if m.should_close() && outcome == AboutOutcome::Open {
        outcome = AboutOutcome::Close;
    }
    outcome
}

#[allow(dead_code)]
fn unused(_: &mut Ui, _: Selection) {}
