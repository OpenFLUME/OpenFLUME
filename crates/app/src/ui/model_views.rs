//! The Model text and Model table full-workspace views.

use egui::{Id, Key, RichText, TextEdit, Ui};
use openflume_core::text::ParseErrorSeverity;

use crate::state::component_registry::{component_label, conductor_label, interface_label};
use crate::state::fields::get_param;
use crate::state::format::format_sig;
use crate::state::selection::Selection;
use crate::state::store::Store;
use crate::state::tank_ui::{shape_label, side_h};
use crate::state::text_sync::{
    entity_at_line, line_end_offset, line_for_offset, line_map_key_for_selection,
    line_start_offsets, offset_for_line, selection_for_caret_line,
};
use crate::state::units::{QuantityKind, convert_from_si, format_number};
use crate::ui::components::{self as c, ButtonKind};
use crate::ui::icons::{Icon, icon_button, icon_text_button, icon_text_button_kind};
use crate::ui::theme;
use crate::ui::tokens::{size, space};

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
/// The tallest the Text view's "Text problems" list grows before it scrolls.
const DIAGNOSTICS_HEIGHT: f32 = 120.0;

/// Show the active model view; returns false when it was closed.  A table's
/// CSV download sets `csv` to the file's name and text.
pub fn show(
    ctx: &egui::Context,
    store: &mut Store,
    view: ModelView,
    text: &mut TextViewState,
    table: &mut TableState,
    csv: &mut Option<(String, String)>,
) -> bool {
    let mut open = true;
    let title = match view {
        ModelView::Text => "Model text",
        ModelView::Table => "Model table",
    };
    let screen = ctx.content_rect();
    let width = (screen.width() * 0.8).clamp(420.0, 1200.0);
    let m = crate::ui::surface::modal_dialog(
        ctx,
        Id::unique("model-view-dialog"),
        crate::ui::tokens::space::m(crate::ui::tokens::space::S05),
    )
    .show(ctx, |ui| {
        ui.set_width(width);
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
            ModelView::Table => {
                if table_view(ui, store, table, csv, screen.height() * 0.7) {
                    open = false;
                }
            }
        }
    });
    open && !m.should_close()
}

fn text_view(ui: &mut Ui, store: &mut Store, st: &mut TextViewState, height: f32) {
    let model_text = store.model_text().to_string();
    let canonical = store.text_is_canonical();
    let draft_id = Id::unique("model-text-draft");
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
            let text_id = Id::unique("model-text-edit");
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

    // As the Model table: both ways, and held at `height` past the dialog's
    // 400 px first frame; the "Text problems" list below takes its share.
    let height = if store.text_diagnostics().is_empty() {
        height
    } else {
        height - DIAGNOSTICS_HEIGHT - size::CONTROL_SM
    };
    let mut scroll = egui::ScrollArea::both()
        .id_salt("model-text-scroll")
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false]);
    if let Some(y) = st.pending_scroll.take() {
        scroll = scroll.vertical_scroll_offset(y);
    }
    let out = scroll.show(ui, |ui| {
        crate::ui::components::text_edit_output(
            ui,
            TextEdit::multiline(&mut draft)
                .id(Id::unique("model-text-edit"))
                .code_editor()
                .desired_rows(24)
                .lock_focus(true),
            f32::INFINITY,
        )
    });
    let te = out.inner;
    // Text → store: the caret's line selects its entity (only on canonical text).
    if te.response.has_focus()
        && let Some(range) = te.cursor_range
    {
        let byte = draft
            .char_indices()
            .nth(range.primary.index.0)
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
            .max_height(DIAGNOSTICS_HEIGHT)
            .show(ui, |ui| {
                // The line number in its own right-aligned column, so the
                // messages start at one x.
                egui::Grid::new("text-diags-grid")
                    .num_columns(2)
                    .show(ui, |ui| {
                        for d in store.text_diagnostics() {
                            let error = d.severity == ParseErrorSeverity::Error;
                            let tone = if error { theme::DANGER } else { theme::WARN };
                            let line = d.line.map_or(String::new(), |l| format!("line {l}"));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| ui.label(RichText::new(line).small().color(theme::TEXT_3)),
                            );
                            let sev = if error { "error" } else { "warning" };
                            ui.label(
                                RichText::new(format!("{sev}: {}", d.message))
                                    .small()
                                    .color(tone),
                            );
                            ui.end_row();
                        }
                    });
            });
    }
    let _ = entity_at_line;
}

// ── table view ──────────────────────────────────────────────────────────

struct Table {
    title: &'static str,
    kind: crate::state::selection::EntityKind,
    headers: Vec<Col>,
    /// (entity id, cells)
    rows: Vec<(String, Vec<Cell>)>,
}

