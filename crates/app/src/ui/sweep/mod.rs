//! The Sweep workspace tab (port of `SweepPanel.tsx`): a definition card (target
//! picker with search, the value editor — a start / end / count range for a
//! numeric target, an option checklist for a categorical one — validation
//! banners, Create / Run Sweep / New sweep), a busy note, and the session's job
//! cards (status, staleness, Start / Cancel / Rerun / Discard / Export CSV, the
//! live progress line, the per-variant table with diary and Promote, and the
//! summary chart).
//!
//! Everything this panel decides lives in `state::sweep` (the job store, the
//! policy functions); the panel only paints and forwards clicks.  Isolation is
//! the store's: creating or running a sweep only READS the document, and the
//! single bridge back is Promote.

mod chart;
mod jobs;

use egui::{RichText, Ui};

use super::results::ResultsAction;
use super::results::widgets::banner;
use super::theme;
use crate::state::format::format_sig;
use crate::state::selection::Selection;
use crate::state::solver_runner::SolverRunner;
use crate::state::store::Store;
use crate::state::sweep::ui_policy::{
    DEFAULT_SWEEP_COUNT, SweepOptionValidity, check_sweep_options, default_option_selection,
    default_sweep_range, filter_sweep_targets, format_sweep_value, group_sweep_targets,
    parse_count_input, parse_sweep_number, preselect_target, target_key, toggle_option_id,
};
use crate::state::sweep::{
    CreateOptions, SWEEP_MAX_VARIANTS, SweepDefinition, SweepStore, SweepTargetDescriptor,
    SweepValidation, SweepValue, list_sweep_targets, validate_sweep_definition,
};
use crate::state::units::format_number;
use crate::ui::components::ButtonKind;
use crate::ui::icons::{Icon, icon_text_button, icon_text_button_kind};
use crate::ui::tokens::space;

pub use chart::Metric;

/// Everything the panel remembers between frames (session state, never saved).
pub struct SweepUi {
    query: String,
    selected_key: String,
    start_raw: String,
    end_raw: String,
    count_raw: String,
    start_val: Option<f64>,
    end_val: Option<f64>,
    count_val: Option<f64>,
    /// Chosen option ids for a categorical target, in click order.
    option_ids: Vec<String>,
    notice: Option<String>,
    selected_job: Option<String>,
    /// True once the user edits anything; stops selection-follow preselection
    /// from clobbering their form.
    touched: bool,
    metric: Metric,
    /// The diary window: (job id, variant index).
    diary: Option<(String, usize)>,
    diary_expanded: bool,
    cache: Cache,
}

#[derive(Default)]
struct Cache {
    /// `(revision, active variant)` the caches below were computed for.
    key: Option<(u64, Option<String>)>,
    targets: Vec<SweepTargetDescriptor>,
    live_hash: String,
    /// `(target key, per-option validity)`.
    option_validity: Option<(String, Vec<SweepOptionValidity>)>,
    /// `(definition, validation)`.
    validation: Option<(SweepDefinition, SweepValidation)>,
}

impl Default for SweepUi {
    fn default() -> Self {
        SweepUi {
            query: String::new(),
            selected_key: String::new(),
            start_raw: String::new(),
            end_raw: String::new(),
            count_raw: DEFAULT_SWEEP_COUNT.to_string(),
            start_val: None,
            end_val: None,
            count_val: Some(DEFAULT_SWEEP_COUNT as f64),
            option_ids: Vec::new(),
            notice: None,
            selected_job: None,
            touched: false,
            metric: Metric::default(),
            diary: None,
            diary_expanded: false,
            cache: Cache::default(),
        }
    }
}

impl SweepUi {
    /// The job whose variant table is open.
    pub fn selected_job(&self) -> Option<&str> {
        self.selected_job.as_deref()
    }

    /// Open a job's variant table (the outline's Sweeps rows).
    pub fn select_job(&mut self, id: &str) {
        self.selected_job = Some(id.to_string());
    }

    /// Test hook: the target key currently chosen in the picker.
    pub fn selected_target_key(&self) -> &str {
        &self.selected_key
    }

