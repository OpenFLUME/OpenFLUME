//! The studio shell: owns the [`Store`], the platform, live validation and every
//! piece of purely visual state, and lays the panels out.

use egui::{Id, Key, Modifiers};

use super::canvas::{self, CanvasRequest, CanvasState};
use super::components::{self as c, ButtonKind, ControlSize, NotificationKind};
use super::ctx::FieldCtx;
use super::dialogs::{
    self, AboutOutcome, Confirm, NewModelOutcome, NewModelState, PendingAction, RepeatDialogState,
    SplitDialogState,
};
use super::icons::{
    Icon, icon_button, icon_button_small, icon_button_state, icon_text_button,
    icon_text_button_kind, icon_text_menu, relabel,
};
use super::library::{self, ComponentEditorState, EditorOutcome, LibraryAction};
use super::model_views::{self, ModelView, TableState, TextViewState};
use super::outline::{self, OutlineState};
use super::palette::{self, PaletteOutcome, PaletteState};
use super::results::{self, ResultsAction, ResultsUi};
use super::sweep::{self, SweepUi};
use super::tokens::{color, font, radius, size, space};
use super::{inspector, setup, theme};
use crate::platform::{FileDialogs, FileReply, FileRequest, OpenedFile, Platform};
use crate::state::cli_tool::CliToolAction;
use crate::state::component_library::{
    ComponentLibrary, embed_referenced_components, local_component_tool_id, prepare_import,
    remove_stored_component,
};
use crate::state::component_trust::{
    remember_component_source_trust, trust_prompt_message, untrusted_embedded_components,
};
use crate::state::example_link::{LinkAction, plan_link, resolve_example_link};
use crate::state::examples::{example_by_name, example_by_slug, example_groups};
use crate::state::formula_completion::{FormulaCatalog, build_formula_catalog};
use crate::state::ids::model_file_name;
use crate::state::next_step::{NextAction, next_step, status_pill};
use crate::state::persistence::Storage;
use crate::state::problem_templates::{build_template_config, problem_templates};
use crate::state::run_controller::{RunController, StartOutcome};
use crate::state::run_discard::{confirm_discard_all_runs, confirm_discard_run};
use crate::state::runs_file::{
    RunsFile, is_runs_file_text, parse_runs_file, runs_file_name, serialize_runs_file,
};
use crate::state::solve::ProgressPayload;
use crate::state::store::{RunStatus, SaveSnapshot, Store, parse_model_file};
use crate::state::sweep::SweepStore;
use crate::state::units::{PRESET_NAMES, active_unit_preset};
use crate::state::validation::{LiveValidation, PillTone, Poll, RunState, is_authored};
use crate::state::workspace::{AppTab, show_canvas_sidebars};
use openflume_core::schema::NetworkConfig;

/// Window width below which the toolbar uses its compact form.
const TOOLBAR_COMPACT_BELOW: f32 = 1240.0;
/// Below this width the editor tabs drop their icons and padding.
const TABS_COMPACT_BELOW: f32 = 440.0;
/// The left dock (Parts / Outline): its narrowest, its default cap (a fifth
/// of the window below that), and its widest.
const LEFT_DOCK_MIN: f32 = 200.0;
const LEFT_DOCK_DEFAULT_MAX: f32 = 250.0;
const LEFT_DOCK_MAX: f32 = 420.0;
/// The inspector's default, narrowest and widest.
const INSPECTOR_DEFAULT: f32 = 300.0;
const INSPECTOR_MIN: f32 = 240.0;
const INSPECTOR_MAX: f32 = 560.0;
/// The most of a small window the inspector opens at.
const INSPECTOR_SHARE_SMALL: f32 = 0.3;

/// The sweep's half of the shell, for tests that drive it directly.
pub struct SweepParts<'a> {
    pub store: &'a mut Store,
    pub sweep: &'a mut SweepStore,
    pub runner: &'a mut crate::state::solver_runner::SolverRunner,
    pub ui: &'a mut SweepUi,
}

/// What the open file dialog's answer is for.
enum DialogFor {
    OpenModel,
    ImportComponents,
    /// A file written through a save dialog (a download on the web); a
    /// failure is reported with `name` and the platform's reason (which
    /// names the path).
    Save {
        name: String,
        then: AfterSave,
    },
    LibraryFolder,
}

/// What follows a successful save.
enum AfterSave {
    /// The model, saved from the snapshot taken when Save was pressed: mark
    /// it saved, then write the `.runs.json` sidecar.
    Model(SaveSnapshot),
    Nothing,
}

/// The tabs of the left dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Parts,
    Outline,
}

pub struct StudioApp {
    pub store: Store,
    /// The design-system specimen window (palette: "Design system specimen").
    specimen: Option<super::specimen::SpecimenState>,
    platform: Box<dyn Platform>,
    /// The file dialog in flight, if any (one at a time).
    dialogs: FileDialogs<DialogFor>,
    validation: LiveValidation,
    canvas: CanvasState,
    outline: OutlineState,
    palette: PaletteState,
    outline_open: bool,
    /// The left dock's tab; chosen on the first frame (Parts for an empty
    /// model, else Outline) and then remembered for the session.
    left_tab: Option<LeftTab>,
    inspector_width: f32,
    confirm: Option<Confirm>,
    new_model: Option<NewModelState>,
    repeat: Option<RepeatDialogState>,
    split: Option<SplitDialogState>,
    issues_open: bool,
    about_open: bool,
    component_editor: Option<ComponentEditorState>,
    library_open: bool,
    library_notice: Option<String>,
    library_loaded: bool,
    model_view: Option<ModelView>,
    text_view: TextViewState,
    table_state: TableState,
    name_edit: Option<String>,
    run_requested_for_tests: bool,
    /// Run was pressed on a model with nothing in it: the status pill says
    /// so until a part is added.
    run_refused: bool,
    /// The solver job queue; created on the first frame (the web backend needs
    /// the egui context to wake the UI).
    run: Option<RunController>,
    /// The parameter-sweep job store; shares the runner with `run`.
    sweep: Option<SweepStore>,
    results_ui: ResultsUi,
    sweep_ui: SweepUi,
    /// Errors shown in a dismissible banner ("Failed to load file: …").
    banner: Vec<String>,
    /// The answer of **Install command-line tool** in flight, if any.
    cli_tool: Option<crate::platform::CliToolReply>,
    /// The platform wakes the UI when the system hands over files to open.
    watching_opened_files: bool,
    startup_done: bool,
    /// The solver backend has been asked to warm up (see `update`).
    solver_prewarmed: bool,
    started: web_time::Instant,
    /// The formula catalog of the config at a store revision: rebuilt only
    /// when the model changes, not every frame.
    catalog: Option<(u64, std::sync::Arc<FormulaCatalog>)>,
    /// The channel inventory of the config and its result, for the
    /// inspector's Results section.
    inspector_inventory: crate::state::channels::InventoryMemo,
    /// The edge light's buffers (`ui::surface`).
    edge_light: super::surface::EdgeLight,
    /// Test hook: set to press the command-palette shortcut etc. is not needed;
    /// kept public for the smoke tests that inspect the shell.
    pub frames: u64,
}

impl StudioApp {
    pub fn new(platform: Box<dyn Platform>) -> Self {
        let storage: Box<dyn Storage> = platform.storage();
        Self::with_store(platform, Store::boot(storage))
    }

