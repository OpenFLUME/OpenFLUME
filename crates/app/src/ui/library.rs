//! The component library UI: the structured "New component" dialog and the
//! library window.

use egui::{Id, RichText, ScrollArea, TextEdit, Ui};

use crate::state::component_authoring::{
    ComponentDraft, DraftField, DraftValidation, default_draft, preview_component_source,
    suggested_component_file_name, suggested_component_file_stem, validate_component_draft,
};
use crate::state::component_library::{ComponentLibrary, LibraryStatus};
use crate::ui::components::ButtonKind;
use crate::ui::icons::{Icon, icon_text_button, icon_text_button_kind};
use crate::ui::theme;
use crate::ui::tokens::space;

/// State of the open New-component dialog.
pub struct ComponentEditorState {
    pub draft: ComponentDraft,
    /// Where the new component goes once created: a connection to place it on.
    pub connection: Option<(String, String)>,
    /// A save failure (duplicate, unavailable storage, …).
    pub save_error: Option<String>,
    /// Field errors stay hidden until the first Create attempt, then follow edits.
    attempted: bool,
    validated: Option<(ComponentDraft, DraftValidation)>,
}

impl ComponentEditorState {
    pub fn new(connection: Option<(String, String)>) -> Self {
        ComponentEditorState {
            draft: default_draft(),
            connection,
            save_error: None,
            attempted: false,
            validated: None,
        }
    }

    fn validation(&mut self) -> &DraftValidation {
        if self
            .validated
            .as_ref()
            .is_none_or(|(d, _)| *d != self.draft)
        {
            let v = validate_component_draft(&self.draft);
            self.validated = Some((self.draft.clone(), v));
        }
        &self.validated.as_ref().expect("just set").1
    }
}

pub enum EditorOutcome {
    Open,
    Cancel,
    /// Create `<stem>.component.rhai` with `source`; `key` is `metadata.name`.
    Create {
        stem: String,
        key: String,
        source: String,
    },
}

fn field_error(ui: &mut Ui, message: Option<&str>, hint: &str) {
    match message {
        Some(m) => {
            ui.label(RichText::new(m).small().color(theme::DANGER));
        }
        None => {
            ui.label(RichText::new(hint).small().color(theme::TEXT_3));
        }
    }
}

fn code_box(ui: &mut Ui, id: &str, text: &mut String, rows: usize) -> egui::Response {
    crate::ui::components::text_edit(
        ui,
        TextEdit::multiline(text)
            .id(Id::unique(("component-editor", id)))
            .code_editor()
            .desired_rows(rows),
        f32::INFINITY,
    )
}