    /// Test hook: choose a target by its human label (as the picker would).
    pub fn choose_target_for_tests(&mut self, store: &Store, label: &str) -> bool {
        self.refresh_cache(store);
        let Some(d) = self
            .cache
            .targets
            .iter()
            .find(|d| d.label() == label)
            .cloned()
        else {
            return false;
        };
        self.touched = true;
        self.apply_descriptor(store, &d);
        true
    }

    /// Test hook: set the range inputs as if typed and committed.
    pub fn set_range_for_tests(&mut self, start: f64, end: f64, count: f64) {
        self.touched = true;
        self.start_raw = format_number(start);
        self.end_raw = format_number(end);
        self.count_raw = format_number(count);
        self.start_val = Some(start);
        self.end_val = Some(end);
        self.count_val = Some(count);
    }

    /// The definition the form currently describes, if complete.
    pub fn definition(&self) -> Option<SweepDefinition> {
        let d = self
            .cache
            .targets
            .iter()
            .find(|d| target_key(d.target()) == self.selected_key)?;
        match d {
            SweepTargetDescriptor::Options(d) => (!self.option_ids.is_empty()).then(|| {
                SweepDefinition::Options(crate::state::sweep::OptionSweepDefinition {
                    target: d.target.clone(),
                    option_ids: self.option_ids.clone(),
                })
            }),
            SweepTargetDescriptor::Numeric(d) => Some(SweepDefinition::range(
                d.target.clone(),
                self.start_val?,
                self.end_val?,
                self.count_val?,
            )),
        }
    }

    /// Create the job for the current form (and start it), as the buttons do.
    /// Returns the notice, if the attempt was refused.
    pub fn submit(
        &mut self,
        store: &Store,
        sweep: &mut SweepStore,
        runner: &mut SolverRunner,
        run: bool,
    ) -> Option<String> {
        self.handle_create(store, sweep, runner, run);
        self.notice.clone()
    }

    fn refresh_cache(&mut self, store: &Store) {
        let key = (store.revision(), store.active_variant().map(str::to_string));
        if self.cache.key.as_ref() == Some(&key) {
            return;
        }
        self.cache = Cache {
            key: Some(key),
            targets: list_sweep_targets(store.config()),
            live_hash: crate::state::provenance::config_hash(store.config()),
            option_validity: None,
            validation: None,
        };
    }

    fn apply_descriptor(&mut self, store: &Store, d: &SweepTargetDescriptor) {
        self.selected_key = target_key(d.target());
        self.notice = None;
        match d {
            SweepTargetDescriptor::Options(d) => {
                self.option_ids = default_option_selection(store.config(), d);
            }
            SweepTargetDescriptor::Numeric(d) => {
                let r = default_sweep_range(d);
                self.start_raw = format_number(r.start);
                self.end_raw = format_number(r.end);
                self.count_raw = r.count.to_string();
                self.start_val = Some(r.start);
                self.end_val = Some(r.end);
                self.count_val = Some(r.count as f64);
            }
        }
    }

    /// Preselection: on first sight, or when the chosen target vanishes from the
    /// live config, preselect from the canvas selection (else the first target).
    /// While the form is untouched it follows selection changes.
    fn preselect(&mut self, store: &Store) {
        if self.cache.targets.is_empty() {
            return;
        }
        let selection = store.selection().clone();
        let current_key = self
            .cache
            .targets
            .iter()
            .find(|d| target_key(d.target()) == self.selected_key)
            .map(|d| target_key(d.target()));
        if let Some(cur) = current_key {
            if !self.touched
                && let Some(wanted) = preselect_target(&self.cache.targets, &selection).cloned()
                && target_key(wanted.target()) != cur
            {
                self.apply_descriptor(store, &wanted);
            }
            return;
        }
        let basis = if self.touched {
            Selection::None
        } else {
            selection
        };
        if let Some(d) = preselect_target(&self.cache.targets, &basis)
            .or_else(|| self.cache.targets.first())
            .cloned()
        {
            self.apply_descriptor(store, &d);
        }
    }