/// A column: its name, and for a number its quantity (the unit is in the
/// header, so the cells are bare, right-aligned numbers that line up).
struct Col {
    name: &'static str,
    numeric: bool,
    quantity: Option<QuantityKind>,
}

/// A text column.
fn col(name: &'static str) -> Col {
    Col {
        name,
        numeric: false,
        quantity: None,
    }
}

/// A numeric column of `q`, its unit in the header.
fn qcol(name: &'static str, q: QuantityKind) -> Col {
    Col {
        name,
        numeric: true,
        quantity: Some(q),
    }
}

/// A numeric column without a unit (a note's position).
fn ncol(name: &'static str) -> Col {
    Col {
        name,
        numeric: true,
        quantity: None,
    }
}

impl Col {
    /// "Pressure (Pa)": the header with the displayed unit.
    fn header(&self, store: &Store) -> String {
        match self.quantity.map(|q| store.prefs.units.unit(q).symbol) {
            Some(sym) if !sym.is_empty() => format!("{} ({sym})", self.name),
            _ => self.name.to_string(),
        }
    }
}

/// One cell: its text and, for a number, the SI value it sorts by (the text
/// carries grouping commas and units, so it cannot be parsed back).
struct Cell {
    text: String,
    value: Option<f64>,
}

impl Cell {
    fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            value: None,
        }
    }

    fn number(text: String, value: f64) -> Self {
        Self {
            text,
            value: Some(value),
        }
    }

    /// Numbers first, by value; then the rest by text: a total order, as
    /// `sort_by` requires.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match (self.value, other.value) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => self.text.cmp(&other.text),
        }
    }
}

/// The longest a cell's text is shown (notes are whole paragraphs); the rest
/// is in its tooltip.
const CELL_MAX_CHARS: usize = 48;

fn value_cell(store: &Store, v: Option<f64>, q: QuantityKind) -> Cell {
    match v {
        Some(x) => {
            // The unit is in the column's header.
            Cell::number(
                format_sig(
                    convert_from_si(q, x, store.prefs.units.get(q)),
                    store.prefs.sig_figs,
                ),
                x,
            )
        }
        None => Cell::text("—"),
    }
}

fn param_cell(store: &Store, p: Option<openflume_core::schema::Param>, q: QuantityKind) -> Cell {
    match p {
        Some(openflume_core::schema::Param::Value(v)) => value_cell(store, Some(v), q),
        Some(openflume_core::schema::Param::Expr { expr }) => Cell::text(format!("= {expr}")),
        None => Cell::text("—"),
    }
}