    pub fn with_store(platform: Box<dyn Platform>, store: Store) -> Self {
        StudioApp {
            store,
            platform,
            dialogs: FileDialogs::default(),
            validation: LiveValidation::default(),
            canvas: CanvasState::default(),
            outline: OutlineState::default(),
            palette: PaletteState::default(),
            outline_open: true,
            left_tab: None,
            inspector_width: INSPECTOR_DEFAULT,
            confirm: None,
            new_model: None,
            repeat: None,
            split: None,
            issues_open: false,
            about_open: false,
            component_editor: None,
            library_open: false,
            library_notice: None,
            library_loaded: false,
            model_view: None,
            text_view: TextViewState::default(),
            table_state: TableState::default(),
            name_edit: None,
            run_requested_for_tests: false,
            run_refused: false,
            run: None,
            sweep: None,
            results_ui: ResultsUi::default(),
            sweep_ui: SweepUi::default(),
            banner: Vec::new(),
            cli_tool: None,
            watching_opened_files: false,
            startup_done: false,
            solver_prewarmed: false,
            started: web_time::Instant::now(),
            catalog: None,
            inspector_inventory: Default::default(),
            edge_light: Default::default(),
            frames: 0,
            specimen: None,
        }
    }

    /// Test hook: open the Model text (`true`) or Model table (`false`) view.
    pub fn request_model_view_for_tests(&mut self, text: bool) {
        self.model_view = Some(if text {
            ModelView::Text
        } else {
            ModelView::Table
        });
    }

    /// Test hook: the canvas session state (camera, armed placement, chip).
    pub fn canvas_for_tests(&mut self) -> &mut CanvasState {
        &mut self.canvas
    }

    /// The left dock's tab (`None` before the first frame).
    pub fn left_tab(&self) -> Option<LeftTab> {
        self.left_tab
    }

    /// Switch the left dock's tab.
    pub fn set_left_tab(&mut self, tab: LeftTab) {
        self.left_tab = Some(tab);
    }

    /// Test hook: the Results tab's presentation state.
    pub fn results_ui_for_tests(&self) -> &ResultsUi {
        &self.results_ui
    }

    /// The title of the open confirm dialog, if any.
    pub fn confirm_title(&self) -> Option<&str> {
        self.confirm.as_ref().map(|c| c.title.as_str())
    }

    /// Answer the open confirm dialog (accepting runs the action it guards).
    pub fn resolve_confirm(&mut self, accepted: bool) {
        if let Some(c) = self.confirm.take()
            && accepted
        {
            self.apply(c.action);
        }
    }

    /// Test hook: open the New-component dialog.
    pub fn open_component_editor_for_tests(&mut self) {
        self.component_editor = Some(ComponentEditorState::new(None));
    }

    /// Test hook: open the component library window.
    pub fn open_library_window_for_tests(&mut self) {
        self.library_open = true;
    }

    /// Test hook: the number of banner errors.
    pub fn banner_len(&self) -> usize {
        self.banner.len()
    }

    /// Create the solver job queue on first use.
    fn ensure_controller(&mut self, ctx: &egui::Context) {
        if self.run.is_none() {
            let ctx = ctx.clone();
            let wake: crate::platform::Waker = std::sync::Arc::new(move || ctx.request_repaint());
            // One solver for both: the run controller owns it and lends it to
            // the sweep store; each refuses while the other holds it.
            self.run = Some(RunController::new(
                crate::state::solver_runner::SolverRunner::new(self.platform.solver_backend(wake)),
            ));
            self.sweep = Some(SweepStore::new());
        }
    }

    /// Start a manual run (toolbar, palette, tests).
    pub fn start_run(&mut self, ctx: &egui::Context) {
        // Nothing to solve: say so and offer the parts instead of a failed run.
        if !is_authored(self.store.config()) {
            self.run_refused = true;
            self.show_parts();
            return;
        }
        // Preflight needs the current library snapshot.
        if !self.library_loaded {
            self.refresh_library();
        }
        self.ensure_controller(ctx);
        // A running sweep holds the solver, even between two of its variants.
        if self.sweep_is_running() {
            return;
        }
        if let Some(run) = self.run.as_mut()
            && run.start(&mut self.store) == StartOutcome::Started
        {
            ctx.request_repaint();
        }
    }

    /// Open the Parts panel with its search focused.
    fn show_parts(&mut self) {
        self.outline_open = true;
        self.left_tab = Some(LeftTab::Parts);
        self.canvas.parts.focus_search = true;
    }

    /// Do what a next-step pill offers.
    fn apply_next_action(&mut self, ctx: &egui::Context, action: NextAction) {
        match action {
            NextAction::Run => {
                if !self.run_is_busy() && !self.sweep_is_running() {
                    self.start_run(ctx);
                }
            }
            NextAction::ShowParts => self.show_parts(),
            NextAction::ShowIssues => self.issues_open = true,
            NextAction::Select(sel) => self.store.jump_to(sel),
            NextAction::None => {}
        }
    }

    /// Test hook: run the model on the next frame (the inline backend solves
    /// synchronously), via the same path as the toolbar button.
    pub fn set_run_for_tests(&mut self, run: bool) {
        self.run_requested_for_tests = run;
    }

    /// Test hook: the Results UI (chart states).
    pub fn results_ui_mut_for_tests(&mut self) -> &mut ResultsUi {
        &mut self.results_ui
    }

    /// Test hook: a plot's log y axis.
    pub fn set_chart_log_for_tests(&mut self, plot_id: &str, on: bool) {
        self.results_ui.chart_state_mut(plot_id).log_y = on;
    }

    /// Test hook: fill the active plot with the node pressures (and
    /// temperatures) of the displayed result.
    pub fn seed_plot_for_tests(&mut self) {
        use crate::state::channels::{ChannelEntity, ChannelField, ResultMode, list_channels};
        let (keys, mode) = {
            let r = self.store.results();
            let (Some(cfg), Some(res)) = (r.result_config.as_ref(), r.result.as_deref()) else {
                return;
            };
            let keys: Vec<String> = list_channels(cfg, Some(res))
                .iter()
                .filter(|c| {
                    c.channel.entity == ChannelEntity::Node
                        && matches!(
                            c.channel.field,
                            ChannelField::Pressure | ChannelField::Temperature
                        )
                })
                .map(|c| c.key.clone())
                .collect();
            let mode = match res {
                crate::state::solve::SolveOutput::Steady(_) => ResultMode::Steady,
                crate::state::solve::SolveOutput::Transient(_) => ResultMode::Transient,
            };
            (keys, mode)
        };
        let id = self.store.add_result_plot(mode);
        if let Some(mut p) = self
            .store
            .results()
            .plots
            .iter()
            .find(|p| p.id == id)
            .cloned()
        {
            p.channels = keys;
            self.store.update_result_plot(p);
        }
    }

    /// Cancel the in-flight run, or the running sweep (no-op when idle).
    pub fn cancel_run(&mut self) {
        if let (Some(sw), Some(run)) = (self.sweep.as_mut(), self.run.as_mut())
            && let Some(id) = sw.active_job_id().map(str::to_string)
        {
            let _ = sw.cancel_job(run.runner_mut(), &id);
            return;
        }
        if let Some(r) = self.run.as_mut() {
            r.cancel();
        }
    }

    fn sweep_is_running(&self) -> bool {
        self.sweep.as_ref().is_some_and(|s| s.is_running())
    }

