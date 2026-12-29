//! The project outline (left dock): variant picker, a filter box and a tree of
//! the whole project (setup rows, then every element by kind).  Row click jumps
//! to the element; rows reorder by drag (presentation only, undoable); a status
//! icon marks validation errors (red) and readiness warnings (amber).

use std::collections::HashSet;

use egui::{Id, Sense, Ui, vec2};
use openflume_core::variants::count_variant_changes;

use crate::state::entity_summary::{GlyphSpec, entity_glyph, summarize_entity};
use crate::state::fluids_ui::fluid_spec_label;
use crate::state::selection::{EntityKind, Selection};
use crate::state::store::{Reorderable, Store};
use crate::state::sweep::{SolveJob, SolveJobStatus};
use crate::state::units::active_unit_preset;
use crate::state::validation::{RowStatus, element_status, flagged_elements};
use crate::state::workspace::{AppTab, SettingsTab};
use crate::ui::canvas_glyph;
use crate::ui::components::{self as c, ListRow};
use crate::ui::icons::{Icon, icon_button_small, icon_text_button, icon_toggle};
use crate::ui::theme;
use crate::ui::tokens::{color, font, size, space};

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
    let (icon, c) = match status {
        RowStatus::None => return,
        RowStatus::Warn => (Icon::Warning, color::SUPPORT_WARNING),
        RowStatus::Error => (Icon::Error, color::SUPPORT_ERROR),
    };
    let r = ui.label(
        egui::RichText::new(icon.glyph())
            .font(font::icon(size::ICON))
            .color(c),
    );
    if let Some(t) = tip {
        r.on_hover_text(t);
    }
}

/// The "overridden by the active variant" marker of a row.
fn override_mark(ui: &mut Ui) {
    ui.label(theme::text(&font::LABEL, "M", color::LINK_PRIMARY))
        .on_hover_text("Overridden by the active variant");
}