    fn handle_create(
        &mut self,
        store: &Store,
        sweep: &mut SweepStore,
        runner: &mut SolverRunner,
        run: bool,
    ) {
        self.notice = None;
        let descriptor = self
            .cache
            .targets
            .iter()
            .find(|d| target_key(d.target()) == self.selected_key)
            .cloned();
        let Some(definition) = self.definition() else {
            self.notice = Some(
                if descriptor.as_ref().is_some_and(|d| !d.is_numeric()) {
                    "Choose a target and select at least one option."
                } else {
                    "Choose a target and enter finite start/end values plus an integer count."
                }
                .into(),
            );
            return;
        };
        // Re-validate against the freshest document config at creation time.
        match validate_sweep_definition(store.config(), &definition) {
            SweepValidation::Err { errors } => {
                self.notice = Some(errors.join(" "));
                return;
            }
            SweepValidation::Ok {
                invalid_values,
                values,
                ..
            } if !invalid_values.is_empty() => {
                self.notice = Some(format!(
                    "{} of {} variant values fail model validation — {}",
                    invalid_values.len(),
                    values.len(),
                    if descriptor.is_some_and(|d| !d.is_numeric()) {
                        "deselect those options before creating the sweep."
                    } else {
                        "adjust the range before creating the sweep."
                    }
                ));
                return;
            }
            SweepValidation::Ok { .. } => {}
        }
        let job = match sweep.create_job(store, &definition, CreateOptions::default()) {
            Ok(j) => j,
            Err(e) => {
                self.notice = Some(e.to_string());
                return;
            }
        };
        self.selected_job = Some(job.id.clone());
        if run && let Err(reason) = sweep.start_job(runner, &job.id, store) {
            self.notice = Some(format!(
                "{reason} — the job was created; start it from its card below."
            ));
        }
    }

    fn handle_new_sweep(&mut self, store: &Store) {
        self.touched = false;
        self.notice = None;
        let selection = store.selection().clone();
        let pre = preselect_target(&self.cache.targets, &selection)
            .or_else(|| self.cache.targets.first())
            .cloned();
        match pre {
            Some(d) => self.apply_descriptor(store, &d),
            None => {
                self.selected_key.clear();
                self.start_raw.clear();
                self.end_raw.clear();
                self.count_raw = DEFAULT_SWEEP_COUNT.to_string();
                self.start_val = None;
                self.end_val = None;
                self.count_val = Some(DEFAULT_SWEEP_COUNT as f64);
                self.option_ids.clear();
            }
        }
    }
}

/// Paint the whole tab.  `manual_busy` is true while a manual run is active.
/// The frame of an error list on the Sweep page: a raised surface with
/// the error role's left bar (an inline error notification holding a list).
fn notice_frame() -> egui::Frame {
    use crate::ui::tokens::{color, radius, stroke};
    egui::Frame::new()
        .fill(color::LAYER_02)
        .stroke(stroke::border(color::SUPPORT_ERROR))
        .corner_radius(radius::SURFACE)
        .inner_margin(egui::Margin::symmetric(
            space::m(space::S04),
            space::m(space::S03),
        ))
}

/// The Sweep tab.  `runner` is the session's solver, lent for the frame.
pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    sweep: &mut SweepStore,
    runner: &mut SolverRunner,
    st: &mut SweepUi,
    manual_busy: bool,
) -> Vec<ResultsAction> {
    st.refresh_cache(store);
    st.preselect(store);
    let mut out = Vec::new();
    theme::tab_page(ui, "sweep", None, |ui| {
        definition_card(ui, store, sweep, runner, st, manual_busy);
        let sweep_running = sweep.is_running();
        let start_blocked = sweep_running || manual_busy;
        if start_blocked {
            banner(
                ui,
                if manual_busy {
                    "A manual run is active — sweeps can be defined and created now, but starting is blocked until it finishes."
                } else {
                    "A sweep is already running — cancel it or wait for completion before starting another."
                },
                theme::WARN,
            );
        }
        if let Some(n) = st.notice.clone() {
            banner(ui, &n, theme::DANGER);
        }
        jobs::show(ui, store, sweep, runner, st, start_blocked, &mut out);
    });
    jobs::diary_window(ui.ctx(), sweep, st, &mut out);
    out
}

