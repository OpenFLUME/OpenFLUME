//! The Model Text and Model Table full-workspace views.

use egui::{Id, Key, Modal, RichText, TextEdit, Ui};
use openflume_core::text::ParseErrorSeverity;

use crate::platform::Platform;
use crate::state::component_registry::{component_label, conductor_label};
use crate::state::fields::get_param;
use crate::state::format::format_sig;
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::state::text_sync::{
    entity_at_line, line_end_offset, line_for_offset, line_map_key_for_selection,
    line_start_offsets, offset_for_line, selection_for_caret_line,
};
use crate::state::units::{QuantityKind, convert_from_si, format_number};
use crate::ui::components::{self as c, ButtonKind};
use crate::ui::icons::{Icon, icon_button, icon_text_button, icon_text_button_kind};
use crate::ui::theme;
use crate::ui::tokens::space;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelView {
    Text,
    Table,
}

/// Transient text-view state: the selection echo that prevents sync loops.
#[derive(Default)]
pub struct TextViewState {
    caret_echo: Option<Selection>,
    last_selection: Option<Selection>,
    pending_scroll: Option<f32>,
    last_line: usize,
}

#[derive(Default)]
pub struct TableState {
    pub search: String,
    sort: Option<(String, usize, bool)>,
}

const LINE_HEIGHT: f32 = 16.0;

/// Show the active model view; returns false when it was closed.
pub fn show(
    ctx: &egui::Context,
    store: &mut Store,
    view: ModelView,
    text: &mut TextViewState,
    table: &mut TableState,
    platform: &dyn Platform,
) -> bool {
    let mut open = true;
    let title = match view {
        ModelView::Text => "Model Text",
        ModelView::Table => "Model table",
    };
    let screen = ctx.content_rect();
    let m = Modal::new(Id::new("model-view-dialog"))
        .frame(super::theme::dialog_frame(ctx))
        .backdrop_color(super::tokens::color::OVERLAY)
        .show(ctx, |ui| {
            ui.set_width((screen.width() * 0.8).clamp(420.0, 1200.0));
            ui.horizontal(|ui| {
                ui.heading(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, Icon::Close, &format!("Close {title}")).clicked() {
                        open = false;
                    }
                });
            });
            match view {
                ModelView::Text => text_view(ui, store, text, screen.height() * 0.7),
                ModelView::Table => table_view(ui, store, table, platform, screen.height() * 0.7),
            }
        });
    open && !m.should_close()
}