    /// Test hook: the sweep store and the Sweep tab's state (created on the first
    /// frame).
    pub fn sweep_parts_for_tests(&mut self) -> Option<SweepParts<'_>> {
        let sweep = self.sweep.as_mut()?;
        let runner = self.run.as_mut()?.runner_mut();
        Some(SweepParts {
            store: &mut self.store,
            sweep,
            runner,
            ui: &mut self.sweep_ui,
        })
    }

    fn run_is_busy(&self) -> bool {
        self.store.results().run_status == RunStatus::Running
    }

    /// The formula catalog of the current model (cached per revision).
    fn formula_catalog(&mut self) -> std::sync::Arc<FormulaCatalog> {
        let revision = self.store.revision();
        match &self.catalog {
            Some((rev, catalog)) if *rev == revision => std::sync::Arc::clone(catalog),
            _ => {
                let catalog = std::sync::Arc::new(build_formula_catalog(self.store.config()));
                self.catalog = Some((revision, std::sync::Arc::clone(&catalog)));
                catalog
            }
        }
    }

    fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    // ── actions that may need confirmation ──────────────────────────────

    /// Run `action` now, or ask first when it would discard unsaved work.
    pub fn request(&mut self, action: PendingAction) {
        if matches!(
            action,
            PendingAction::DiscardRun(_) | PendingAction::DiscardAllRuns
        ) {
            self.confirm_discard(action);
        } else if self.store.would_discard_work() {
            let (title, message, accept) = match &action {
                PendingAction::NewBlank | PendingAction::NewTemplate(_) => (
                    "New model".to_string(),
                    "A new model replaces the current network, which has unsaved changes."
                        .to_string(),
                    "Create".to_string(),
                ),
                PendingAction::LoadExample(name) => (
                    "Load example".to_string(),
                    format!(
                        "Load the example \"{name}\"? The current network has unsaved changes that will be replaced."
                    ),
                    "Load example".to_string(),
                ),
                PendingAction::DiscardRun(_) | PendingAction::DiscardAllRuns => {
                    unreachable!("handled above")
                }
                PendingAction::OpenFile { name, .. } | PendingAction::TrustAndOpen { name, .. } => {
                    (
                        "Load file".to_string(),
                        format!(
                            "Loading \"{name}\" replaces the current network, which has unsaved changes."
                        ),
                        "Load file".to_string(),
                    )
                }
            };
            self.confirm = Some(Confirm {
                title,
                message,
                accept,
                action,
            });
        } else {
            self.apply(action);
        }
    }

    fn confirm_discard(&mut self, action: PendingAction) {
        let (title, message, accept) = match &action {
            PendingAction::DiscardRun(id) => {
                let name = self
                    .store
                    .results()
                    .run_history
                    .iter()
                    .find(|r| &r.id == id)
                    .map_or(id.clone(), |r| r.name.clone());
                confirm_discard_run(&name)
            }
            _ => confirm_discard_all_runs(self.store.results().run_history.len()),
        };
        self.confirm = Some(Confirm {
            title,
            message,
            accept: accept.into(),
            action,
        });
    }

    fn apply(&mut self, action: PendingAction) {
        match action {
            PendingAction::NewBlank => self.store.new_network(),
            PendingAction::NewTemplate(id) => match problem_templates()
                .into_iter()
                .find(|t| t.id == id)
                .map(|t| build_template_config(&t))
            {
                Some(Ok(cfg)) => self.store.new_network_from(cfg),
                Some(Err(e)) => self.banner.push(e),
                None => self.banner.push(format!("Unknown template \"{id}\"")),
            },
            PendingAction::LoadExample(name) => match example_by_name(&name).map(|e| e.load()) {
                Some(Ok(cfg)) => self.store.load_example(cfg),
                Some(Err(e)) => self.banner.push(format!("Failed to load example: {e}")),
                None => self.banner.push(format!("Unknown example \"{name}\"")),
            },
            PendingAction::OpenFile { name, text } => match parse_model_file(&text) {
                // An atomic load: any parse failure leaves the open model untouched.
                Ok(cfg) => {
                    // Embedded component code runs during a solve: ask before
                    // accepting code that is neither in the library, bundled
                    // nor already approved.
                    self.refresh_library();
                    let untrusted = untrusted_embedded_components(
                        &cfg,
                        self.store.library(),
                        self.store.storage(),
                    );
                    if untrusted.is_empty() {
                        self.store.load_file(cfg);
                        self.banner.clear();
                    } else {
                        self.confirm = Some(Confirm {
                            title: "Trust embedded component code?".into(),
                            message: trust_prompt_message(&untrusted),
                            accept: "Trust and load".into(),
                            action: PendingAction::TrustAndOpen {
                                name,
                                text,
                                hashes: untrusted.into_iter().map(|u| u.embedded_hash).collect(),
                            },
                        });
                        return;
                    }
                }
                Err(e) => self.banner.push(format!("Failed to load file {name}: {e}")),
            },
            PendingAction::DiscardRun(id) => {
                self.store.delete_run(&id);
                return;
            }
            PendingAction::DiscardAllRuns => {
                self.store.discard_runs();
                return;
            }
            PendingAction::TrustAndOpen { name, text, hashes } => match parse_model_file(&text) {
                Ok(cfg) => {
                    remember_component_source_trust(self.store.storage(), hashes);
                    self.store.load_file(cfg);
                    self.banner.clear();
                }
                Err(e) => self.banner.push(format!("Failed to load file {name}: {e}")),
            },
        }
        self.validation = LiveValidation::default();
    }

    // ── component library ───────────────────────────────────────────────

    /// Rescan the library through the platform; a failed scan keeps the last
    /// listing.
    pub fn refresh_library(&mut self) {
        self.library_loaded = true;
        let location = self.platform.library_location();
        let library = match self.platform.scan_library() {
            Ok(scan) => ComponentLibrary::from_scan(scan, location),
            Err(e) => {
                let mut previous = self.store.library().unavailable(e);
                previous.location = location;
                previous
            }
        };
        self.store.set_library(library);
    }

    /// Create a component from the authoring dialog and place it.
    fn create_component(
        &mut self,
        stem: &str,
        key: &str,
        source: &str,
        connection: Option<(String, String)>,
    ) -> Result<(), String> {
        self.platform
            .create_library_component(stem, source)
            .map_err(|e| e.to_string())?;
        self.refresh_library();
        let tool = local_component_tool_id(key);
        match connection {
            Some((from, to)) => {
                self.store
                    .connect_branch_with_tool(&from, &to, &tool)
                    .map(|_| ())?;
            }
            // Newly created components appear as named palette tools and are
            // armed immediately.
            None => {
                self.store.set_conductor_tool(None);
                self.store.set_branch_tool(Some(tool));
            }
        }
        Ok(())
    }

    fn import_components(&mut self, files: Vec<Result<OpenedFile, String>>) {
        self.refresh_library();
        let mut imported = 0;
        let mut problems = Vec::new();
        for file in files {
            let file = match file {
                Ok(f) => f,
                Err(e) => {
                    problems.push(e);
                    continue;
                }
            };
            let result =
                prepare_import(&file.name, &file.text, self.store.library()).and_then(|stem| {
                    self.platform
                        .create_library_component(&stem, &file.text)
                        .map_err(|e| format!("{}: {e}", file.name))
                });
            match result {
                Ok(_) => {
                    imported += 1;
                    self.refresh_library();
                }
                Err(e) => problems.push(e),
            }
        }
        let mut notice = format!("Imported {imported} component(s).");
        for p in problems {
            notice.push('\n');
            notice.push_str(&p);
        }
        self.library_notice = Some(notice);
        self.library_open = true;
    }

    /// Save the model (`.fn`): the whole file, with every variant, and with each
    /// referenced library component embedded so the saved file is
    /// self-contained.  Embedded source already in the model is kept, never
    /// silently replaced.  A reference that is neither embedded nor in the
    /// library blocks the save.
    pub fn save(&mut self) {
        if self.dialogs.is_open() {
            return;
        }
        self.refresh_library();
        let snapshot = self.store.save_snapshot();
        let name = model_file_name(&self.store.config().meta.name);
        let mut file = self.store.base().clone();
        let unavailable = embed_referenced_components(&mut file, &self.store.library().components);
        if !unavailable.is_empty() {
            for key in unavailable {
                self.banner.push(format!(
                    "User component \"{key}\" is not embedded and is unavailable from the local component library."
                ));
            }
            return;
        }
        let text = if file == *self.store.base() {
            self.store.model_text().to_string()
        } else {
            openflume_core::text::serialize_text(&file)
        };
        self.save_text(
            AfterSave::Model(snapshot),
            name,
            text,
            "OpenFLUME model",
            "fn",
        );
    }

    /// Ask the platform for a file dialog (dropped while another is open).
    fn open_dialog(&mut self, purpose: DialogFor, request: FileRequest) {
        self.dialogs.open(self.platform.as_ref(), purpose, request);
    }

    /// Ask where to save `text` (a download on the web).
    fn save_text(
        &mut self,
        then: AfterSave,
        name: String,
        text: String,
        filter: &'static str,
        ext: &'static str,
    ) {
        self.open_dialog(
            DialogFor::Save {
                name: name.clone(),
                then,
            },
            FileRequest::Save {
                suggested_name: name,
                contents: text,
                filter,
                ext,
            },
        );
    }

    /// Act on the answer of the file dialog that was open.
    fn dialog_answered(&mut self, purpose: DialogFor, reply: FileReply) {
        match (purpose, reply) {
            (_, FileReply::Cancelled) => {}
            (DialogFor::OpenModel, FileReply::Opened(Ok(OpenedFile { name, text }))) => {
                if is_runs_file_text(&text) {
                    self.import_runs_file(&name, &text);
                } else {
                    self.request(PendingAction::OpenFile { name, text })
                }
            }
            (DialogFor::OpenModel, FileReply::Opened(Err(e))) => {
                self.banner.push(format!("Failed to load file: {e}"))
            }
            (DialogFor::ImportComponents, FileReply::Imported(files)) => {
                self.import_components(files)
            }
            (
                DialogFor::Save {
                    then: AfterSave::Model(snapshot),
                    ..
                },
                FileReply::Saved(Ok(_)),
            ) => {
                self.store.mark_saved(snapshot);
                // Results are bulky and regenerable: they live beside the model.
                let runs = &self.store.results().run_history;
                if !runs.is_empty() {
                    let sidecar = serialize_runs_file(self.store.base(), runs, None);
                    let sidecar_name = runs_file_name(self.store.base());
                    self.save_text(
                        AfterSave::Nothing,
                        sidecar_name,
                        sidecar,
                        "OpenFLUME results",
                        "json",
                    );
                }
            }
            // Every write that fails says so, the same way: which file, and
            // the platform's reason (with the path it tried).
            (DialogFor::Save { name, .. }, FileReply::Saved(Err(e))) => {
                self.banner.push(format!("Failed to save {name}: {e}"))
            }
            (DialogFor::LibraryFolder, FileReply::LibraryFolder(Err(e))) => self
                .banner
                .push(format!("Failed to save the component library folder: {e}")),
            (DialogFor::LibraryFolder, FileReply::LibraryFolder(Ok(_))) => {
                self.library_notice = None;
                self.refresh_library();
            }
            // A save that worked (nothing more to do), or an answer of
            // another kind than asked for (a platform bug: ignored).
            _ => {}
        }
    }

    /// Test hook: act on a file dialog's answer now, as the next frame
    /// would.
    pub fn poll_dialogs_for_tests(&mut self) {
        if let Some((purpose, reply)) = self.dialogs.poll() {
            self.dialog_answered(purpose, reply);
        }
    }

    /// Whether a file dialog is open (waiting for its answer).
    pub fn dialog_open(&self) -> bool {
        self.dialogs.is_open()
    }

    /// Attach a `.runs.json` sidecar to the open model (never asks to confirm).
    fn import_runs_file(&mut self, name: &str, text: &str) {
        match parse_runs_file(text) {
            Ok(RunsFile { runs, .. }) => {
                let added = self.store.import_runs(runs);
                self.store
                    .set_notice(format!("Imported {added} run(s) from {name}."));
            }
            Err(e) => self.banner.push(format!("Failed to load results: {e}")),
        }
    }

    /// **Install command-line tool** / **Uninstall command-line tool**
    /// (palette, About box).  One at a time: a second request while the
    /// first waits for its password prompt is dropped.
    pub fn cli_tool(&mut self, ctx: &egui::Context, action: CliToolAction) {
        if self.cli_tool.is_some() {
            return;
        }
        let ctx = ctx.clone();
        let wake: crate::platform::Waker = std::sync::Arc::new(move || ctx.request_repaint());
        self.cli_tool = Some(self.platform.cli_tool(action, wake));
    }

    /// Show the answer of the command-line tool request, once it is in.
    fn poll_cli_tool(&mut self) {
        let Some(rx) = &self.cli_tool else { return };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Err("Failed to run Install command-line tool.".to_string())
            }
        };
        self.cli_tool = None;
        match answer {
            Ok(message) => self.store.set_notice(message),
            Err(message) => self.banner.push(message),
        }
    }

    /// Open the files the system handed over (the macOS Finder).  The editor
    /// holds one model, so the first opens, through the same path as File >
    /// Open with its unsaved-work and trust prompts, and the notice line
    /// names the others.
    fn open_handed_files(&mut self, ctx: &egui::Context) {
        if !self.watching_opened_files {
            self.watching_opened_files = true;
            let ctx = ctx.clone();
            self.platform
                .watch_opened_files(std::sync::Arc::new(move || ctx.request_repaint()));
        }
        let mut files = self.platform.take_opened_files().into_iter();
        let Some(first) = files.next() else { return };
        log::info!(
            "open request from the system: {}",
            match &first {
                Ok(f) => f.name.as_str(),
                Err(e) => e.as_str(),
            }
        );
        let rest: Vec<String> = files
            .map(|f| match f {
                Ok(f) => f.name,
                Err(e) => e,
            })
            .collect();
        self.dialog_answered(DialogFor::OpenModel, FileReply::Opened(first));
        if !rest.is_empty() {
            self.store.set_notice(format!(
                "OpenFLUME opens one model at a time. Not opened: {}.",
                rest.join(", ")
            ));
        }
    }

    /// Open the file named on the command line, then apply the startup link
    /// (`--example <slug>` / `#example=<slug>`), once.
    fn startup(&mut self) {
        self.startup_done = true;
        if let Some(opened) = self.platform.startup_file() {
            self.dialog_answered(DialogFor::OpenModel, FileReply::Opened(opened));
        }
        let args = self.platform.startup_args();
        let Some(slug) = args.example else { return };
        self.platform.clear_startup_link();
        let empty = self.store.base().nodes.is_empty();
        match plan_link(&resolve_example_link(&slug), empty) {
            LinkAction::Load(name) => self.apply(PendingAction::LoadExample(name)),
            LinkAction::Confirm(name) => {
                self.confirm = Some(Confirm {
                    title: "Open example".into(),
                    message: format!(
                        "Open the example \"{name}\"? It replaces the open network. Save first if you want to keep it."
                    ),
                    accept: "Open".into(),
                    action: PendingAction::LoadExample(name),
                });
            }
            LinkAction::Report(msg) => self.banner.push(msg),
        }
        let _ = example_by_slug;
    }

    // ── shortcuts ───────────────────────────────────────────────────────

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // Always-on: palette and outline toggle.
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            let open = self.store.view.show_command_palette;
            self.store.set_show_command_palette(!open);
        }
        // Escape closes an open palette and goes no further: the canvas reads
        // Escape (disarm a tool, drop a pending source) before the palette is
        // drawn, so it is consumed here.
        if self.store.view.show_command_palette
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.store.set_show_command_palette(false);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Backslash)) {
            self.outline_open = !self.outline_open;
        }
        // Everything below is ignored while typing in a field or in a dialog.
        if !crate::ui::ctx::shortcuts_allowed(ctx) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)) {
            self.store.redo();
        } else if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Z)) {
            self.store.undo();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::D)) {
            self.store.duplicate_selection();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
            self.save();
        }
    }

    // ── layout ──────────────────────────────────────────────────────────

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Below this window width the name field narrows, so the toolbar
        // stays on one row at 1024 px.
        let compact = ui.ctx().content_rect().width() < TOOLBAR_COMPACT_BELOW;
        c::row(ui, size::CONTROL_SM, |ui| {
            ui.spacing_mut().item_spacing.x = space::S02;
            ui.label(
                font::HEADING_01
                    .rich("OpenFLUME")
                    .color(color::LINK_PRIMARY),
            );
            ui.add_space(space::S03);
            let name = self.store.config().meta.name.clone();
            let mut buf = self.name_edit.clone().unwrap_or_else(|| name.clone());
            let focused = ui.memory(|m| m.has_focus(Id::unique("network-name")));
            if !focused {
                buf = name.clone();
            }
            let escape = ui.input(|i| i.key_pressed(Key::Escape));
            let r = crate::ui::components::text_edit(
                ui,
                egui::TextEdit::singleline(&mut buf)
                    .id(Id::unique("network-name"))
                    .font(font::BODY.font_id())
                    .hint_text("Network name (used as the save-file name)"),
                if compact {
                    size::FORM_NUMBER_WIDTH
                } else {
                    size::FORM_CONTROL_WIDTH
                },
            );
            if r.has_focus() && escape {
                buf = name.clone();
                r.surrender_focus();
            } else if r.lost_focus() {
                let trimmed = buf.trim();
                let next = if trimmed.is_empty() {
                    "Untitled network"
                } else {
                    trimmed
                };
                self.store.update_meta_name(next);
                buf = self.store.config().meta.name.clone();
            }
            self.name_edit = Some(buf);
            if let Some(v) = self
                .store
                .active_variant()
                .and_then(|v| self.store.variant(v))
            {
                let text = format!("Variant: {}", v.name);
                if c::button(
                    ui,
                    ButtonKind::Ghost,
                    ControlSize::Xs,
                    Some(Icon::Stack),
                    &text,
                )
                .on_hover_text("Editing a simulation variant — Ctrl+K to switch")
                .clicked()
                {
                    self.store.set_show_command_palette(true);
                }
            }
            ui.add_space(space::S03);
            if icon_button(ui, Icon::New, "New: a new model").clicked() {
                self.new_model = Some(NewModelState::default());
            }
            if icon_button(ui, Icon::Open, "Load: open a model (.fn)").clicked() {
                self.open_dialog(DialogFor::OpenModel, FileRequest::OpenModel);
            }
            if icon_button(ui, Icon::Save, "Save: save the model (.fn) — Ctrl/Cmd+S").clicked() {
                self.save();
            }
            let can_undo = self.store.can_undo();
            if icon_button_state(ui, Icon::Undo, "Undo (Ctrl/Cmd+Z)", can_undo).clicked() {
                self.store.undo();
            }
            let can_redo = self.store.can_redo();
            if icon_button_state(ui, Icon::Redo, "Redo (Ctrl/Cmd+Shift+Z)", can_redo).clicked() {
                self.store.redo();
            }
            ui.add_space(space::S03);
            let r = icon_text_menu(ui, Icon::Examples, "Examples", |ui| {
                for (group, list) in example_groups() {
                    ui.label(theme::text(&font::LABEL, group, color::TEXT_HELPER));
                    for e in list {
                        if ui.button(&e.name).clicked() {
                            self.request(PendingAction::LoadExample(e.name.clone()));
                            ui.close();
                        }
                    }
                }
            });
            r.on_hover_text("Examples: open a shipped model");
            // The right end, laid out from the right: the help icons, then
            // the run controls (in reverse).
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = space::S02;
                if icon_button(
                    ui,
                    Icon::Info,
                    "About OpenFLUME — version, license and credits",
                )
                .clicked()
                {
                    self.about_open = true;
                }
                if icon_button(ui, Icon::Docs, "Docs — open the documentation site").clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab("https://openflume.github.io/"));
                }
                if icon_button(
                    ui,
                    Icon::Commands,
                    "Commands — command palette (Cmd/Ctrl+K)",
                )
                .clicked()
                {
                    self.store.set_show_command_palette(true);
                }
                ui.add_space(space::S03);
                self.run_controls(ui);
            });
        });
    }

    /// The status bar (the IDE pattern; see the spec): the run state (and what
    /// clicking it does), the issues count, fluid · mode on the left; the save
    /// state and the unit preset on the right.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let busy = self.run_is_busy() || self.sweep_is_running();
        let step = next_step(self.store.config(), self.validation.issues(), busy);
        let blocked = {
            let r = self.store.results();
            (r.run_status == RunStatus::Error)
                .then(|| r.validation_errors.first().cloned())
                .flatten()
        };
        let pill = status_pill(
            &step,
            self.run_state(),
            self.store.result_stale(),
            blocked.as_deref(),
            self.run_refused,
        );
        let (tone, icon) = match pill.tone {
            PillTone::Danger => (color::TEXT_ERROR, Icon::Error),
            PillTone::Info => (color::LINK_PRIMARY, Icon::Clock),
            PillTone::Warn => (color::SUPPORT_WARNING, Icon::Warning),
            PillTone::Ok => (color::SUPPORT_SUCCESS, Icon::Ok),
            PillTone::Muted => (color::TEXT_SECONDARY, Icon::Info),
        };
        let issues = self.validation.issues().len();
        let config = self.store.config();
        let fluid = crate::state::fluids_ui::fluid_spec_label(&config.fluid);
        let mode = match config.settings.mode {
            openflume_core::schema::SolveMode::Steady => "steady",
            openflume_core::schema::SolveMode::Transient => "transient",
        };
        c::row(ui, size::CONTROL_XS, |ui| {
            ui.spacing_mut().item_spacing.x = space::S03;
            let text = if pill.stale {
                format!("{} · stale", pill.text)
            } else {
                pill.text.clone()
            };
            let r = c::status_button(ui, Some(icon), &text, tone);
            relabel(
                &r,
                egui::Role::Button,
                &format!("Status: {}", pill.text),
                None,
            );
            let tip = match &pill.action {
                NextAction::Run => "Run the model (Ctrl/Cmd+Enter)",
                NextAction::ShowParts => "Show the Parts panel",
                NextAction::Select(_) => "Select the element concerned",
                NextAction::ShowIssues => "List the issues to fix",
                NextAction::None => "The last run's outcome",
            };
            if r.on_hover_text(tip).clicked() {
                let ctx = ui.ctx().clone();
                self.apply_next_action(&ctx, pill.action);
            }
            let issues_text = match issues {
                1 => "1 issue".to_string(),
                n => format!("{n} issues"),
            };
            let issue_tone = if issues == 0 {
                color::TEXT_SECONDARY
            } else {
                color::SUPPORT_WARNING
            };
            if c::status_button(ui, Some(Icon::Warning), &issues_text, issue_tone)
                .on_hover_text(
                    "Model issues: what the live check of the model found (a run's findings \
                     are in the results dock)",
                )
                .clicked()
            {
                self.issues_open = true;
            }
            if c::status_button(
                ui,
                Some(Icon::Drop),
                &format!("{fluid} · {mode}"),
                color::TEXT_SECONDARY,
            )
            .on_hover_text("Fluid and mode: open Setup → Fluids")
            .clicked()
            {
                self.store
                    .set_settings_tab(crate::state::workspace::SettingsTab::Fluids);
                self.store.set_active_tab(AppTab::Config);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = space::S03;
                let preset = active_unit_preset(&self.store.prefs.units);
                let units = egui::Button::new(theme::text(
                    &font::LABEL,
                    format!("Units: {preset}"),
                    color::TEXT_SECONDARY,
                ))
                .frame_when_inactive(false);
                let (r, _) = egui::containers::menu::MenuButton::from_button(units).ui(ui, |ui| {
                    for p in PRESET_NAMES {
                        if ui.selectable_label(preset == p, p).clicked() {
                            self.store.set_unit_preset(p);
                            ui.close();
                        }
                    }
                    if preset == "Custom" {
                        ui.add_enabled(false, egui::Button::new("Custom"));
                    }
                    ui.separator();
                    if ui.button("Units in Setup…").clicked() {
                        self.store
                            .set_settings_tab(crate::state::workspace::SettingsTab::Units);
                        self.store.set_active_tab(AppTab::Config);
                        ui.close();
                    }
                });
                relabel(&r, egui::Role::ComboBox, &format!("Units: {preset}"), None);
                r.on_hover_text("Display units: pick a preset");
                if let Some(e) = self.store.persist_error() {
                    c::status_item(ui, Some(Icon::Error), "autosave failed", color::TEXT_ERROR)
                        .on_hover_text(e);
                } else if self.store.dirty() {
                    c::status_item(ui, None, "● Unsaved changes", color::TEXT_SECONDARY)
                        .on_hover_text("Save with Ctrl/Cmd+S");
                } else {
                    c::status_item(ui, None, "Saved", color::TEXT_HELPER);
                }
            });
        });
    }

    /// The unreadable-autosave notice: what happened, a download of the
    /// original text, and the dismissal that resumes autosave.
    fn autosave_recovery_banner(&mut self, ui: &mut egui::Ui) {
        let Some(recovery) = self.store.autosave_recovery() else {
            return;
        };
        let lines = recovery.banner_lines(self.store.autosave_held());
        let (title, body) = match lines.split_first() {
            Some((t, rest)) => (t.clone(), rest.join(" ")),
            None => (String::new(), String::new()),
        };
        c::inline_notification(
            ui,
            NotificationKind::Warning,
            &title,
            (!body.is_empty()).then_some(body.as_str()),
            None,
        );
        ui.add_space(space::S02);
        let (mut download, mut dismiss) = (false, false);
        ui.horizontal_wrapped(|ui| {
            download = icon_text_button(ui, Icon::Download, "Download original autosave").clicked();
            dismiss = icon_text_button(ui, Icon::Close, "Dismiss and resume autosave").clicked();
        });
        if download && let Some(raw) = self.store.autosave_recovery().map(|r| r.raw.clone()) {
            self.save_text(
                AfterSave::Nothing,
                "openflume-unreadable-autosave.json".into(),
                raw,
                "JSON",
                "json",
            );
        }
        if dismiss {
            self.store.dismiss_autosave_recovery();
        }
    }

    /// The health pill's run state from the results store.
    fn run_state(&self) -> RunState {
        let r = self.store.results();
        match r.run_status {
            RunStatus::Running => RunState::Running,
            RunStatus::Cancelled => RunState::Cancelled,
            RunStatus::Done => match r.result.as_deref() {
                Some(crate::state::solve::SolveOutput::Steady(s)) => RunState::Done {
                    converged: s.converged,
                    count: s.iterations as usize,
                    residual: Some(s.residual),
                    transient: false,
                },
                Some(crate::state::solve::SolveOutput::Transient(t)) => RunState::Done {
                    converged: t.converged,
                    count: t.times.len(),
                    residual: None,
                    transient: true,
                },
                None => RunState::Idle,
            },
            RunStatus::Idle | RunStatus::Error => RunState::Idle,
        }
    }

    /// Run / Cancel and the progress readout, added right to left (the
    /// toolbar's right end).
    fn run_controls(&mut self, ui: &mut egui::Ui) {
        if self.run_is_busy() {
            match self.store.results().run_progress.clone() {
                Some(ProgressPayload::Transient {
                    time, end_time, dt, ..
                }) => {
                    let frac = if end_time > 0.0 {
                        (time / end_time).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let dt_text = dt
                        .map(|d| format!(" · dt = {} s", crate::state::format::format_sig(d, 3)))
                        .unwrap_or_default();
                    ui.add(
                        egui::ProgressBar::new(frac as f32)
                            .desired_width(size::FORM_CONTROL_WIDTH)
                            .desired_height(size::CONTROL_XS)
                            .corner_radius(radius::CONTROL)
                            .text(theme::text(
                                &font::LABEL,
                                format!(
                                    "t = {} s / {} s{dt_text}",
                                    crate::state::format::format_sig(time, 4),
                                    crate::state::format::format_sig(end_time, 4)
                                ),
                                color::TEXT_PRIMARY,
                            )),
                    );
                }
                Some(ProgressPayload::Steady {
                    iteration,
                    residual,
                }) => {
                    ui.label(theme::text(
                        &font::LABEL,
                        format!(
                            "Iter {iteration} · residual {}",
                            crate::state::js_fmt::to_exponential(residual, 2)
                        ),
                        color::TEXT_SECONDARY,
                    ));
                }
                None => {}
            }
            if icon_text_button_kind(ui, ButtonKind::DangerGhost, Icon::Stop, "Cancel")
                .on_hover_text("Stop the solve (partial results are kept)")
                .clicked()
            {
                self.cancel_run();
            }
            c::button_enabled(
                ui,
                ButtonKind::Primary,
                ControlSize::Xs,
                Some(Icon::Clock),
                "Running…",
                false,
            );
        } else if self.sweep_is_running() {
            // A running sweep holds the shared solver: manual Run is locked out.
            c::button_enabled(
                ui,
                ButtonKind::Primary,
                ControlSize::Xs,
                Some(Icon::Play),
                "Run",
                false,
            )
            .on_disabled_hover_text(
                "A parameter sweep is running. Manual Run is paused (see the Sweep tab)",
            );
        } else if icon_text_button_kind(ui, ButtonKind::Primary, Icon::Play, "Run")
            .on_hover_text(if is_authored(self.store.config()) {
                "Solve the model (steady or transient, per Setup)"
            } else {
                "Nothing to solve. Add a part first"
            })
            .clicked()
        {
            let ctx = ui.ctx().clone();
            self.start_run(&ctx);
        }
    }

    /// The editor tabs (Model, open subnetworks, Setup, Sweep, Results):
    /// `components::tab`, SM tall on `layer-01`.
    fn tabs(&mut self, ui: &mut egui::Ui) {
        // A narrow strip (a small window with both docks open) drops the
        // icons and the roomy padding before a tab is cut off.
        let narrow = ui.available_width() < TABS_COMPACT_BELOW;
        let (pad, with_icon) = if narrow {
            (ControlSize::Xs, false)
        } else {
            (ControlSize::Sm, true)
        };
        let ic = |i: Icon| with_icon.then_some(i);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let editor_active = self.store.view.active_tab == AppTab::Editor
                && self.store.view.active_group_tab.is_none();
            if c::tab_sized(ui, editor_active, ic(Icon::Tree), "Model", pad).clicked() {
                self.store.set_active_tab(AppTab::Editor);
            }
            let tabs: Vec<String> = self.store.view.open_group_tabs.clone();
            for gid in tabs {
                let label = self
                    .store
                    .config()
                    .groups
                    .iter()
                    .flatten()
                    .find(|g| g.id == gid)
                    .map_or(gid.clone(), |g| g.label.clone());
                let active = self.store.view.active_tab == AppTab::Editor
                    && self.store.view.active_group_tab.as_deref() == Some(gid.as_str());
                ui.push_id(("group-tab", &gid), |ui| {
                    if c::tab_sized(ui, active, None, &label, pad).clicked() {
                        self.store.set_active_group_tab(Some(gid.clone()));
                        self.store.view.active_tab = AppTab::Editor;
                    }
                    if icon_button_small(ui, Icon::Close, "Close subnetwork tab").clicked() {
                        self.store.close_group_tab(&gid);
                    }
                });
            }
            for (tab, icon) in [
                (AppTab::Config, Icon::Sliders),
                (AppTab::Sweep, Icon::ChartBars),
                (AppTab::Results, Icon::Chart),
            ] {
                if c::tab_sized(
                    ui,
                    self.store.view.active_tab == tab,
                    ic(icon),
                    tab.label(),
                    pad,
                )
                .clicked()
                {
                    self.store.set_active_tab(tab);
                }
            }
        });
    }

    fn results_action(&mut self, action: ResultsAction) {
        match action {
            ResultsAction::Export {
                name,
                text,
                filter,
                ext,
            } => self.save_text(AfterSave::Nothing, name, text, filter, ext),
            ResultsAction::Locate(sel) => self.store.jump_to(sel),
            ResultsAction::DiscardRun(id) => self.request(PendingAction::DiscardRun(id)),
            ResultsAction::DiscardAll => self.request(PendingAction::DiscardAllRuns),
            ResultsAction::OpenSweepJob(id) => {
                self.sweep_ui.select_job(&id);
                self.store.set_active_tab(AppTab::Sweep);
            }
        }
    }

    /// The left dock: the Parts / Outline switch and the chosen tab.
    fn left_dock(
        &mut self,
        ui: &mut egui::Ui,
        left_tab: LeftTab,
        issues: &[String],
        requests: &mut Vec<CanvasRequest>,
        outline_actions: &mut Vec<ResultsAction>,
    ) {
        // A fifth of the window on small screens, never more than 250 px
        // by default (the user's own resize is remembered by egui).
        let outline_width =
            (ui.ctx().content_rect().width() * 0.2).clamp(LEFT_DOCK_MIN, LEFT_DOCK_DEFAULT_MAX);
        egui::Panel::left("outline")
            .frame(theme::dock_frame())
            .default_size(outline_width)
            .size_range(LEFT_DOCK_MIN..=LEFT_DOCK_MAX)
            .show(ui, |ui| {
                // Long names truncate instead of widening the dock.
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                // The tool-window header: the Parts / Outline switch and
                // the hide action.
                c::row(ui, size::CONTROL_SM, |ui| {
                    let mut t = left_tab;
                    if c::segmented(
                        ui,
                        &mut t,
                        &[(LeftTab::Parts, "Parts"), (LeftTab::Outline, "Outline")],
                    )
                    .is_some()
                    {
                        self.left_tab = Some(t);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, Icon::Sidebar, "Hide panel (Ctrl/Cmd+\\)").clicked() {
                            self.outline_open = false;
                        }
                    });
                });
                ui.add_space(space::S02);
                match left_tab {
                    LeftTab::Parts => {
                        super::parts::show(ui, &mut self.store, &mut self.canvas, requests)
                    }
                    LeftTab::Outline => {
                        let sweeps: Vec<outline::SweepRow> = self
                            .sweep
                            .as_ref()
                            .map(|s| s.jobs().iter().map(outline::SweepRow::of).collect())
                            .unwrap_or_default();
                        *outline_actions =
                            outline::show(ui, &mut self.store, &mut self.outline, issues, &sweeps);
                    }
                }
            });
    }

    /// Per-frame bookkeeping before anything is drawn: startup, the solver,
    /// file-dialog answers, live validation and the shortcuts.
    fn frame_start(&mut self, ctx: &egui::Context) {
        if !self.library_loaded {
            self.refresh_library();
        }
        if !self.startup_done {
            self.startup();
        }
        if self.run_refused && is_authored(self.store.config()) {
            self.run_refused = false;
        }
        if std::mem::take(&mut self.run_requested_for_tests) {
            self.start_run(ctx);
        }
        self.ensure_controller(ctx);
        // After the first frame has painted, so the page shows before the
        // worker's wasm download competes with it.
        if !self.solver_prewarmed && self.frames >= 2 {
            self.solver_prewarmed = true;
            if let Some(run) = self.run.as_mut() {
                run.prewarm();
            }
        }
        if let Some(run) = self.run.as_mut() {
            run.poll(&mut self.store);
        }
        if let (Some(sweep), Some(run)) = (self.sweep.as_mut(), self.run.as_mut()) {
            sweep.poll(run.runner_mut());
        }
        if self.run_is_busy() || self.sweep_is_running() {
            // The backend wakes the UI on every event; this is the safety net.
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // The answer of a file dialog opened in an earlier frame.
        self.dialogs.set_wake(ctx);
        if let Some((purpose, reply)) = self.dialogs.poll() {
            self.dialog_answered(purpose, reply);
        }
        self.poll_cli_tool();
        self.open_handed_files(ctx);

        // Live validation (debounced 300 ms).
        match self
            .validation
            .tick(self.now_ms(), self.store.revision(), self.store.config())
        {
            Poll::Pending(ms) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(ms.ceil() as u64 + 5))
            }
            Poll::Idle | Poll::Updated => {}
        }
        self.shortcuts(ctx);
    }

    /// The inspector dock (right) for the current selection.
    fn inspector_dock(
        &mut self,
        ui: &mut egui::Ui,
        config: &NetworkConfig,
        prefs: &crate::state::units::UnitPreferences,
        catalog: &FormulaCatalog,
    ) {
        egui::Panel::right("inspector")
            .frame(theme::dock_frame())
            // A small window opens it narrower, so the canvas column
            // keeps room for its tabs and header.
            .default_size(
                self.inspector_width
                    .min(ui.ctx().content_rect().width() * INSPECTOR_SHARE_SMALL)
                    .max(INSPECTOR_MIN),
            )
            .size_range(INSPECTOR_MIN..=INSPECTOR_MAX)
            .resizable(true)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                self.inspector_width = ui.available_width();
                let fc = FieldCtx {
                    config,
                    prefs,
                    catalog,
                };
                let inventory = self
                    .store
                    .results()
                    .result
                    .as_ref()
                    .map(|r| self.inspector_inventory.get(&self.store.config_arc(), r));
                inspector::show(ui, &mut self.store, &fc, inventory.as_deref());
            });
    }

    /// Act on what the canvas and the Parts panel asked for this frame.
    fn canvas_requests(&mut self, ctx: &egui::Context, requests: Vec<CanvasRequest>) {
        for r in requests {
            match r {
                CanvasRequest::Repeat => self.repeat = Some(RepeatDialogState::open(&self.store)),
                CanvasRequest::Split(id) => self.split = Some(SplitDialogState::open(&id)),
                CanvasRequest::TextView => self.model_view = Some(ModelView::Text),
                CanvasRequest::TableView => self.model_view = Some(ModelView::Table),
                CanvasRequest::NewComponent(connection) => {
                    self.component_editor = Some(ComponentEditorState::new(connection))
                }
                CanvasRequest::RefreshLibrary => self.refresh_library(),
                CanvasRequest::LibraryWindow => self.library_open = true,
                CanvasRequest::ShowParts => self.show_parts(),
                CanvasRequest::Run => self.apply_next_action(ctx, NextAction::Run),
                CanvasRequest::LoadExample(name) => self.request(PendingAction::LoadExample(name)),
                CanvasRequest::NewTemplate(id) => self.request(PendingAction::NewTemplate(id)),
                CanvasRequest::ShowIssues => self.issues_open = true,
            }
        }
    }

    /// The dialogs, windows and palette drawn over the panels.
    fn modal_layers(&mut self, ctx: &egui::Context, issues: &[String]) {
        if let Some(c) = self.confirm.clone()
            && let Some(accepted) = dialogs::confirm(ctx, &c)
        {
            self.resolve_confirm(accepted);
        }
        if let Some(st) = &mut self.new_model {
            match dialogs::new_model(ctx, st) {
                NewModelOutcome::Open => {}
                NewModelOutcome::Cancel => self.new_model = None,
                NewModelOutcome::Accept(action) => {
                    self.new_model = None;
                    self.request(action);
                }
            }
        }
        if let Some(st) = &mut self.repeat
            && !dialogs::repeat(ctx, &mut self.store, st)
        {
            self.repeat = None;
        }
        if let Some(st) = &mut self.split
            && !dialogs::split(ctx, &mut self.store, st)
        {
            self.split = None;
        }
        if self.store.view.new_tank.is_some() {
            dialogs::new_tank(ctx, &mut self.store);
        }
        if let Some(mut st) = self.component_editor.take() {
            match library::component_editor(ctx, &mut st, self.store.library()) {
                EditorOutcome::Open => self.component_editor = Some(st),
                EditorOutcome::Cancel => {}
                EditorOutcome::Create { stem, key, source } => {
                    match self.create_component(&stem, &key, &source, st.connection.clone()) {
                        Ok(()) => {}
                        Err(e) => {
                            st.save_error = Some(e);
                            self.component_editor = Some(st);
                        }
                    }
                }
            }
        }
        if self.library_open {
            let mut open = true;
            let notice = self.library_notice.clone();
            match library::library_window(ctx, &mut open, self.store.library(), notice.as_deref()) {
                Some(LibraryAction::Refresh) => {
                    self.library_notice = None;
                    self.refresh_library();
                }
                Some(LibraryAction::Import) => {
                    self.open_dialog(DialogFor::ImportComponents, FileRequest::ImportComponents)
                }
                Some(LibraryAction::New) => {
                    self.component_editor = Some(ComponentEditorState::new(None))
                }
                Some(LibraryAction::ChooseFolder) => {
                    self.open_dialog(DialogFor::LibraryFolder, FileRequest::LibraryFolder)
                }
                Some(LibraryAction::Remove(path)) => {
                    remove_stored_component(self.store.storage(), &path);
                    self.refresh_library();
                }
                None => {}
            }
            self.library_open = open;
        }
        if self.issues_open && dialogs::issues(ctx, &mut self.store, issues) {
            self.issues_open = false;
        }
        if self.about_open {
            match dialogs::about(ctx) {
                AboutOutcome::Open => {}
                AboutOutcome::Close => self.about_open = false,
                AboutOutcome::CliTool(action) => {
                    self.about_open = false;
                    self.cli_tool(ctx, action);
                }
            }
        }
        let mut table_csv = None;
        if let Some(view) = self.model_view
            && !model_views::show(
                ctx,
                &mut self.store,
                view,
                &mut self.text_view,
                &mut self.table_state,
                &mut table_csv,
            )
        {
            self.model_view = None;
        }
        if let Some((name, text)) = table_csv {
            self.save_text(AfterSave::Nothing, name, text, "CSV", "csv");
        }
        let busy = self.run_is_busy() || self.sweep_is_running();
        match palette::show(ctx, &mut self.store, &mut self.palette, busy) {
            PaletteOutcome::None => {}
            PaletteOutcome::Run => self.start_run(ctx),
            PaletteOutcome::CancelRun => self.cancel_run(),
            PaletteOutcome::SearchParts => {
                self.outline_open = true;
                self.left_tab = Some(LeftTab::Parts);
                self.canvas.parts.focus_search = true;
            }
            PaletteOutcome::FitView => self.canvas.refit = true,
            PaletteOutcome::OpenSpecimen => self.specimen = Some(Default::default()),
            PaletteOutcome::CliTool(action) => self.cli_tool(ctx, action),
        }
        if let Some(sp) = self.specimen.as_mut()
            && !super::specimen::window(ctx, sp)
        {
            self.specimen = None;
        }
    }
}