fn definition_card(
    ui: &mut Ui,
    store: &mut Store,
    sweep: &mut SweepStore,
    runner: &mut SolverRunner,
    st: &mut SweepUi,
    manual_busy: bool,
) {
    banner(
        ui,
        "Parameter sweeps are session-only: jobs are never written to the model file or browser \
         storage, and creating or running a sweep never changes the model, its text, or undo \
         history. Promote a completed variant to keep its result as a saved variant and in run \
         history.",
        theme::INFO,
    );
    theme::card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new("Define a sweep").strong());
        ui.add_space(space::S02);
        if st.cache.targets.is_empty() {
            ui.label(
                RichText::new(
                    "No sweepable fields yet — add nodes, branches, conductors, or transient \
                         settings first.",
                )
                .color(theme::TEXT_3),
            );
            return;
        }
        target_picker(ui, store, st);
        ui.add_space(space::S02);
        let descriptor = st
            .cache
            .targets
            .iter()
            .find(|d| target_key(d.target()) == st.selected_key)
            .cloned();
        match &descriptor {
            Some(SweepTargetDescriptor::Options(d)) => option_picker(ui, store, st, d),
            Some(SweepTargetDescriptor::Numeric(d)) => range_inputs(ui, st, &d.unit),
            None => {}
        }

        // Advisory live validation (commit granularity, never per keystroke);
        // the authoritative gate re-validates at creation time.
        let definition = st.definition();
        let validation = definition.as_ref().map(|def| {
            if let Some((d, v)) = &st.cache.validation
                && d == def
            {
                return v.clone();
            }
            let v = validate_sweep_definition(store.config(), def);
            st.cache.validation = Some((def.clone(), v.clone()));
            v
        });
        let incomplete = definition.is_none();
        let (errors, invalid) = match &validation {
            Some(SweepValidation::Err { errors }) => (errors.clone(), Vec::new()),
            Some(SweepValidation::Ok { invalid_values, .. }) => {
                (Vec::new(), invalid_values.clone())
            }
            None => (Vec::new(), Vec::new()),
        };
        let can_submit = !incomplete && errors.is_empty() && invalid.is_empty();
        let start_blocked = sweep.is_running() || manual_busy;

        ui.add_space(space::S03);
        ui.horizontal(|ui| {
            let run = ui
                .add_enabled_ui(can_submit && !start_blocked, |ui| {
                    icon_text_button_kind(ui, ButtonKind::Primary, Icon::Play, "Run Sweep")
                })
                .inner
                .on_hover_text(if start_blocked {
                    "Blocked while another run is active"
                } else if !can_submit {
                    "Fix the definition errors below first"
                } else {
                    "Create the sweep and run all variants sequentially"
                });
            if run.clicked() {
                st.handle_create(store, sweep, runner, true);
            }
            if ui
                .add_enabled_ui(can_submit, |ui| icon_text_button(ui, Icon::Check, "Create"))
                .inner
                .on_hover_text(if can_submit {
                    "Create the sweep job without starting it"
                } else {
                    "Fix the definition errors below first"
                })
                .clicked()
            {
                st.handle_create(store, sweep, runner, false);
            }
            if icon_text_button(ui, Icon::Add, "New sweep")
                .on_hover_text("Reset the form to selection-based defaults")
                .clicked()
            {
                st.handle_new_sweep(store);
            }
        });
        ui.add_space(space::S02);
        hints(
            ui,
            st,
            descriptor.as_ref(),
            incomplete,
            &errors,
            &invalid,
            &validation,
        );
    });
    ui.add_space(space::S03);
}