/// A section of the tree: a header row (caret, icon, title, count) that
/// opens and closes it, remembered per section.  Returns whether it is open.
/// Its accessible label is "Title (count)".
fn section_row(ui: &mut Ui, salt: &str, icon: Icon, title: &str, count: usize) -> bool {
    let id = Id::unique(("outline-section", salt));
    let open = ui.data_mut(|d| *d.get_persisted_mut_or(id, true));
    let a11y = format!("{title} ({count})");
    let n = count.to_string();
    let r = ListRow {
        caret: Some(open),
        icon: Some(icon),
        detail: Some(&n),
        accessible: Some(&a11y),
        ..ListRow::new(title)
    }
    .show(ui, id.with("row"), |_| {})
    .response;
    if r.clicked() {
        ui.data_mut(|d| d.insert_persisted(id, !open));
    }
    open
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
    ui.add_space(space::S02);
    c::Field::bare()
        .placeholder(&Icon::Search.with("Filter the project outline"))
        .show(ui, &mut st.filter);
    ui.add_space(space::S02);
    let filtering = !st.filter.trim().is_empty();
    let cfg = store.config_arc();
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
            ui.spacing_mut().item_spacing.y = 0.0;
            if (!setup_rows.is_empty() || !filtering)
                && section_row(ui, "setup", Icon::Settings, "Setup", setup_rows.len())
            {
                for (tab, label, annotation, modified) in setup_rows {
                    let r = ListRow {
                        depth: 1,
                        detail: Some(&annotation),
                        ..ListRow::new(&label)
                    }
                    .show(ui, Id::unique(("outline-setup-row", &label)), |ui| {
                        if modified {
                            override_mark(ui);
                        }
                    })
                    .response;
                    if r.clicked() {
                        store.set_active_tab(AppTab::Config);
                        store.set_settings_tab(tab);
                    }
                }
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
                let item_id = Id::unique(("outline-row", kind as u8, id));
                let a11y = if label == id {
                    id.to_string()
                } else {
                    format!("{label}  ·  {id}")
                };
                let detail = (label != id).then_some(id);
                let row = ListRow {
                    depth: 1,
                    glyph: true,
                    detail,
                    selected,
                    accessible: Some(&a11y),
                    draggable: reorder.is_some() && !filtering,
                    ..ListRow::new(label)
                }
                .show(ui, item_id, |ui| {
                    status_icon(ui, status, tip.as_deref());
                    if overrides.ids.contains(id) {
                        override_mark(ui);
                    }
                });
                if let Some(glyph) = entity_glyph(&cfg, kind, id) {
                    canvas_glyph::paint(ui.painter(), row.glyph, &glyph);
                }
                let drag = row.response;
                if drag.clicked() {
                    store.jump_to(Selection::of(kind, id));
                }
                let drag = drag.on_hover_ui(|ui| {
                    hover_card(ui, store, &cfg, kind, id, (status, tip.as_deref()))
                });
                if let (Some(r), false) = (reorder, filtering) {
                    if drag.drag_started() {
                        ui.data_mut(|d| {
                            d.insert_temp(Id::unique("outline-drag"), (r as u8, index))
                        });
                    }
                    if drag.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                    if ui.input(|i| i.pointer.any_released())
                        && let Some((k, from)) =
                            ui.data_mut(|d| d.get_temp::<(u8, usize)>(Id::unique("outline-drag")))
                        && k == r as u8
                        && ui.rect_contains_pointer(drag.rect)
                        && from != index
                    {
                        reorder_request = Some((r, from, index));
                        ui.data_mut(|d| d.remove::<(u8, usize)>(Id::unique("outline-drag")));
                    }
                }
                reorder_request
            };
            let mut request: Option<(Reorderable, usize, usize)> = None;
            let section = |ui: &mut Ui,
                           icon: Icon,
                           title: &str,
                           count: usize,
                           hint: &str,
                           body: &mut dyn FnMut(&mut Ui)| {
                if section_row(ui, title, icon, title, count) {
                    if count == 0 {
                        c::list_hint(ui, 1, hint);
                    }
                    body(ui);
                }
            };
            let label_of = |l: &Option<String>, id: &str| {
                l.clone()
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| id.to_string())
            };
            section(
                ui,
                Icon::Drop,
                "Fluid nodes",
                cfg.nodes.len(),
                "Place nodes from the Parts tab.",
                &mut |ui| {
                    for (i, n) in cfg.nodes.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Node,
                            n.id.as_str(),
                            &label_of(&n.label, n.id.as_str()),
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
                Icon::Pipe,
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
                            b.id.as_str(),
                            &label_of(&b.label, b.id.as_str()),
                            &extra,
                            i,
                            Some(Reorderable::Branch),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let solids = cfg.solid_nodes.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Thermometer,
                "Solid nodes",
                solids.len(),
                "Place solid or ambient nodes from the Parts tab.",
                &mut |ui| {
                    for (i, n) in solids.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::SolidNode,
                            n.id.as_str(),
                            &label_of(&n.label, n.id.as_str()),
                            "",
                            i,
                            Some(Reorderable::SolidNode),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let conductors = cfg.conductors.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Link,
                "Conductors",
                conductors.len(),
                "Connect two thermal nodes.",
                &mut |ui| {
                    for (i, c) in conductors.iter().enumerate() {
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Conductor,
                            c.id.as_str(),
                            &label_of(&c.label, c.id.as_str()),
                            c.spec.kind(),
                            i,
                            Some(Reorderable::Conductor),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let interfaces = cfg.interfaces.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Link,
                "Interfaces",
                interfaces.len(),
                "Arm a piston, bellows or diaphragm in Parts, then click two fluid nodes.",
                &mut |ui| {
                    for (i, itf) in interfaces.iter().enumerate() {
                        let extra = format!("{} {} {}", itf.kind.as_str(), itf.from, itf.to);
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Interface,
                            itf.id.as_str(),
                            &label_of(&itf.label, itf.id.as_str()),
                            &extra,
                            i,
                            Some(Reorderable::Interface),
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            let shafts = cfg.shafts.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Refresh,
                "Shafts",
                shafts.len(),
                "Select pumps, turbines or compressors, then Shaft in Parts.",
                &mut |ui| {
                    for (i, s) in shafts.iter().enumerate() {
                        let extra = s
                            .members
                            .iter()
                            .map(|m| m.branch.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if let Some(r) = row(
                            ui,
                            store,
                            EntityKind::Shaft,
                            &s.id,
                            &label_of(&s.label, &s.id),
                            &extra,
                            i,
                            None,
                        ) {
                            request = Some(r);
                        }
                    }
                },
            );
            // Listed once the model has a tank: the outline is long enough.
            let tanks = cfg.tanks.as_deref().unwrap_or_default();
            if !tanks.is_empty() {
                section(
                    ui,
                    Icon::Flask,
                    "Tanks",
                    tanks.len(),
                    "Click Two-zone tank in Parts, then click the canvas.",
                    &mut |ui| {
                        for (i, t) in tanks.iter().enumerate() {
                            let extra = format!("{} {} {}", t.kind.as_str(), t.liquid, t.ullage);
                            if let Some(r) = row(
                                ui,
                                store,
                                EntityKind::Tank,
                                t.id.as_str(),
                                &label_of(&t.label, t.id.as_str()),
                                &extra,
                                i,
                                None,
                            ) {
                                request = Some(r);
                            }
                        }
                    },
                );
            }
            let groups = cfg.groups.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Tree,
                "Subnetworks",
                groups.len(),
                "Select two or more nodes, then Create subnetwork.",
                &mut |ui| {
                    for g in groups {
                        row(ui, store, EntityKind::Group, &g.id, &g.label, "", 0, None);
                    }
                },
            );
            let notes = cfg.notes.as_deref().unwrap_or_default();
            section(
                ui,
                Icon::Note,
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
    if !section_row(ui, "results", Icon::Chart, "Results", rows.len()) {
        return;
    }
    if history.is_empty() {
        c::list_hint(ui, 1, "Run the model to record results.");
        return;
    }
    c::row(ui, size::CONTROL_XS, |ui| {
        ui.add_space(space::S02 + space::S05);
        let file = crate::state::runs_file::runs_file_name(store.base());
        if icon_text_button(ui, Icon::Save, "Save runs")
            .on_hover_text(format!("Write {file}"))
            .clicked()
        {
            actions.push(ResultsAction::Export {
                name: file,
                text: crate::state::runs_file::serialize_runs_file(store.base(), &history, None),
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
        let variant = r
            .variant_id
            .as_deref()
            .and_then(|v| store.variant(v))
            .map_or("Base".to_string(), |v| v.name.clone());
        let (mark, mark_color) = if r.converged {
            (Icon::Ok, color::SUPPORT_SUCCESS)
        } else {
            (Icon::Error, color::SUPPORT_ERROR)
        };
        let label = format!("{} · {variant}", r.name);
        let pinned = baseline.as_ref() == Some(&r.id);
        let mut pin = false;
        let mut discard = false;
        let row = ListRow {
            depth: 1,
            icon: Some(mark),
            icon_color: Some(mark_color),
            selected: selected.as_ref() == Some(&r.id),
            ..ListRow::new(&label)
        }
        .show(ui, Id::unique(("outline-run", &r.id)), |ui| {
            discard = ui
                .add_enabled_ui(!running, |ui| {
                    icon_button_small(ui, Icon::Delete, &format!("Discard {}", r.name))
                })
                .inner
                .clicked();
            pin = icon_toggle(
                ui,
                Icon::Pin,
                pinned,
                if pinned {
                    "Unpin baseline"
                } else {
                    "Pin as comparison baseline"
                },
            )
            .clicked();
        });
        let tip = if r.converged {
            format!("Converged · {}", r.summary)
        } else {
            format!("Did not converge · {}", r.summary)
        };
        if row.response.on_hover_text(tip).clicked() {
            store.select_run(Some(&r.id));
            store.set_active_tab(AppTab::Results);
        }
        if pin {
            store.set_baseline_run_id(if pinned { None } else { Some(&r.id) });
        }
        if discard {
            actions.push(ResultsAction::DiscardRun(r.id.clone()));
        }
    }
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
    if !section_row(ui, "sweeps", Icon::ChartBars, "Sweeps", rows.len()) {
        return;
    }
    if sweeps.is_empty() {
        c::list_hint(ui, 1, "Define a parameter sweep in the Sweep tab.");
        return;
    }
    for r in rows {
        let status_color = match r.status {
            SolveJobStatus::Completed => color::SUPPORT_SUCCESS,
            SolveJobStatus::Failed => color::SUPPORT_ERROR,
            SolveJobStatus::Cancelled => color::SUPPORT_WARNING,
            SolveJobStatus::Running => color::SUPPORT_INFO,
            SolveJobStatus::Pending => color::ICON_SECONDARY,
        };
        let tip = match &r.summary {
            Some(s) => format!("{} — {s}", r.status.label()),
            None => r.status.label().to_string(),
        };
        let row = ListRow {
            depth: 1,
            icon: Some(Icon::ChartBars),
            icon_color: Some(status_color),
            ..ListRow::new(&r.label)
        }
        .show(ui, Id::unique(("outline-sweep", &r.id)), |_| {});
        if row.response.on_hover_text(tip).clicked() {
            store.set_active_tab(AppTab::Sweep);
            actions.push(ResultsAction::OpenSweepJob(r.id.clone()));
        }
    }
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
            .extend(a.nodes.iter().flatten().map(|e| e.id.to_string()));
        out.ids
            .extend(a.branches.iter().flatten().map(|e| e.id.to_string()));
        out.ids
            .extend(a.solid_nodes.iter().flatten().map(|e| e.id.to_string()));
        out.ids
            .extend(a.conductors.iter().flatten().map(|e| e.id.to_string()));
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
    flag: (RowStatus, Option<&str>),
) {
    ui.set_max_width(HOVER_CARD_WIDTH);
    let Some(summary) = summarize_entity(cfg, kind, id, Some(&store.prefs.units)) else {
        return;
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(size::ICON, size::ICON), Sense::hover());
        canvas_glyph::paint(ui.painter(), rect, &summary.glyph);
        ui.label(theme::text(
            &font::HEADING_01,
            &summary.title,
            color::TEXT_PRIMARY,
        ));
        ui.label(theme::text(
            &font::LABEL,
            &summary.subtitle,
            color::TEXT_HELPER,
        ));
    });
    egui::Grid::new("outline-hover-card")
        .num_columns(2)
        .spacing(vec2(space::S03, space::S01))
        .show(ui, |ui| {
            for r in &summary.rows {
                ui.label(theme::text(&font::LABEL, &r.label, color::TEXT_SECONDARY));
                ui.label(theme::text(&font::LABEL, &r.value, color::TEXT_PRIMARY));
                ui.end_row();
            }
        });
    if let (status, Some(why)) = flag {
        ui.separator();
        ui.horizontal_top(|ui| {
            status_icon(ui, status, None);
            ui.add(egui::Label::new(theme::text(&font::LABEL, why, color::TEXT_PRIMARY)).wrap());
        });
    }
    if let Some(v) = store.active_variant()
        && let Some(spec) = store.variant(v)
        && override_ids(store).ids.contains(id)
    {
        ui.separator();
        ui.label(theme::text(
            &font::LABEL,
            "Overridden by this variant",
            color::LINK_PRIMARY,
        ));
        for line in openflume_core::variants::describe_variant_changes(spec)
            .into_iter()
            .filter(|l| l.starts_with(&format!("{id}:")))
        {
            ui.label(theme::text(&font::MONO_SMALL, line, color::TEXT_SECONDARY));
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
    let (_, open) = egui::containers::menu::MenuButton::from_button(c::select_button(
        &Icon::Stack.with(&format!("Variant: {active_name}")),
    ))
    .config(config)
    .ui(ui, |ui| {
        ui.set_min_width(VARIANT_MENU_WIDTH);
        ui.label(theme::text(
            &font::LABEL,
            "Simulation variants",
            color::TEXT_HELPER,
        ));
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
                    let r = crate::ui::components::text_edit(
                        ui,
                        egui::TextEdit::singleline(buf),
                        size::FORM_NUMBER_WIDTH,
                    );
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
            let r = crate::ui::components::text_edit(
                ui,
                egui::TextEdit::singleline(&mut st.new_variant).hint_text("New variant name"),
                size::FORM_NUMBER_WIDTH,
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
}

/// Width of a row's hover card and of the variant picker.
const HOVER_CARD_WIDTH: f32 = 260.0;
const VARIANT_MENU_WIDTH: f32 = 240.0;

#[allow(dead_code)]
fn unused(_: GlyphSpec) {}