impl eframe::App for StudioApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.frames += 1;
        if self.frames == 1 {
            // egui installs fonts at the start of the next pass, and the
            // headings name the semibold family: draw from the next frame.
            theme::apply(ctx);
            ctx.request_repaint();
            return;
        }
        self.frame_start(ctx);

        let catalog = self.formula_catalog();
        let config = self.store.config_arc();
        let prefs = self.store.prefs.units.clone();
        let issues = self.validation.shared_issues();

        egui::Panel::top("toolbar")
            .frame(theme::bar_frame(color::LAYER_01))
            // Regions of one level meet at a lit edge (`ui::surface`), not a
            // line; only the side docks keep iOS's split-view divider.
            .show_separator_line(false)
            .show(ui, |ui| self.toolbar(ui));

        if !self.banner.is_empty() {
            egui::Panel::top("banner")
                .frame(theme::notice_frame())
                .show(ui, |ui| {
                    let mut dismiss = false;
                    let last = self.banner.len() - 1;
                    for (i, msg) in self.banner.iter().enumerate() {
                        let action = (i == last).then_some("Dismiss");
                        if c::inline_notification(ui, NotificationKind::Error, msg, None, action)
                            .is_some_and(|r| r.clicked())
                        {
                            dismiss = true;
                        }
                    }
                    if dismiss {
                        self.banner.clear();
                    }
                });
        }

        if self.store.autosave_recovery().is_some() {
            egui::Panel::top("autosave-recovery")
                .frame(theme::notice_frame())
                .show(ui, |ui| self.autosave_recovery_banner(ui));
        }

        egui::Panel::bottom("status-bar")
            .frame(theme::bar_frame(color::LAYER_01))
            .show_separator_line(false)
            .exact_size(size::CONTROL_XS)
            .show(ui, |ui| self.status_bar(ui));

        let tab = self.store.view.active_tab;
        let mut outline_actions: Vec<ResultsAction> = Vec::new();
        let mut requests: Vec<CanvasRequest> = Vec::new();
        let left_tab = *self.left_tab.get_or_insert_with(|| {
            if is_authored(self.store.config()) {
                LeftTab::Outline
            } else {
                LeftTab::Parts
            }
        });
        if self.outline_open {
            self.left_dock(ui, left_tab, &issues, &mut requests, &mut outline_actions);
        }
        let show_inspector = show_canvas_sidebars(tab) && !self.store.selection().is_none();
        if show_inspector {
            self.inspector_dock(ui, &config, &prefs, &catalog);
        }

        let mut results_actions: Vec<ResultsAction> = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(color::BACKGROUND))
            .show(ui, |ui| {
                egui::Panel::top("tabs")
                    .frame(egui::Frame::new().fill(color::LAYER_01))
                    .exact_size(size::CONTROL_SM)
                    .show_separator_line(false)
                    .show(ui, |ui| self.tabs(ui));
                match self.store.view.active_tab {
                    AppTab::Editor => {
                        // The results dock takes the bottom of the Model tab.
                        results_actions = results::dock(ui, &mut self.store, &mut self.results_ui);
                        let group = self.store.view.active_group_tab.clone();
                        let busy = self.run_is_busy() || self.sweep_is_running();
                        canvas::show(
                            ui,
                            &mut self.store,
                            &mut self.canvas,
                            group.as_deref(),
                            &issues,
                            busy,
                            &mut requests,
                        );
                    }
                    AppTab::Config => setup::show(ui, &mut self.store),
                    AppTab::Sweep => {
                        if let (Some(sw), Some(run)) = (self.sweep.as_mut(), self.run.as_mut()) {
                            let manual_busy = self.store.results().run_status == RunStatus::Running;
                            results_actions = sweep::show(
                                ui,
                                &mut self.store,
                                sw,
                                run.runner_mut(),
                                &mut self.sweep_ui,
                                manual_busy,
                            );
                        }
                    }
                    AppTab::Results => {
                        results_actions = results::show(ui, &mut self.store, &mut self.results_ui)
                    }
                }
            });
        for a in outline_actions.into_iter().chain(results_actions) {
            self.results_action(a);
        }
        self.canvas_requests(ctx, requests);

        self.modal_layers(ctx, &issues);
        // Last: the edge light of every surface painted this frame.
        self.edge_light.light_edges(ctx);
    }
}