fn target_picker(ui: &mut Ui, store: &Store, st: &mut SweepUi) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Filter targets").small().color(theme::TEXT_3));
        ui.add(
            egui::TextEdit::singleline(&mut st.query)
                .hint_text("Type to filter…")
                .desired_width(200.0),
        );
        ui.label(RichText::new("Sweep target").small().color(theme::TEXT_3));
        // The picker keeps the selected target visible even when the filter hides it.
        let mut shown = filter_sweep_targets(&st.cache.targets, &st.query);
        let selected = st
            .cache
            .targets
            .iter()
            .find(|d| target_key(d.target()) == st.selected_key);
        if let Some(sel) = selected
            && !shown
                .iter()
                .any(|d| target_key(d.target()) == st.selected_key)
        {
            shown.insert(0, sel);
        }
        let groups = group_sweep_targets(&shown);
        let selected_label = selected.map_or("—".to_string(), |d| d.label().to_string());
        let mut chosen: Option<SweepTargetDescriptor> = None;
        crate::ui::components::combo(
            ui,
            egui::ComboBox::from_id_salt("sweep-target")
                .selected_text(selected_label)
                .width(340.0)
                .height(380.0),
            |ui| {
                for g in &groups {
                    ui.label(RichText::new(g.label).small().strong().color(theme::TEXT_3));
                    for d in &g.targets {
                        let key = target_key(d.target());
                        if ui
                            .selectable_label(key == st.selected_key, d.label())
                            .clicked()
                        {
                            chosen = Some((*d).clone());
                        }
                    }
                }
            },
        );
        if let Some(d) = chosen {
            st.touched = true;
            st.apply_descriptor(store, &d);
        }
    });
}

/// Checklist for a categorical target: one row per option, the current choice
/// marked, and the validation reason inline on any option that cannot be solved
/// as things stand.  Unavailable options stay checkable: selecting one puts its
/// reason in the definition banner, which is how you learn what the comparison
/// needs.
fn option_picker(
    ui: &mut Ui,
    store: &Store,
    st: &mut SweepUi,
    d: &crate::state::sweep::OptionSweepDescriptor,
) {
    let key = target_key(&d.target);
    if st.cache.option_validity.as_ref().map(|(k, _)| k) != Some(&key) {
        st.cache.option_validity = Some((key, check_sweep_options(store.config(), d)));
    }
    let validity = st
        .cache
        .option_validity
        .as_ref()
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    ui.label(RichText::new("Options").small().color(theme::TEXT_3));
    for option in &d.options {
        let invalid = validity.iter().find(|v| v.id == option.id && !v.ok);
        let is_current = d.current_option_id.as_deref() == Some(option.id.as_str());
        ui.horizontal_wrapped(|ui| {
            let mut checked = st.option_ids.iter().any(|x| x == &option.id);
            if crate::ui::components::checkbox(ui, &mut checked, "").changed() {
                st.touched = true;
                st.option_ids = toggle_option_id(&st.option_ids, &option.id);
            }
            let label = if invalid.is_some() {
                RichText::new(&option.label).color(theme::WARN)
            } else {
                RichText::new(&option.label)
            };
            ui.label(label);
            if is_current {
                super::results::widgets::pill(ui, "current", theme::INFO);
            }
            if let Some(h) = invalid
                .and_then(|i| i.error.as_deref())
                .or(option.hint.as_deref())
            {
                ui.label(RichText::new(h).small().color(theme::TEXT_3));
            }
        });
    }
}

fn number_input(
    ui: &mut Ui,
    label: &str,
    unit: Option<&str>,
    raw: &mut String,
    value: &mut Option<f64>,
    parse: fn(&str) -> Option<f64>,
    touched: &mut bool,
) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(match unit {
                Some(u) if u != "-" => format!("{label} ({u})"),
                _ => label.to_string(),
            })
            .small()
            .color(theme::TEXT_3),
        );
        let invalid = !raw.trim().is_empty() && value.is_none();
        let r = ui.add(
            egui::TextEdit::singleline(raw)
                .desired_width(110.0)
                .text_color(if invalid {
                    theme::DANGER
                } else {
                    theme::TEXT_1
                }),
        );
        if r.changed() {
            *touched = true;
        }
        // Commit on blur / Enter, like the unit-aware fields.
        if r.lost_focus() {
            *value = parse(raw);
        }
    });
}

fn range_inputs(ui: &mut Ui, st: &mut SweepUi, unit: &str) {
    ui.horizontal(|ui| {
        let mut touched = st.touched;
        number_input(
            ui,
            "Start",
            Some(unit),
            &mut st.start_raw,
            &mut st.start_val,
            parse_sweep_number,
            &mut touched,
        );
        number_input(
            ui,
            "End",
            Some(unit),
            &mut st.end_raw,
            &mut st.end_val,
            parse_sweep_number,
            &mut touched,
        );
        number_input(
            ui,
            "Variants",
            None,
            &mut st.count_raw,
            &mut st.count_val,
            parse_count_input,
            &mut touched,
        );
        st.touched = touched;
    });
}