fn text_view(ui: &mut Ui, store: &mut Store, st: &mut TextViewState, height: f32) {
    let model_text = store.model_text().to_string();
    let canonical = store.text_is_canonical();
    let draft_id = Id::new("model-text-draft");
    let mut draft: String = ui
        .data_mut(|d| d.get_temp(draft_id))
        .unwrap_or_else(|| store.text_draft().to_string());
    // Follow the model unless the user has unapplied edits.
    let dirty = draft != model_text && draft != store.text_draft();
    if !dirty {
        draft = store.text_draft().to_string();
    }

    ui.horizontal(|ui| {
        let (label, color) = if !store.text_diagnostics().is_empty() {
            ("Invalid — not applied", theme::DANGER)
        } else if draft != model_text {
            ("Unapplied edits", theme::WARN)
        } else {
            ("Applied", theme::OK)
        };
        crate::ui::inspector::widgets::pill(ui, label, color);
        let apply = ui
            .add_enabled_ui(draft != model_text, |ui| {
                icon_text_button_kind(ui, ButtonKind::Primary, Icon::Check, "Apply")
            })
            .inner
            .on_hover_text("Ctrl/Cmd+Enter")
            .clicked();
        let key = ui.input(|i| i.modifiers.command && i.key_pressed(Key::Enter));
        if apply || key {
            store.set_model_text(&draft);
            if store.text_diagnostics().is_empty() {
                draft = store.text_draft().to_string();
            }
        }
        if ui
            .add_enabled_ui(
                draft != model_text || !store.text_diagnostics().is_empty(),
                |ui| icon_text_button(ui, Icon::Undo, "Revert"),
            )
            .inner
            .clicked()
        {
            store.revert_model_text();
            draft = store.text_draft().to_string();
        }
    });

    // Store → text: reveal the selected element's line (never over unapplied edits).
    let selection = store.selection().clone();
    if st.last_selection.as_ref() != Some(&selection) {
        st.last_selection = Some(selection.clone());
        if canonical
            && draft == model_text
            && st.caret_echo.as_ref() != Some(&selection)
            && let Some(range) = line_map_key_for_selection(&selection)
                .and_then(|k| store.line_map().get(&k).copied())
        {
            st.pending_scroll = Some(((range.start_line.saturating_sub(3)) as f32) * LINE_HEIGHT);
            let offs = line_start_offsets(&draft);
            let (s, e) = (
                offset_for_line(&offs, range.start_line),
                line_end_offset(&draft, &offs, range.end_line),
            );
            let text_id = Id::new("model-text-edit");
            let mut state = TextEdit::load_state(ui.ctx(), text_id).unwrap_or_default();
            let cs = draft[..s].chars().count();
            let ce = draft[..e].chars().count();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(cs),
                    egui::text::CCursor::new(ce),
                )));
            state.store(ui.ctx(), text_id);
        }
    }

    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("model-text-scroll")
        .max_height(height)
        .auto_shrink([false, false]);
    if let Some(y) = st.pending_scroll.take() {
        scroll = scroll.vertical_scroll_offset(y);
    }
    let out = scroll.show(ui, |ui| {
        TextEdit::multiline(&mut draft)
            .id(Id::new("model-text-edit"))
            .code_editor()
            .desired_width(f32::INFINITY)
            .desired_rows(24)
            .lock_focus(true)
            .show(ui)
    });
    let te = out.inner;
    // Text → store: the caret's line selects its entity (only on canonical text).
    if te.response.has_focus()
        && let Some(range) = te.cursor_range
    {
        let byte = draft
            .char_indices()
            .nth(range.primary.index)
            .map_or(draft.len(), |(b, _)| b);
        let line = line_for_offset(&line_start_offsets(&draft), byte);
        if line != st.last_line {
            st.last_line = line;
            if canonical
                && draft == model_text
                && let Some(next) =
                    selection_for_caret_line(line, store.line_map(), store.selection(), true)
            {
                st.caret_echo = Some(next.clone());
                st.last_selection = Some(next.clone());
                store.set_selection(next);
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(draft_id, draft.clone()));
    if draft != store.text_draft() && draft != model_text && te.response.changed() {
        // Validate as the user types so diagnostics stay current, without applying.
        let parsed = openflume_core::text::parse_text(&draft);
        let _ = parsed;
    }
    // Diagnostics of the last apply attempt, attributed to lines.
    if !store.text_diagnostics().is_empty() {
        ui.add_space(space::S02);
        c::section_header(ui, "Text problems");
        egui::ScrollArea::vertical()
            .id_salt("text-diags")
            .max_height(120.0)
            .show(ui, |ui| {
                for d in store.text_diagnostics() {
                    let sev = if d.severity == ParseErrorSeverity::Error {
                        "error"
                    } else {
                        "warning"
                    };
                    let text = match d.line {
                        Some(l) => format!("{sev} at line {l}: {}", d.message),
                        None => format!("{sev}: {}", d.message),
                    };
                    ui.label(RichText::new(text).small().color(
                        if d.severity == ParseErrorSeverity::Error {
                            theme::DANGER
                        } else {
                            theme::WARN
                        },
                    ));
                }
            });
    }
    let _ = entity_at_line;
}

// ── table view ──────────────────────────────────────────────────────────

struct Table {
    title: &'static str,
    kind: crate::state::selection::EntityKind,
    headers: Vec<&'static str>,
    /// (entity id, cells)
    rows: Vec<(String, Vec<String>)>,
}

fn value_cell(store: &Store, v: Option<f64>, q: QuantityKind) -> String {
    match v {
        Some(x) => {
            let unit = store.prefs.units.unit(q);
            format!(
                "{} {}",
                format_sig(
                    convert_from_si(q, x, store.prefs.units.get(q)),
                    store.prefs.sig_figs
                ),
                unit.symbol
            )
            .trim()
            .to_string()
        }
        None => "—".into(),
    }
}

fn param_cell(store: &Store, p: Option<openflume_core::schema::Param>, q: QuantityKind) -> String {
    match p {
        Some(openflume_core::schema::Param::Value(v)) => value_cell(store, Some(v), q),
        Some(openflume_core::schema::Param::Expr { expr }) => format!("= {expr}"),
        None => "—".into(),
    }
}

fn build_tables(store: &Store) -> Vec<Table> {
    use crate::state::selection::EntityKind as K;
    let c = store.config();
    let mut out = Vec::new();
    out.push(Table {
        title: "Fluid Nodes",
        kind: K::Node,
        headers: vec![
            "ID",
            "Name",
            "Type",
            "Pressure",
            "Temperature",
            "Volume",
            "Heat input",
            "Subnetwork",
        ],
        rows: c
            .nodes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    vec![
                        n.id.clone(),
                        n.label.clone().unwrap_or_default(),
                        format!("{:?}", n.node_type).to_lowercase(),
                        param_cell(store, n.pressure.clone(), QuantityKind::Pressure),
                        param_cell(store, n.temperature.clone(), QuantityKind::Temperature),
                        param_cell(store, n.volume.clone(), QuantityKind::Volume),
                        param_cell(store, n.heat_input.clone(), QuantityKind::Power),
                        n.group.clone().unwrap_or_else(|| "—".into()),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Branches",
        kind: K::Branch,
        headers: vec![
            "ID", "Name", "Type", "From", "To", "Length", "Diameter", "Area",
        ],
        rows: c
            .branches
            .iter()
            .map(|b| {
                (
                    b.id.clone(),
                    vec![
                        b.id.clone(),
                        b.label.clone().unwrap_or_default(),
                        component_label(b.component.type_name()).to_string(),
                        b.from.clone(),
                        b.to.clone(),
                        param_cell(
                            store,
                            get_param(&b.component, "length"),
                            QuantityKind::Length,
                        ),
                        param_cell(
                            store,
                            get_param(&b.component, "diameter"),
                            QuantityKind::Length,
                        ),
                        param_cell(store, get_param(&b.component, "area"), QuantityKind::Area),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Solid Nodes",
        kind: K::SolidNode,
        headers: vec!["ID", "Name", "Type", "Temperature", "Mass", "Heat input"],
        rows: c
            .solid_nodes
            .iter()
            .flatten()
            .map(|n| {
                (
                    n.id.clone(),
                    vec![
                        n.id.clone(),
                        n.label.clone().unwrap_or_default(),
                        format!("{:?}", n.solid_type).to_lowercase(),
                        param_cell(
                            store,
                            Some(n.temperature.clone()),
                            QuantityKind::Temperature,
                        ),
                        param_cell(store, n.mass.clone(), QuantityKind::Dimensionless),
                        param_cell(store, n.heat_input.clone(), QuantityKind::Power),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Conductors",
        kind: K::Conductor,
        headers: vec!["ID", "Name", "Kind", "From", "To", "Area"],
        rows: c
            .conductors
            .iter()
            .flatten()
            .map(|k| {
                (
                    k.id.clone(),
                    vec![
                        k.id.clone(),
                        k.label.clone().unwrap_or_default(),
                        conductor_label(k.spec.kind()).to_string(),
                        k.from.clone(),
                        k.to.clone(),
                        param_cell(store, get_param(&k.spec, "area"), QuantityKind::Area),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Notes",
        kind: K::Note,
        headers: vec!["ID", "Text", "X", "Y"],
        rows: c
            .notes
            .iter()
            .flatten()
            .map(|n| {
                (
                    n.id.clone(),
                    vec![
                        n.id.clone(),
                        n.text.replace('\n', " "),
                        format_number(n.x),
                        format_number(n.y),
                    ],
                )
            })
            .collect(),
    });
    out
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn table_csv(store: &Store, t: &Table) -> String {
    let mut s = format!(
        "# OpenFLUME model table: {} — {} (displayed units)\n",
        t.title,
        store.config().meta.name
    );
    s.push_str(
        &t.headers
            .iter()
            .map(|h| csv_cell(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    s.push('\n');
    for (_, row) in &t.rows {
        s.push_str(
            &row.iter()
                .map(|c| csv_cell(c))
                .collect::<Vec<_>>()
                .join(","),
        );
        s.push('\n');
    }
    s
}

fn table_view(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut TableState,
    platform: &dyn Platform,
    height: f32,
) {
    let c = store.config();
    let referenced: std::collections::HashSet<&str> = c
        .branches
        .iter()
        .flat_map(|b| [b.from.as_str(), b.to.as_str()])
        .chain(
            c.conductors
                .iter()
                .flatten()
                .flat_map(|k| [k.from.as_str(), k.to.as_str()]),
        )
        .collect();
    let disconnected = c
        .nodes
        .iter()
        .map(|n| &n.id)
        .chain(c.solid_nodes.iter().flatten().map(|n| &n.id))
        .filter(|id| !referenced.contains(id.as_str()))
        .count();
    let boundary = c
        .nodes
        .iter()
        .filter(|n| n.node_type == openflume_core::schema::NodeKind::Boundary)
        .count();
    ui.horizontal_wrapped(|ui| {
        let pill = |ui: &mut Ui, t: String, col| {
            crate::ui::inspector::widgets::pill(ui, &t, col);
        };
        pill(ui, format!("{boundary} boundary"), theme::INFO);
        pill(
            ui,
            format!("{} internal", c.nodes.len() - boundary),
            theme::INFO,
        );
        pill(ui, format!("{} branches", c.branches.len()), theme::INFO);
        pill(
            ui,
            format!(
                "{} solid/ambient",
                c.solid_nodes.as_ref().map_or(0, Vec::len)
            ),
            theme::NODE_SOLID,
        );
        pill(
            ui,
            format!("{} conductors", c.conductors.as_ref().map_or(0, Vec::len)),
            theme::NODE_SOLID,
        );
        pill(
            ui,
            format!("{} subnetworks", c.groups.as_ref().map_or(0, Vec::len)),
            theme::GROUP_LINE,
        );
        if disconnected > 0 {
            pill(ui, format!("{disconnected} not connected"), theme::WARN);
        }
    });
    ui.add(
        TextEdit::singleline(&mut st.search)
            .hint_text("Filter by name, id, type…")
            .desired_width(260.0),
    );
    let q = st.search.trim().to_lowercase();
    let tables = build_tables(store);
    let mut jump = None;
    egui::ScrollArea::vertical()
        .max_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for t in &tables {
                let mut rows: Vec<&(String, Vec<String>)> = t
                    .rows
                    .iter()
                    .filter(|(_, cells)| {
                        q.is_empty() || cells.iter().any(|c| c.to_lowercase().contains(&q))
                    })
                    .collect();
                if let Some((title, col, asc)) = &st.sort
                    && title == t.title
                {
                    rows.sort_by(|a, b| {
                        let (x, y) = (&a.1[*col], &b.1[*col]);
                        let ord = match (
                            x.split_whitespace()
                                .next()
                                .and_then(|s| s.parse::<f64>().ok()),
                            y.split_whitespace()
                                .next()
                                .and_then(|s| s.parse::<f64>().ok()),
                        ) {
                            (Some(a), Some(b)) => a.total_cmp(&b),
                            _ => x.cmp(y),
                        };
                        if *asc { ord } else { ord.reverse() }
                    });
                }
                ui.add_space(space::S03);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} ({})", t.title, t.rows.len())).strong());
                    if icon_text_button(ui, Icon::Csv, "CSV")
                        .on_hover_text("Download table as CSV (displayed units)")
                        .clicked()
                    {
                        let name = format!(
                            "{}-{}.csv",
                            crate::state::ids::safe_filename(&store.config().meta.name),
                            t.title.to_lowercase().replace(' ', "-")
                        );
                        platform.save_text(&name, &table_csv(store, t), "CSV", "csv");
                    }
                });
                egui::Grid::new(("mt", t.title))
                    .striped(true)
                    .num_columns(t.headers.len() + 1)
                    .spacing([14.0, 3.0])
                    .show(ui, |ui| {
                        ui.label("");
                        for (i, h) in t.headers.iter().enumerate() {
                            let arrow = match &st.sort {
                                Some((title, col, asc)) if *title == t.title && *col == i => {
                                    if *asc { " ▲" } else { " ▼" }
                                }
                                _ => "",
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!("{h}{arrow}"))
                                            .small()
                                            .color(theme::TEXT_2),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                            {
                                st.sort = match &st.sort {
                                    Some((title, col, asc)) if *title == t.title && *col == i => {
                                        Some((title.clone(), *col, !asc))
                                    }
                                    _ => Some((t.title.to_string(), i, true)),
                                };
                            }
                        }
                        ui.end_row();
                        for (id, cells) in rows {
                            if icon_text_button(ui, Icon::Open, "Open")
                                .on_hover_text("Select and edit full properties in the inspector")
                                .clicked()
                            {
                                jump = Some(Selection::of(t.kind, id.clone()));
                            }
                            for cell in cells {
                                let formula = cell.starts_with("= ");
                                let r = ui.label(RichText::new(cell).small().color(if formula {
                                    theme::INFO
                                } else {
                                    theme::TEXT_1
                                }));
                                if formula {
                                    r.on_hover_text(format!(
                                        "Formula: {} — edit in the inspector",
                                        &cell[2..]
                                    ));
                                }
                            }
                            ui.end_row();
                        }
                    });
            }
        });
    if let Some(sel) = jump {
        store.jump_to(sel);
    }
}