/// The New-component dialog.  `library` supplies the location text and the
/// duplicate-key check.
pub fn component_editor(
    ctx: &egui::Context,
    st: &mut ComponentEditorState,
    library: &ComponentLibrary,
) -> EditorOutcome {
    let mut out = EditorOutcome::Open;
    let attempted = st.attempted;
    let validation = st.validation().clone();
    let show = |f: DraftField| {
        if attempted {
            validation.error(f).map(str::to_string)
        } else {
            None
        }
    };
    let file_name = suggested_component_file_name(&st.draft.name);
    let mut create_clicked = false;
    let modal = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("component-editor-dialog"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(640.0);
        ui.horizontal(|ui| {
            ui.heading("New local component");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_text_button(ui, Icon::Close, "Close")
                    .on_hover_text("Close component editor")
                    .clicked()
                {
                    out = EditorOutcome::Cancel;
                }
            });
        });
        ui.label(
            RichText::new(format!(
                "Creates {file_name} in {} without exposing boilerplate.",
                library.location
            ))
            .small()
            .color(theme::TEXT_3),
        );
        ui.add_space(space::S03);
        ScrollArea::vertical().max_height(520.0).show(ui, |ui| {
            let d = &mut st.draft;
            let l = ui.label("Component key");
            crate::ui::components::text_edit(
                ui,
                TextEdit::singleline(&mut d.name).id(Id::unique(("component-editor", "name"))),
                f32::INFINITY,
            )
            .labelled_by(l.id);
            field_error(
                ui,
                show(DraftField::Name).as_deref(),
                "Stable key: letters, numbers, dots, underscores, and hyphens.",
            );
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    let l = ui.label("Display label");
                    crate::ui::components::text_edit(ui, TextEdit::singleline(&mut d.label), 300.0)
                        .labelled_by(l.id);
                });
                ui.vertical(|ui| {
                    let l = ui.label("Version");
                    crate::ui::components::text_edit(
                        ui,
                        TextEdit::singleline(&mut d.version),
                        120.0,
                    )
                    .labelled_by(l.id);
                });
            });
            let l = ui.label("Description");
            crate::ui::components::text_edit(
                ui,
                TextEdit::singleline(&mut d.description),
                f32::INFINITY,
            )
            .labelled_by(l.id);
            ui.add_space(space::S02);
            let l = ui.label("Parameter definitions (JSON)");
            code_box(ui, "params", &mut d.params, 5).labelled_by(l.id);
            field_error(
                ui,
                show(DraftField::Params).as_deref(),
                "Array fields: name, label, unit, default, min, max.",
            );
            ui.add_space(space::S02);
            let l = ui.label("pressure_drop(args) body");
            code_box(ui, "pressure", &mut d.pressure_drop_body, 5).labelled_by(l.id);
            field_error(
                ui,
                show(DraftField::PressureDropBody).as_deref(),
                "Return Pa. args includes mdot, rho, mu, t, area, params, and fluid.",
            );
            ui.add_space(space::S02);
            let l = ui.label("heat(args) body (optional)");
            code_box(ui, "heat", &mut d.heat_body, 3).labelled_by(l.id);
            field_error(
                ui,
                show(DraftField::HeatBody).as_deref(),
                "Return heat rate in W. Leave empty to omit heat().",
            );
            ui.add_space(space::S02);
            egui::CollapsingHeader::new("Generated source preview")
                .icon(super::components::disclosure_icon)
                .show(ui, |ui| {
                    let mut preview = preview_component_source(d).unwrap_or_else(|_| {
                        "Complete valid parameter JSON to preview the source.".into()
                    });
                    crate::ui::components::text_edit(
                        ui,
                        TextEdit::multiline(&mut preview)
                            .code_editor()
                            .desired_rows(10)
                            .interactive(false),
                        f32::INFINITY,
                    );
                });
        });
        if let Some(e) = &st.save_error {
            ui.label(RichText::new(e).color(theme::DANGER));
        }
        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            if icon_text_button(ui, Icon::Close, "Cancel").clicked() {
                out = EditorOutcome::Cancel;
            }
            if icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, "Create component")
                .clicked()
            {
                create_clicked = true;
            }
        });
    });
    if modal.should_close() && matches!(out, EditorOutcome::Open) {
        out = EditorOutcome::Cancel;
    }
    if create_clicked {
        st.attempted = true;
        st.save_error = None;
        let v = st.validation().clone();
        // With no source the field errors are now visible.
        if let Some(source) = v.source {
            let key = st.draft.name.trim().to_string();
            if let Some(existing) = library.find(&key) {
                st.save_error = Some(format!(
                    "A component with the key \"{key}\" already exists ({}).",
                    existing.path
                ));
            } else if library.has_path(&file_name) {
                st.save_error = Some(format!("Component \"{file_name}\" already exists."));
            } else {
                out = EditorOutcome::Create {
                    stem: suggested_component_file_stem(&st.draft.name),
                    key,
                    source,
                };
            }
        }
    }
    out
}

pub enum LibraryAction {
    Refresh,
    Import,
    New,
    ChooseFolder,
    Remove(String),
}

/// The library window.  Returns the user's action, and sets `open` false on
/// close.
pub fn library_window(
    ctx: &egui::Context,
    open: &mut bool,
    library: &ComponentLibrary,
    notice: Option<&str>,
) -> Option<LibraryAction> {
    let mut action = None;
    egui::Window::new("Component library")
        .frame(super::theme::window_frame(ctx))
        .open(open)
        .default_width(460.0)
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!("Source: {}", library.location))
                    .small()
                    .color(theme::TEXT_3),
            );
            if library.status == LibraryStatus::Unavailable
                && let Some(e) = &library.error
            {
                ui.label(RichText::new(e).small().color(theme::DANGER));
            }
            ui.horizontal(|ui| {
                if icon_text_button(ui, Icon::Refresh, "Refresh").clicked() {
                    action = Some(LibraryAction::Refresh);
                }
                if icon_text_button(ui, Icon::Add, "New component…").clicked() {
                    action = Some(LibraryAction::New);
                }
                if icon_text_button(ui, Icon::Upload, "Import…").clicked() {
                    action = Some(LibraryAction::Import);
                }
                if cfg!(not(target_arch = "wasm32"))
                    && icon_text_button(ui, Icon::Open, "Choose folder…").clicked()
                {
                    action = Some(LibraryAction::ChooseFolder);
                }
            });
            if let Some(n) = notice {
                ui.label(RichText::new(n).small().color(theme::INFO));
            }
            ui.separator();
            if library.components.is_empty() {
                ui.label(RichText::new("No components found.").color(theme::TEXT_3));
            }
            ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for c in &library.components {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(c.display_label()).strong());
                            let params = c.metadata.params.as_ref().map_or(0, Vec::len);
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} · {params} parameter(s)",
                                    c.key, c.path
                                ))
                                .small()
                                .color(theme::TEXT_3),
                            );
                            if let Some(d) = c.metadata.description.as_deref() {
                                ui.label(RichText::new(d).small().color(theme::TEXT_2));
                            }
                        });
                        if cfg!(target_arch = "wasm32")
                            && !crate::state::component_library::is_bundled_path(&c.path)
                            && icon_text_button(ui, Icon::Delete, "Remove").clicked()
                        {
                            action = Some(LibraryAction::Remove(c.path.clone()));
                        }
                    });
                    ui.separator();
                }
            });
            for w in &library.warnings {
                ui.label(RichText::new(w).small().color(theme::WARN));
            }
        });
    action
}