fn hints(
    ui: &mut Ui,
    st: &SweepUi,
    descriptor: Option<&SweepTargetDescriptor>,
    incomplete: bool,
    errors: &[String],
    invalid: &[crate::state::sweep::variants::InvalidSweepValue],
    validation: &Option<SweepValidation>,
) {
    let small = |ui: &mut Ui, text: String| {
        ui.label(RichText::new(text).small().color(theme::TEXT_3));
    };
    match descriptor {
        Some(SweepTargetDescriptor::Numeric(d)) => {
            let unit = if d.unit != "-" {
                format!(" {}", d.unit)
            } else {
                String::new()
            };
            let bounds = d.bounds.map_or(String::new(), |b| {
                let parts: Vec<String> = [
                    b.min.map(|m| format!("min {}", format_number(m))),
                    b.max.map(|m| format!("max {}", format_number(m))),
                ]
                .into_iter()
                .flatten()
                .collect();
                if parts.is_empty() {
                    String::new()
                } else {
                    format!(" · advisory {}", parts.join(", "))
                }
            });
            small(
                ui,
                format!(
                    "Current value {}{unit} · values are entered in {} (config-native SI) · \
                     linear spacing · 1–{SWEEP_MAX_VARIANTS} variants{bounds}; per-variant model \
                     validation is authoritative",
                    format_number(d.current_value),
                    if d.unit != "-" {
                        d.unit.as_str()
                    } else {
                        "raw config units"
                    }
                ),
            );
        }
        Some(SweepTargetDescriptor::Options(d)) => small(
            ui,
            format!(
                "{} of {} options selected · one variant per option, solved in the order shown · \
                 each variant changes only this field (and drops companion settings the choice \
                 makes invalid); per-variant model validation is authoritative",
                st.option_ids.len(),
                d.options.len()
            ),
        ),
        None => {}
    }
    if incomplete && descriptor.is_some() {
        small(
            ui,
            if descriptor.is_some_and(|d| !d.is_numeric()) {
                "Select at least one option to enable Run.".into()
            } else {
                "Enter finite start/end values and an integer variant count to enable Run.".into()
            },
        );
    }
    if !errors.is_empty() {
        notice_frame().show(ui, |ui| {
            for e in errors {
                ui.label(RichText::new(format!("• {e}")).color(theme::TEXT_1));
            }
        });
    }
    if let Some(SweepValidation::Ok { values, .. }) = validation {
        if !invalid.is_empty() {
            notice_frame()
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} of {} variant values fail model validation — the sweep cannot be created:",
                            invalid.len(),
                            values.len()
                        ))
                        .color(theme::TEXT_1),
                    );
                    for iv in invalid.iter().take(5) {
                        let more = if iv.errors.len() > 1 {
                            format!(" (+{} more)", iv.errors.len() - 1)
                        } else {
                            String::new()
                        };
                        ui.label(RichText::new(format!(
                            "• value {}: {}{more}",
                            format_sweep_value(&iv.value, iv.value_label.as_deref(), 4),
                            iv.errors.first().map_or("", String::as_str)
                        )));
                    }
                    if invalid.len() > 5 {
                        ui.label(format!("• … and {} more", invalid.len() - 5));
                    }
                });
        } else if let Some(d) = descriptor {
            let unit = match d {
                SweepTargetDescriptor::Numeric(n) if n.unit != "-" => format!(" ({})", n.unit),
                _ => String::new(),
            };
            let list: Vec<String> = values
                .iter()
                .take(8)
                .map(|v| match v {
                    SweepValue::Number(n) => format_number(*n),
                    SweepValue::Option(id) => d.as_options().map_or(id.clone(), |o| {
                        o.options
                            .iter()
                            .find(|x| &x.id == id)
                            .map_or(id.clone(), |x| x.label.clone())
                    }),
                })
                .collect();
            let tail = if values.len() > 8 {
                format!(", … ({} total)", values.len())
            } else {
                String::new()
            };
            let _ = format_sig;
            ui.label(
                RichText::new(format!("Values{unit}: {}{tail}", list.join(", ")))
                    .small()
                    .color(theme::TEXT_2),
            );
        }
    }
}