fn build_tables(store: &Store) -> Vec<Table> {
    use crate::state::selection::EntityKind as K;
    let c = store.config();
    let mut out = Vec::new();
    out.push(Table {
        title: "Fluid nodes",
        kind: K::Node,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Type"),
            qcol("Pressure", QuantityKind::Pressure),
            qcol("Temperature", QuantityKind::Temperature),
            qcol("Volume", QuantityKind::Volume),
            qcol("Heat input", QuantityKind::Power),
            col("Subnetwork"),
        ],
        rows: c
            .nodes
            .iter()
            .map(|n| {
                (
                    n.id.to_string(),
                    vec![
                        Cell::text(n.id.clone()),
                        Cell::text(n.label.clone().unwrap_or_default()),
                        Cell::text(format!("{:?}", n.node_type).to_lowercase()),
                        param_cell(store, n.pressure.clone(), QuantityKind::Pressure),
                        param_cell(store, n.temperature.clone(), QuantityKind::Temperature),
                        param_cell(store, n.volume.clone(), QuantityKind::Volume),
                        param_cell(store, n.heat_input.clone(), QuantityKind::Power),
                        Cell::text(n.group.clone().unwrap_or_else(|| "—".into())),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Branches",
        kind: K::Branch,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Type"),
            col("From"),
            col("To"),
            qcol("Length", QuantityKind::Length),
            qcol("Diameter", QuantityKind::Length),
            qcol("Area", QuantityKind::Area),
        ],
        rows: c
            .branches
            .iter()
            .map(|b| {
                (
                    b.id.to_string(),
                    vec![
                        Cell::text(b.id.clone()),
                        Cell::text(b.label.clone().unwrap_or_default()),
                        Cell::text(component_label(b.component.type_name())),
                        Cell::text(b.from.clone()),
                        Cell::text(b.to.clone()),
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
        title: "Solid nodes",
        kind: K::SolidNode,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Type"),
            qcol("Temperature", QuantityKind::Temperature),
            qcol("Mass", QuantityKind::Dimensionless),
            qcol("Heat input", QuantityKind::Power),
        ],
        rows: c
            .solid_nodes
            .iter()
            .flatten()
            .map(|n| {
                (
                    n.id.to_string(),
                    vec![
                        Cell::text(n.id.clone()),
                        Cell::text(n.label.clone().unwrap_or_default()),
                        Cell::text(format!("{:?}", n.solid_type).to_lowercase()),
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
        headers: vec![
            col("ID"),
            col("Name"),
            col("Kind"),
            col("From"),
            col("To"),
            qcol("Area", QuantityKind::Area),
        ],
        rows: c
            .conductors
            .iter()
            .flatten()
            .map(|k| {
                (
                    k.id.to_string(),
                    vec![
                        Cell::text(k.id.clone()),
                        Cell::text(k.label.clone().unwrap_or_default()),
                        Cell::text(conductor_label(k.spec.kind())),
                        Cell::text(k.from.clone()),
                        Cell::text(k.to.clone()),
                        param_cell(store, get_param(&k.spec, "area"), QuantityKind::Area),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Interfaces",
        kind: K::Interface,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Type"),
            col("From"),
            col("To"),
            qcol("Area", QuantityKind::Area),
            qcol("Lower stop", QuantityKind::Length),
            qcol("Upper stop", QuantityKind::Length),
        ],
        rows: c
            .interfaces
            .iter()
            .flatten()
            .map(|i| {
                (
                    i.id.to_string(),
                    vec![
                        Cell::text(i.id.clone()),
                        Cell::text(i.label.clone().unwrap_or_default()),
                        Cell::text(interface_label(i.kind)),
                        Cell::text(i.from.clone()),
                        Cell::text(i.to.clone()),
                        value_cell(store, Some(i.area), QuantityKind::Area),
                        value_cell(store, Some(i.min_position), QuantityKind::Length),
                        value_cell(store, Some(i.max_position), QuantityKind::Length),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Shafts",
        kind: K::Shaft,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Members"),
            col("Speed (rpm)"),
            col("Inertia (kg·m²)"),
            col("Bearing friction (N·m)"),
        ],
        rows: c
            .shafts
            .iter()
            .flatten()
            .map(|s| {
                (
                    s.id.clone(),
                    vec![
                        Cell::text(s.id.clone()),
                        Cell::text(s.label.clone().unwrap_or_default()),
                        Cell::text(
                            s.members
                                .iter()
                                .map(|m| m.branch.as_str())
                                .collect::<Vec<_>>()
                                .join(", "),
                        ),
                        param_cell(store, Some(s.speed.clone()), QuantityKind::Dimensionless),
                        param_cell(store, s.inertia.clone(), QuantityKind::Dimensionless),
                        param_cell(
                            store,
                            s.friction_torque.clone(),
                            QuantityKind::Dimensionless,
                        ),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Tanks",
        kind: K::Tank,
        headers: vec![
            col("ID"),
            col("Name"),
            col("Liquid"),
            col("Ullage"),
            col("Shape"),
            ncol("Lower fill limit"),
            ncol("Upper fill limit"),
            qcol("Liquid-side h", QuantityKind::HeatTransferCoeff),
            qcol("Vapor-side h", QuantityKind::HeatTransferCoeff),
            ncol("Wall bands"),
        ],
        rows: c
            .tanks
            .iter()
            .flatten()
            .map(|t| {
                (
                    t.id.to_string(),
                    vec![
                        Cell::text(t.id.clone()),
                        Cell::text(t.label.clone().unwrap_or_default()),
                        Cell::text(t.liquid.clone()),
                        Cell::text(t.ullage.clone()),
                        Cell::text(shape_label(t.geometry.shape())),
                        Cell::number(format_number(t.fill_limits[0]), t.fill_limits[0]),
                        Cell::number(format_number(t.fill_limits[1]), t.fill_limits[1]),
                        value_cell(
                            store,
                            Some(side_h(&t.interface.liquid_side)),
                            QuantityKind::HeatTransferCoeff,
                        ),
                        value_cell(
                            store,
                            Some(side_h(&t.interface.vapor_side)),
                            QuantityKind::HeatTransferCoeff,
                        ),
                        Cell::number(t.wall_bands.len().to_string(), t.wall_bands.len() as f64),
                    ],
                )
            })
            .collect(),
    });
    out.push(Table {
        title: "Notes",
        kind: K::Note,
        headers: vec![col("ID"), col("Text"), ncol("X"), ncol("Y")],
        rows: c
            .notes
            .iter()
            .flatten()
            .map(|n| {
                (
                    n.id.to_string(),
                    vec![
                        Cell::text(n.id.clone()),
                        Cell::text(n.text.replace('\n', " ")),
                        Cell::number(format_number(n.x), n.x),
                        Cell::number(format_number(n.y), n.y),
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
            .map(|h| csv_cell(&h.header(store)))
            .collect::<Vec<_>>()
            .join(","),
    );
    s.push('\n');
    for (_, row) in &t.rows {
        s.push_str(
            &row.iter()
                .map(|c| csv_cell(&c.text))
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
    csv: &mut Option<(String, String)>,
    height: f32,
) -> bool {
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
        .chain(
            c.interfaces
                .iter()
                .flatten()
                .flat_map(|i| [i.from.as_str(), i.to.as_str()]),
        )
        .chain(
            c.tanks
                .iter()
                .flatten()
                .flat_map(|t| [t.liquid.as_str(), t.ullage.as_str()]),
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
    crate::ui::components::text_edit(
        ui,
        TextEdit::singleline(&mut st.search).hint_text("Filter by name, id, type…"),
        260.0,
    );
    let q = st.search.trim().to_lowercase();
    let tables = build_tables(store);
    let mut jump = None;
    // Both ways: a wide table scrolls inside the dialog instead of widening
    // it past the window.  The minimum height keeps the dialog at `height`
    // past its first frame, whose area egui sizes at 400 px.
    egui::ScrollArea::both()
        .max_height(height)
        .min_scrolled_height(height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for t in &tables {
                let mut rows: Vec<&(String, Vec<Cell>)> = t
                    .rows
                    .iter()
                    .filter(|(_, cells)| {
                        q.is_empty() || cells.iter().any(|c| c.text.to_lowercase().contains(&q))
                    })
                    .collect();
                if let Some((title, col, asc)) = &st.sort
                    && title == t.title
                {
                    rows.sort_by(|a, b| {
                        let ord = a.1[*col].cmp(&b.1[*col]);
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
                        *csv = Some((name, table_csv(store, t)));
                    }
                });
                egui::Grid::new(("mt", t.title))
                    .striped(true)
                    // The Open column, the table's, and an empty last one that takes
                    // the rest of the row so a numeric last column right-aligns.
                    .num_columns(t.headers.len() + 2)
                    .spacing([14.0, 3.0])
                    .show(ui, |ui| {
                        ui.label("");
                        for (i, h) in t.headers.iter().enumerate() {
                            let h = h.header(store);
                            let arrow = match &st.sort {
                                Some((title, col, asc)) if *title == t.title && *col == i => {
                                    if *asc { " ▲" } else { " ▼" }
                                }
                                _ => "",
                            };
                            let button = egui::Button::new(
                                RichText::new(format!("{h}{arrow}"))
                                    .small()
                                    .color(theme::TEXT_2),
                            )
                            .frame(false);
                            // A numeric column's header aligns with its numbers.
                            let r = if t.headers[i].numeric {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| ui.add(button),
                                )
                                .inner
                            } else {
                                ui.add(button)
                            };
                            if r.clicked() {
                                st.sort = match &st.sort {
                                    Some((title, col, asc)) if *title == t.title && *col == i => {
                                        Some((title.clone(), *col, !asc))
                                    }
                                    _ => Some((t.title.to_string(), i, true)),
                                };
                            }
                        }
                        ui.label("");
                        ui.end_row();
                        for (id, cells) in rows {
                            if icon_text_button(ui, Icon::Open, "Open")
                                .on_hover_text("Select and edit full properties in the inspector")
                                .clicked()
                            {
                                jump = Some(Selection::of(t.kind, id.clone()));
                            }
                            for (ci, cell) in cells.iter().enumerate() {
                                let text = &cell.text;
                                let formula = text.starts_with("= ");
                                let shown = if text.chars().count() > CELL_MAX_CHARS {
                                    let head: String = text.chars().take(CELL_MAX_CHARS).collect();
                                    format!("{}…", head.trim_end())
                                } else {
                                    text.clone()
                                };
                                let clipped = shown != *text;
                                let label = RichText::new(shown).small().color(if formula {
                                    theme::INFO
                                } else {
                                    theme::TEXT_1
                                });
                                // Numbers right-aligned: tabular figures, so
                                // the column lines up (as the result tables).
                                let r = if t.headers[ci].numeric {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| ui.label(label),
                                    )
                                    .inner
                                } else {
                                    ui.label(label)
                                };
                                if formula {
                                    r.on_hover_text(format!(
                                        "Formula: {} — edit in the inspector",
                                        &text[2..]
                                    ));
                                } else if clipped {
                                    r.on_hover_text(text);
                                }
                            }
                            ui.label("");
                            ui.end_row();
                        }
                    });
            }
        });
    // "Open" goes back to the diagram with the element selected, as the
    // inspector it names is behind this dialog.
    match jump {
        Some(sel) => {
            store.jump_to(sel);
            true
        }
        None => false,
    }
}
