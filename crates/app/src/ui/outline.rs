//! The project outline (left dock): variant picker, a filter box and a tree of
//! the whole project (setup rows, then every element by kind).  Row click jumps
//! to the element; rows reorder by drag (presentation only, undoable); a status
//! icon marks validation errors (red) and readiness warnings (amber).

use std::collections::HashSet;

use egui::{Color32, Id, RichText, Sense, Ui, vec2};
use openflume_core::variants::count_variant_changes;

use crate::state::entity_summary::{GlyphSpec, summarize_entity};
use crate::state::fluids_ui::fluid_spec_label;
use crate::state::selection::{EntityKind, Selection};
use crate::state::store::{Reorderable, Store};
use crate::state::sweep::{SolveJob, SolveJobStatus};
use crate::state::units::active_unit_preset;
use crate::state::validation::{RowStatus, element_status, flagged_elements};
use crate::state::workspace::{AppTab, SettingsTab};
use crate::ui::canvas_glyph;
use crate::ui::icons::{Icon, icon_button_small, icon_text_button, icon_toggle};
use crate::ui::theme;

#[derive(Default)]
pub struct OutlineState {
    pub filter: String,
    renaming: Option<(String, String)>,
    new_variant: String,
}

fn matches(query: &str, haystacks: &[&str]) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || haystacks.iter().any(|h| h.to_lowercase().contains(&q))
}

fn status_icon(ui: &mut Ui, status: RowStatus, tip: Option<&str>) {
    let (text, color) = match status {
        RowStatus::None => return,
        RowStatus::Warn => (Icon::Warning.glyph(), theme::WARN),
        RowStatus::Error => (Icon::Error.glyph(), theme::DANGER),
    };
    let r = ui.label(RichText::new(text).color(color));
    if let Some(t) = tip {
        r.on_hover_text(t);
    }
}

/// One session sweep job as the outline lists it.
#[derive(Debug, Clone)]
pub struct SweepRow {
    pub id: String,
    pub label: String,
    pub status: SolveJobStatus,
    pub summary: Option<String>,
}

impl SweepRow {
    pub fn of(job: &SolveJob) -> SweepRow {
        SweepRow {
            id: job.id.clone(),
            label: job.target_label.clone(),
            status: job.status,
            summary: job.summary.clone(),
        }
    }
}

pub fn show(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut OutlineState,
    issues: &[String],
    sweeps: &[SweepRow],
) -> Vec<super::results::ResultsAction> {
    let mut actions: Vec<super::results::ResultsAction> = Vec::new();
    variant_picker(ui, store, st);
    ui.add_space(theme::SPACE_SM);
    ui.add(
        egui::TextEdit::singleline(&mut st.filter)
            .hint_text(Icon::Search.with("Filter the project outline"))
            .desired_width(f32::INFINITY),
    );
    ui.add_space(theme::SPACE_SM);
    let filtering = !st.filter.trim().is_empty();
    let cfg = store.config().clone();
    let (errors, warns) = flagged_elements(&cfg, issues);
    let overrides = override_ids(store);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // ── Setup ──
            let s = &cfg.settings;
            let solver = match s.mode {
                openflume_core::schema::SolveMode::Transient => format!(
                    "transient → {} s",
                    s.end_time
                        .map_or("?".to_string(), |t| crate::state::format::format_sig(t, 3))
                ),
                openflume_core::schema::SolveMode::Steady => format!(
                    "steady · tol {}",
                    openflume_core::js_compat::js_number_to_string(s.tolerance)
                ),
            };
            let physics = [
                s.momentum_flux == Some(true),
                s.kinetic_energy == Some(true),
            ];
            let physics_text = match physics {
                [true, true] => "momentum flux + kinetic energy".to_string(),
                [true, false] => "momentum flux".to_string(),
                [false, true] => "kinetic energy".to_string(),
                _ => "algebraic momentum + static enthalpy".to_string(),
            };
            let named = cfg.fluids.as_ref().map_or(0, |f| f.len());
            let fluids = if named > 0 {
                format!("{} +{named} named", fluid_spec_label(&cfg.fluid))
            } else {
                fluid_spec_label(&cfg.fluid)
            };
            let mut setup_rows: Vec<(SettingsTab, String, String, bool)> = vec![
                (
                    SettingsTab::Solver,
                    "Solver".into(),
                    solver,
                    overrides.settings,
                ),
                (SettingsTab::Physics, "Physics".into(), physics_text, false),
                (
                    SettingsTab::Fluids,
                    "Fluids".into(),
                    fluids,
                    overrides.fluid,
                ),
            ];
            if let Some(sp) = &cfg.species {
                setup_rows.push((
                    SettingsTab::Species,
                    "Species".into(),
                    format!(
                        "{} species · {} reactions",
                        sp.names.len(),
                        sp.reactions.as_ref().map_or(0, Vec::len)
                    ),
                    false,
                ));
            }
            setup_rows.push((
                SettingsTab::Units,
                "Units".into(),
                active_unit_preset(&store.prefs.units).to_string(),
                false,
            ));
            let ext = cfg.registers.as_ref().map_or(0, |r| r.len())
                + cfg.logic.as_ref().map_or(0, Vec::len)
                + cfg.controllers.as_ref().map_or(0, Vec::len);
            if ext > 0 {
                setup_rows.push((
                    SettingsTab::Extensibility,
                    "Extensibility".into(),
                    format!("{ext} item{}", if ext == 1 { "" } else { "s" }),
                    false,
                ));
            }
            let setup_rows: Vec<_> = setup_rows
                .into_iter()
                .filter(|(_, l, a, _)| matches(&st.filter, &[l, a]))
                .collect();
            if !setup_rows.is_empty() || !filtering {
                egui::CollapsingHeader::new(
                    RichText::new(format!("Setup ({})", setup_rows.len())).strong(),
                )
                .id_salt("outline-setup")
                .default_open(true)
                .show(ui, |ui| {
                    for (tab, label, annotation, modified) in setup_rows {
                        ui.horizontal(|ui| {
                            if ui.selectable_label(false, label).clicked() {
                                store.set_active_tab(AppTab::Config);
                                store.set_settings_tab(tab);
                            }
                            ui.label(RichText::new(annotation).small().color(theme::TEXT_3));
                            if modified {
                                ui.label(RichText::new("M").small().color(theme::INFO))
                                    .on_hover_text("Overridden by the active variant");
                            }
                        });
                    }
                });
            }

            // ── Elements ──
            let row = |ui: &mut Ui,
                       store: &mut Store,
                       kind: EntityKind,
                       id: &str,
                       label: &str,
                       extra: &str,
                       index: usize,
                       reorder: Option<Reorderable>|
             -> Option<(Reorderable, usize, usize)> {
                if !matches(&st.filter, &[id, label, extra]) {
                    return None;
                }
                let selected = store.selection().contains(kind, id);
                let (status, tip) = element_status(id, &errors, &warns);
                let mut reorder_request = None;
                let item_id = Id::new(("outline-row", kind as u8, id));
                let inner = ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    if let Some(summary) =
                        summarize_entity(&cfg, kind, id, Some(&store.prefs.units))
                    {
                        canvas_glyph::paint(ui.painter(), rect, &summary.glyph);
                    }
                    let text = if label == id {
                        id.to_string()
                    } else {
                        format!("{label}  ·  {id}")
                    };
                    let r = ui.selectable_label(selected, text);
                    if r.clicked() {
                        store.jump_to(Selection::of(kind, id));
                    }
                    let r = r.on_hover_ui(|ui| hover_card(ui, store, &cfg, kind, id));
                    let _ = r;
                    if overrides.ids.contains(id) {
                        ui.label(RichText::new("M").small().color(theme::INFO))
                            .on_hover_text("Overridden by the active variant");
                    }
                    status_icon(ui, status, tip);
                });
                if let (Some(r), false) = (reorder, filtering) {
                    let drag = ui.interact(inner.response.rect, item_id, Sense::drag());
                    if drag.drag_started() {
                        ui.data_mut(|d| d.insert_temp(Id::new("outline-drag"), (r as u8, index)));
                    }
                    if drag.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    if ui.input(|i| i.pointer.any_released())
                        && let Some((k, from)) =
                            ui.data_mut(|d| d.get_temp::<(u8, usize)>(Id::new("outline-drag")))
                        && k == r as u8
                        && ui.rect_contains_pointer(inner.response.rect)
                        && from != index
                    {
                        reorder_request = Some((r, from, index));
                        ui.data_mut(|d| d.remove::<(u8, usize)>(Id::new("outline-drag")));
                    }
                }
                reorder_request
            };
            let mut request: Option<(Reorderable, usize, usize)> = None;
            let section = |ui: &mut Ui,
                           title: &str,
                           count: usize,
                           hint: &str,
                           body: &mut dyn FnMut(&mut Ui)| {
                egui::CollapsingHeader::new(RichText::new(format!("{title} ({count})")).strong())
                    .id_salt(("outline", title))
                    .default_open(true)
                    .show(ui, |ui| {
                        if count == 0 {
                            ui.label(RichText::new(hint).small().color(theme::TEXT_3));
                        }
                        body(ui);
                    });
            };
            let label_of = |l: &Option<String>, id: &str| {
                l.clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| id.to_string())
            };
            section(
                ui,
                "Fluid nodes",
                cfg.nodes.len(),
                "Place nodes from the Parts tab.",
                &mut |ui| {
                    for (i, n) in cfg.nodes.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Node,
                            &n.id,
                            &label_of(&n.label, &n.id),
                            &format!("{:?}", n.node_type),
                            i,
                            Some(Reorderable::Node),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            section(
                ui,
                "Branches",
                cfg.branches.len(),
                "Connect two nodes to create a branch.",
                &mut |ui| {
                    for (i, b) in cfg.branches.iter().enumerate() {
                        let extra = format!("{} {} {}", b.component.type_name(), b.from, b.to);
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Branch,
                            &b.id,
                            &label_of(&b.label, &b.id),
                            &extra,
                            i,
                            Some(Reorderable::Branch),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let solids = cfg.solid_nodes.clone().unwrap_or_default();
            section(
                ui,
                "Solid nodes",
                solids.len(),
                "Place solid or ambient nodes from the Parts tab.",
                &mut |ui| {
                    for (i, n) in solids.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::SolidNode,
                            &n.id,
                            &label_of(&n.label, &n.id),
                            "",
                            i,
                            Some(Reorderable::SolidNode),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let conductors = cfg.conductors.clone().unwrap_or_default();
            section(
                ui,
                "Conductors",
                conductors.len(),
                "Connect two thermal nodes.",
                &mut |ui| {
                    for (i, c) in conductors.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Conductor,
                            &c.id,
                            &label_of(&c.label, &c.id),
                            c.spec.kind(),
                            i,
                            Some(Reorderable::Conductor),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let groups = cfg.groups.clone().unwrap_or_default();
            section(
                ui,
                "Subnetworks",
                groups.len(),
                "Select two or more nodes, then Create subnetwork.",
                &mut |ui| {
                    for g in &groups {
                        row(ui, store, EntityKind::Group, &g.id, &g.label, "", 0, None);
                    }
                },
            );
            let notes = cfg.notes.clone().unwrap_or_default();
            section(
                ui,
                "Notes",
                notes.len(),
                "Add a text note from the Parts tab (T).",
                &mut |ui| {
                    for (i, n) in notes.iter().enumerate() {
                        let first_line: String = n
                            .text
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(28)
                            .collect();
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Note,
                            &n.id,
                            &if first_line.is_empty() {
                                n.id.clone()
                            } else {
                                first_line
                            },
                            &n.text,
                            i,
                            Some(Reorderable::Note),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            if let Some((kind, from, to)) = request {
                store.reorder_entity(kind, from, to);
            }
            results_section(ui, store, st, &mut actions);
            sweeps_section(ui, store, st, sweeps, &mut actions);
            ui.add_space(8.0);
            ui.label(
                RichText::new("Press Ctrl+\\ to hide the panel")
                    .small()
                    .color(theme::TEXT_3),
            );
        });
    actions
}

/// Every recorded run, newest first (`<name> · <variant>`): pin a baseline with
/// the star, discard with ×, write the `.runs.json` sidecar or discard all.
fn results_section(
    ui: &mut Ui,
    store: &mut Store,
    st: &OutlineState,
    actions: &mut Vec<super::results::ResultsAction>,
) {
    use super::results::ResultsAction;
    let history = store.results().run_history.clone();
    let running = store.results().is_running();
    let selected = store.results().selected_run_id.clone();
    let baseline = store.results().baseline_run_id.clone();
    let rows: Vec<_> = history
        .iter()
        .rev()
        .filter(|r| {
            let variant = r
                .variant_id
                .as_deref()
                .and_then(|v| store.variant(v))
                .map_or("Base".to_string(), |v| v.name.clone());
            matches(&st.filter, &[&r.name, &variant])
        })
        .collect();
    egui::CollapsingHeader::new(RichText::new(format!("Results ({})", rows.len())).strong())
        .id_salt("outline-results")
        .default_open(true)
        .show(ui, |ui| {
            if history.is_empty() {
                ui.label(
                    RichText::new("Run the model to record results.")
                        .small()
                        .color(theme::TEXT_3),
                );
                return;
            }
            ui.horizontal(|ui| {
                let file = crate::state::runs_file::runs_file_name(store.base());
                if icon_text_button(ui, Icon::Save, "Save runs")
                    .on_hover_text(format!("Write {file}"))
                    .clicked()
                {
                    actions.push(ResultsAction::Export {
                        name: file,
                        text: crate::state::runs_file::serialize_runs_file(
                            store.base(),
                            &history,
                            None,
                        ),
                        filter: "OpenFLUME results",
                        ext: "json",
                    });
                }
                if ui
                    .add_enabled_ui(!running, |ui| {
                        icon_text_button(ui, Icon::Delete, "Discard all")
                    })
                    .inner
                    .clicked()
                {
                    actions.push(ResultsAction::DiscardAll);
                }
            });
            for r in rows {
                ui.horizontal(|ui| {
                    let variant = r
                        .variant_id
                        .as_deref()
                        .and_then(|v| store.variant(v))
                        .map_or("Base".to_string(), |v| v.name.clone());
                    let (mark, color) = if r.converged {
                        (Icon::Ok, theme::OK)
                    } else {
                        (Icon::Error, theme::DANGER)
                    };
                    ui.label(RichText::new(mark.glyph()).color(color))
                        .on_hover_text(if r.converged {
                            "Converged"
                        } else {
                            "Did not converge"
                        });
                    if ui
                        .selectable_label(
                            selected.as_ref() == Some(&r.id),
                            format!("{} · {variant}", r.name),
                        )
                        .on_hover_text(&r.summary)
                        .clicked()
                    {
                        store.select_run(Some(&r.id));
                        store.set_active_tab(AppTab::Results);
                    }
                    let pinned = baseline.as_ref() == Some(&r.id);
                    if icon_toggle(
                        ui,
                        Icon::Pin,
                        pinned,
                        if pinned {
                            "Unpin baseline"
                        } else {
                            "Pin as comparison baseline"
                        },
                    )
                    .clicked()
                    {
                        store.set_baseline_run_id(if pinned { None } else { Some(&r.id) });
                    }
                    if ui
                        .add_enabled_ui(!running, |ui| {
                            icon_button_small(ui, Icon::Delete, &format!("Discard {}", r.name))
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(ResultsAction::DiscardRun(r.id.clone()));
                    }
                });
            }
        });
}

/// The session's parameter sweeps, newest first: a click opens the job's table
/// in the Sweep tab.  Session-only, like the jobs themselves.
fn sweeps_section(
    ui: &mut Ui,
    store: &mut Store,
    st: &OutlineState,
    sweeps: &[SweepRow],
    actions: &mut Vec<super::results::ResultsAction>,
) {
    use super::results::ResultsAction;
    let rows: Vec<&SweepRow> = sweeps
        .iter()
        .rev()
        .filter(|r| matches(&st.filter, &[&r.label]))
        .collect();
    egui::CollapsingHeader::new(RichText::new(format!("Sweeps ({})", rows.len())).strong())
        .id_salt("outline-sweeps")
        .default_open(true)
        .show(ui, |ui| {
            if sweeps.is_empty() {
                ui.label(
                    RichText::new("Define a parameter sweep in the Sweep tab.")
                        .small()
                        .color(theme::TEXT_3),
                );
                return;
            }
            for r in rows {
                ui.horizontal(|ui| {
                    let color = match r.status {
                        SolveJobStatus::Completed => theme::OK,
                        SolveJobStatus::Failed => theme::DANGER,
                        SolveJobStatus::Cancelled => theme::WARN,
                        SolveJobStatus::Running => theme::INFO,
                        SolveJobStatus::Pending => theme::TEXT_3,
                    };
                    ui.label(RichText::new(Icon::ChartBars.glyph()).color(color));
                    let tip = match &r.summary {
                        Some(s) => format!("{} — {s}", r.status.as_str()),
                        None => r.status.as_str().to_string(),
                    };
                    if ui
                        .selectable_label(false, &r.label)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        store.set_active_tab(AppTab::Sweep);
                        actions.push(ResultsAction::OpenSweepJob(r.id.clone()));
                    }
                });
            }
        });
}

struct Overrides {
    ids: HashSet<String>,
    settings: bool,
    fluid: bool,
}

fn override_ids(store: &Store) -> Overrides {
    let mut out = Overrides {
        ids: HashSet::new(),
        settings: false,
        fluid: false,
    };
    let Some(id) = store.active_variant() else {
        return out;
    };
    let Some(patch) = store.variant(id).and_then(|v| v.patch.as_ref()) else {
        return out;
    };
    for m in [
        &patch.nodes,
        &patch.branches,
        &patch.solid_nodes,
        &patch.conductors,
    ]
    .into_iter()
    .flatten()
    {
        out.ids.extend(m.keys().cloned());
    }
    if let Some(a) = &patch.added {
        out.ids
            .extend(a.nodes.iter().flatten().map(|e| e.id.clone()));
        out.ids
            .extend(a.branches.iter().flatten().map(|e| e.id.clone()));
        out.ids
            .extend(a.solid_nodes.iter().flatten().map(|e| e.id.clone()));
        out.ids
            .extend(a.conductors.iter().flatten().map(|e| e.id.clone()));
    }
    out.settings = patch.settings.is_some();
    out.fluid = patch.fluid.is_some();
    out
}

fn hover_card(
    ui: &mut Ui,
    store: &Store,
    cfg: &openflume_core::schema::NetworkConfig,
    kind: EntityKind,
    id: &str,
) {
    ui.set_max_width(260.0);
    let Some(summary) = summarize_entity(cfg, kind, id, Some(&store.prefs.units)) else {
        return;
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        canvas_glyph::paint(ui.painter(), rect, &summary.glyph);
        ui.label(RichText::new(&summary.title).strong());
        ui.label(
            RichText::new(&summary.subtitle)
                .small()
                .color(theme::TEXT_3),
        );
    });
    for r in &summary.rows {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&r.label).small().color(theme::TEXT_3));
            ui.label(RichText::new(&r.value).small());
        });
    }
    if let Some(v) = store.active_variant()
        && let Some(spec) = store.variant(v)
        && override_ids(store).ids.contains(id)
    {
        ui.separator();
        ui.label(
            RichText::new("Overridden by this variant")
                .small()
                .color(theme::INFO),
        );
        for line in openflume_core::variants::describe_variant_changes(spec)
            .into_iter()
            .filter(|l| l.starts_with(&format!("{id}:")))
        {
            ui.label(RichText::new(line).small().monospace());
        }
    }
}

fn variant_picker(ui: &mut Ui, store: &mut Store, st: &mut OutlineState) {
    let active_name = store
        .active_variant()
        .and_then(|v| store.variant(v))
        .map_or("Base".to_string(), |v| v.name.clone());
    // Clicks inside the picker (Rename, typing in the name fields) must not
    // close it; every action that should close it calls `ui.close()`.
    let config = egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (_, open) = egui::containers::menu::MenuButton::new(RichText::new(
        Icon::Stack.with(&format!("Variant: {active_name}")),
    ))
    .config(config)
    .ui(ui, |ui| {
        ui.set_min_width(240.0);
        ui.label(
            RichText::new("Simulation variants")
                .small()
                .color(theme::TEXT_3),
        );
        let mut choices: Vec<(Option<String>, String)> = vec![(None, "Base".to_string())];
        choices.extend(
            store
                .variants()
                .iter()
                .map(|v| (Some(v.id.clone()), v.name.clone())),
        );
        for (id, name) in choices {
            ui.horizontal(|ui| {
                let active = store.active_variant() == id.as_deref();
                let changes = id
                    .as_ref()
                    .and_then(|i| store.variant(i))
                    .map(count_variant_changes);
                let label = match changes {
                    Some(n) => format!("{name}  ({n} change{})", if n == 1 { "" } else { "s" }),
                    None => name.clone(),
                };
                if let Some((rid, buf)) = &mut st.renaming
                    && Some(rid.as_str()) == id.as_deref()
                {
                    let r = ui.add(egui::TextEdit::singleline(buf).desired_width(120.0));
                    r.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        let (rid, buf) = (rid.clone(), buf.clone());
                        store.rename_variant(&rid, &buf);
                        st.renaming = None;
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        st.renaming = None;
                    }
                } else if ui.selectable_label(active, label).clicked() {
                    store.set_active_variant(id.as_deref());
                    ui.close();
                }
                if icon_button_small(ui, Icon::Duplicate, "Duplicate variant").clicked() {
                    store.duplicate_variant(id.as_deref());
                    ui.close();
                }
                if let Some(vid) = &id {
                    if icon_button_small(ui, Icon::Rename, "Rename variant").clicked() {
                        st.renaming = Some((vid.clone(), name.clone()));
                    }
                    if icon_button_small(ui, Icon::Delete, "Delete this variant").clicked() {
                        store.delete_variant(vid);
                        ui.close();
                    }
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.new_variant)
                    .hint_text("New variant name")
                    .desired_width(130.0),
            );
            let go = icon_text_button(ui, Icon::Add, "New variant from current").clicked()
                || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go && !st.new_variant.trim().is_empty() {
                let name = st.new_variant.trim().to_string();
                store.create_variant(&name);
                st.new_variant.clear();
                ui.close();
            }
        });
    });
    if open.is_none() {
        // A rename abandoned by closing the picker is not resumed on reopen.
        st.renaming = None;
    }
    let _: Option<Color32> = None;
}

#[allow(dead_code)]
fn unused(_: GlyphSpec) {}
