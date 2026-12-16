//! The results dock under the canvas: what a Run shows without leaving the
//! Model tab.
//!
//! * It appears with the first Run (or a restored run) and opens on every Run
//!   unless the user collapsed it this session ([`ResultsState::dock_collapsed`]);
//!   collapsed, it stays as a one-line strip with the run outcome and "Show
//!   results", so results are never hidden without a trace.
//! * Steady runs show compact Nodes / Branches tables (plus Solids and
//!   Conductors); a row click selects the element on the canvas.  Transient
//!   runs show the plot.
//! * ⤢ opens the Results tab, which is the maximised dock.
//!
//! [`ResultsState::dock_collapsed`]: crate::state::store::ResultsState::dock_collapsed

use egui::{Id, RichText, Sense, Ui};

use super::widgets::{pill, tone_color};
use super::{Displayed, ResultsAction, ResultsUi, tables};
use crate::state::analysis_shell::run_strip_view;
use crate::state::provenance::iso_now;
use crate::state::result_tables::{ResultTableData, TableContext, compact_result_tables};
use crate::state::selection::Selection;
use crate::state::solve::SolveOutput;
use crate::state::store::{RunStatus, Store};
use crate::state::workspace::AppTab;
use crate::ui::components as c;
use crate::ui::icons::{Icon, icon_button, icon_text_button, relabel};
use crate::ui::theme;
use crate::ui::tokens::{color, font, radius, size, space, stroke};

/// Below this central height the dock only ever shows its strip: the canvas
/// must keep room to be usable.
const DOCK_MIN_TOTAL: f32 = 380.0;
/// The canvas never gets shorter than this beside an open dock.
const CANVAS_MIN_HEIGHT: f32 = 200.0;
/// The canvas header above it (the dock shares the column with both).
const CANVAS_HEADER: f32 = crate::ui::tokens::size::CONTROL_SM;
const ROW_HEIGHT: f32 = 20.0;
/// The dock height a transient view needs for a readable chart: its header,
/// the view chips, one legend row and the x axis (about 200 px together)
/// around a data area of about 180 px.  Short windows give the dock this
/// much (the canvas keeps [`CANVAS_MIN_HEIGHT`]); tall ones a third or more.
/// (400 since the design-system type, whose 32 / 24 px rows set the dock's
/// chrome taller than egui's defaults did.)
const DOCK_FOR_CHART: f32 = 400.0;
/// The dock's share of the central height on a tall window.
const DOCK_SHARE: f32 = 0.38;
/// Width of a numeric column of the compact tables.
const VALUE_COL: f32 = 76.0;
/// The name column of a compact table is never narrower than this.
const NAME_MIN: f32 = 80.0;

/// True when the dock has something to show: a run in flight, a displayed or
/// live result, or a failed / cancelled run to explain.
pub fn dock_visible(store: &Store) -> bool {
    let r = store.results();
    r.is_running()
        || r.result.is_some()
        || r.live_result.is_some()
        || matches!(r.run_status, RunStatus::Error | RunStatus::Cancelled)
}

/// Draw the dock at the bottom of `ui` (the Model tab's central area); the
/// canvas takes what is left.
pub fn show(ui: &mut Ui, store: &mut Store, st: &mut ResultsUi) -> Vec<ResultsAction> {
    let mut out = Vec::new();
    if !dock_visible(store) {
        return out;
    }
    super::time_control::tick(ui, store, &mut st.playback);
    let total_h = ui.available_height();
    let too_short = total_h < DOCK_MIN_TOTAL;
    if store.results().dock_collapsed || too_short {
        egui::TopBottomPanel::bottom(Id::new("results-dock-strip"))
            .resizable(false)
            .frame(theme::bar_frame(theme::BG_1))
            .show_inside(ui, |ui| strip(ui, store, too_short));
        return out;
    }
    let max_h = (total_h - CANVAS_MIN_HEIGHT - CANVAS_HEADER).max(160.0);
    // A chart needs more height than the steady tables: the two forms are
    // separate panels, so each opens at its own height and keeps its own
    // resize.
    let chart = super::displayed(store)
        .is_some_and(|d| !matches!(*d.shown, SolveOutput::Steady(_)) || store.results().dock_plot);
    egui::TopBottomPanel::bottom(Id::new(("results-dock", chart)))
        .resizable(true)
        .default_height(dock_default_height(total_h, chart))
        .height_range(140.0..=max_h)
        .frame(theme::dock_frame().inner_margin(egui::Margin {
            left: theme::DOCK_MARGIN,
            right: theme::DOCK_MARGIN,
            top: 0,
            bottom: space::m(space::S02),
        }))
        .show_inside(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let hovered = ui.rect_contains_pointer(ui.max_rect());
            super::time_control::keys(ui, store, &mut st.playback, hovered);
            let shown = super::displayed(store);
            c::row(ui, size::CONTROL_SM, |ui| {
                header(ui, store, st, shown.as_ref());
            });
            body(ui, store, st, shown.as_ref(), &mut out);
        });
    out
}

/// The dock's opening height for a central area `total_h` tall: a third or
/// more of it, at least enough for a readable chart when it shows one, and
/// never so much that the canvas drops below [`CANVAS_MIN_HEIGHT`].
pub fn dock_default_height(total_h: f32, chart: bool) -> f32 {
    let max_h = (total_h - CANVAS_MIN_HEIGHT - CANVAS_HEADER).max(160.0);
    let want = total_h * DOCK_SHARE;
    let want = if chart {
        want.max(DOCK_FOR_CHART)
    } else {
        want
    };
    want.clamp(180.0, max_h)
}

/// The narrowest a compact table is laid out side by side with another.
const TABLE_MIN_WIDTH: f32 = 200.0;
/// Width of the findings menu.
const FINDINGS_MENU_WIDTH: f32 = 320.0;

/// The run's title and outcome pill, as the Results tab shows them.
fn outcome(ui: &mut Ui, store: &Store, shown: Option<&Displayed>) {
    let strip = run_strip_view(&super::strip_state(store, shown));
    ui.label(theme::text(
        &font::BODY,
        &strip.title,
        color::TEXT_SECONDARY,
    ))
    .on_hover_text("The run on display (pick another in the Results tab)");
    if let Some(t) = strip.outcome_text {
        pill(ui, t, tone_color(strip.outcome_tone));
    }
    if strip.stale {
        pill(ui, "stale", theme::WARN)
            .on_hover_text("The model changed after this run: rerun before using these values");
    }
}

/// The collapsed (or squeezed) dock: one line with the outcome and the way
/// back.
fn strip(ui: &mut Ui, store: &mut Store, too_short: bool) {
    c::row(ui, size::CONTROL_SM, |ui| {
        ui.label(theme::text(
            &font::HEADING_01,
            "Results",
            color::TEXT_PRIMARY,
        ));
        let shown = super::displayed(store);
        outcome(ui, store, shown.as_ref());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::OpenTab,
                "Open in the Results tab: the full plots, tables and diary",
            )
            .clicked()
            {
                store.set_active_tab(AppTab::Results);
            }
            if too_short {
                ui.label(theme::text(
                    &font::LABEL,
                    "window too short for the dock",
                    color::TEXT_HELPER,
                ));
            } else if icon_text_button(ui, Icon::CaretRight, "Show results")
                .on_hover_text("Expand the results dock")
                .clicked()
            {
                store.set_dock_collapsed(false);
            }
        });
    });
}

fn header(ui: &mut Ui, store: &mut Store, st: &mut ResultsUi, shown: Option<&Displayed>) {
    ui.label(theme::text(
        &font::HEADING_01,
        "Results",
        color::TEXT_PRIMARY,
    ));
    outcome(ui, store, shown);
    if shown.is_some_and(|d| !d.is_live && matches!(*d.shown, SolveOutput::Transient(_))) {
        ui.add_space(space::S03);
        // Room for ⌄, ⤢ and a findings count on the right.
        let findings = shown
            .and_then(super::findings_of)
            .is_some_and(|f| !f.is_empty());
        let reserve = 2.0 * (size::CONTROL_XS + space::S02)
            + space::S04
            + if findings {
                space::S09 + space::S07
            } else {
                0.0
            };
        super::time_control::show(ui, store, &mut st.playback, reserve);
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if icon_button(
            ui,
            Icon::CaretDown,
            "Collapse results: keep only this line (stays collapsed for this session)",
        )
        .clicked()
        {
            store.set_dock_collapsed(true);
        }
        if icon_button(
            ui,
            Icon::OpenTab,
            "Open in the Results tab: the full plots, tables and diary",
        )
        .clicked()
        {
            store.set_active_tab(AppTab::Results);
        }
        if let Some(d) = shown
            && let Some(f) = super::findings_of(d)
            && !f.is_empty()
        {
            let n = f.len();
            let r = ui.menu_button(
                theme::text(
                    &font::LABEL,
                    format!("{n} finding{}", if n == 1 { "" } else { "s" }),
                    color::SUPPORT_WARNING,
                ),
                |ui| {
                    ui.set_min_width(FINDINGS_MENU_WIDTH);
                    if let Some(sel) = super::findings::show(ui, &f) {
                        store.jump_to(sel);
                        ui.close();
                    }
                },
            );
            relabel(&r.response, egui::WidgetType::Button, "Findings", None);
        }
    });
}

fn body(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut ResultsUi,
    shown: Option<&Displayed>,
    out: &mut Vec<ResultsAction>,
) {
    let r = store.results();
    if r.run_status == RunStatus::Error {
        let msg = match r.validation_errors.first() {
            Some(e) => format!("Run failed — {e}"),
            None => "The run failed before producing results.".into(),
        };
        ui.label(RichText::new(msg).color(theme::DANGER));
        return;
    }
    let Some(d) = shown else {
        ui.label(
            RichText::new("Solving… the results appear here as they arrive.").color(theme::TEXT_2),
        );
        return;
    };
    let steady = matches!(&*d.shown, SolveOutput::Steady(_));
    if steady && !store.results().dock_plot {
        super::table_views_row(ui, store, st, d);
        ui.add_space(theme::SPACE_SM);
        steady_tables(ui, store, st, d, out);
    } else {
        let bottom = ui.max_rect().bottom() - theme::SPACE_SM;
        egui::ScrollArea::vertical()
            .id_salt("dock-plot")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                super::plots_for(ui, store, st, d, steady, Some(bottom), out)
            });
    }
}

/// The steady dock view: compact tables, two per row.
fn steady_tables(
    ui: &mut Ui,
    store: &mut Store,
    st: &mut ResultsUi,
    d: &Displayed,
    out: &mut Vec<ResultsAction>,
) {
    let units = store.prefs.units.clone();
    let baseline = store.baseline_record().map(|b| b.result.clone());
    let tables = compact_result_tables(
        &d.shown,
        &TableContext {
            config: &d.config,
            units: &units,
            sig_figs: store.prefs.sig_figs,
            baseline: baseline.as_deref(),
        },
    );
    let selection = store.selection().clone();
    let reveal = st.dock_revealed.as_ref() != Some(&selection);
    st.dock_revealed = Some(selection.clone());
    let mut select: Option<Selection> = None;
    egui::ScrollArea::vertical()
        .id_salt("dock-tables")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let gap = theme::SPACE_LG;
            // Side by side when both fit, else one per row.
            let per_row = if ui.available_width() < 2.0 * TABLE_MIN_WIDTH + gap {
                1
            } else {
                2
            };
            for pair in tables.chunks(per_row) {
                let w = (ui.available_width() - gap * (per_row - 1) as f32) / per_row as f32;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for t in pair {
                        ui.allocate_ui_with_layout(
                            egui::vec2(w, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(w);
                                let sort = st.table_sorts.entry(format!("dock-{}", t.name)).or_default();
                                if let Some(s) = compact_table(ui, t, sort, &selection, reveal) {
                                    select = Some(s);
                                }
                            },
                        );
                    }
                });
                ui.add_space(theme::SPACE_MD);
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Click a row to select it on the diagram · values follow Units and Precision")
                        .small()
                        .color(theme::TEXT_3),
                );
                if icon_text_button(ui, Icon::Csv, "Tables CSV")
                    .on_hover_text("Download every table as CSV (displayed units, provenance header)")
                    .clicked()
                {
                    let now = iso_now();
                    let text = tables
                        .iter()
                        .map(|t| {
                            let order = t.sorted_order(None);
                            format!("# {}\n{}", t.title, t.csv_with_provenance(&order, &d.config, &now))
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    out.push(ResultsAction::Export {
                        name: format!(
                            "{}-tables.csv",
                            crate::state::ids::safe_filename(&d.config.meta.name)
                        ),
                        text,
                        filter: "CSV",
                        ext: "csv",
                    });
                }
            });
        });
    if let Some(s) = select {
        store.set_selection(s);
    }
}

/// One compact table: a clickable header row (sort) and one row per element;
/// the selected element's row is highlighted, and scrolled into view when
/// `reveal` (a new selection).  Returns the clicked row's selection.
fn compact_table(
    ui: &mut Ui,
    t: &ResultTableData,
    sort: &mut tables::SortState,
    selection: &Selection,
    reveal: bool,
) -> Option<Selection> {
    let id_col = t.columns.iter().position(|c| c.key == "id")?;
    let mut shown: Vec<usize> = (0..t.columns.len()).filter(|&i| i != id_col).collect();
    let width = ui.available_width();
    // A narrow table keeps the name and the value columns that fit; the
    // rest stay in the Results tab's full tables.
    let fit = ((width - NAME_MIN) / VALUE_COL).floor().max(1.0) as usize;
    shown.truncate(1 + fit);
    let name_w = (width - VALUE_COL * (shown.len().saturating_sub(1)) as f32).max(NAME_MIN);
    let col_x = |k: usize| -> (f32, f32) {
        // (left, width) of the k-th shown column, relative to the row.
        if k == 0 {
            (0.0, name_w)
        } else {
            (name_w + VALUE_COL * (k - 1) as f32, VALUE_COL)
        }
    };
    ui.label(RichText::new(t.title).strong());
    let font = egui::TextStyle::Small.resolve(ui.style());
    // The header's place; it is drawn after the rows, pinned to the top of
    // the dock's scroll area while its rows scroll under it.
    let (header_slot, _) = ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), Sense::hover());
    let mut clicked = None;
    for ri in t.sorted_order(*sort) {
        let row = &t.rows[ri];
        let id = &row[id_col].text;
        let sel = t.entity.selection(id);
        let selected = &sel == selection;
        let (rect, r) = ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), Sense::click());
        if selected {
            if reveal {
                // The least scroll that shows it: a click on a visible row
                // does not move the table.
                r.scroll_to_me(None);
            }
            ui.painter()
                .rect_filled(rect, radius::CONTROL, color::HIGHLIGHT);
        } else if r.hovered() {
            ui.painter()
                .rect_filled(rect, radius::CONTROL, color::LAYER_HOVER_01);
        }
        for (k, &ci) in shown.iter().enumerate() {
            let (x, w) = col_x(k);
            let cell =
                egui::Rect::from_min_size(rect.min + egui::vec2(x, 0.0), egui::vec2(w, ROW_HEIGHT));
            let job = tables::cell_job(&row[ci], theme::TEXT_1, &font);
            paint_job(ui, cell, job, k > 0);
        }
        let values: Vec<String> = shown
            .iter()
            .skip(1)
            .map(|&ci| format!("{} {}", t.columns[ci].header, row[ci].text))
            .collect();
        let name = row[shown[0]].shown();
        relabel(
            &r,
            egui::WidgetType::SelectableLabel,
            &format!("{name}: {}", values.join(", ")),
            Some(selected),
        );
        if r.clicked() {
            clicked = Some(sel);
        }
    }
    let top = tables::pinned_top(
        header_slot.top(),
        ui.clip_rect().top(),
        ui.min_rect().bottom(),
        ROW_HEIGHT,
    );
    let rect = header_slot.translate(egui::vec2(0.0, top - header_slot.top()));
    // Pinned or not, the header is the dock's own surface (opaque, so rows
    // scroll under it) with a separator under it, as an iOS list header.
    ui.painter()
        .rect_filled(rect, radius::NONE, color::LAYER_01);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - stroke::BORDER / 2.0,
        stroke::border(color::BORDER_SUBTLE_01),
    );
    for (k, &ci) in shown.iter().enumerate() {
        let (x, w) = col_x(k);
        let cell =
            egui::Rect::from_min_size(rect.min + egui::vec2(x, 0.0), egui::vec2(w, ROW_HEIGHT));
        let r = ui.interact(cell, Id::new(("dock-th", &t.name, ci)), Sense::click());
        let arrow = match *sort {
            Some((i, true)) if i == ci => " ▲",
            Some((i, false)) if i == ci => " ▼",
            _ => "",
        };
        let text = format!("{}{arrow}", t.columns[ci].header);
        paint_cell(ui, cell, &text, k > 0, theme::TEXT_3, &font);
        relabel(
            &r,
            egui::WidgetType::Button,
            &format!("Sort by {}", t.columns[ci].header),
            None,
        );
        if r.clicked() {
            *sort = match *sort {
                Some((i, true)) if i == ci => Some((ci, false)),
                _ => Some((ci, true)),
            };
        }
    }
    clicked
}

fn paint_cell(
    ui: &Ui,
    cell: egui::Rect,
    text: &str,
    right: bool,
    color: egui::Color32,
    font: &egui::FontId,
) {
    let job = egui::text::LayoutJob::simple_singleline(text.to_string(), font.clone(), color);
    paint_job(ui, cell, job, right);
}

fn paint_job(ui: &Ui, cell: egui::Rect, job: egui::text::LayoutJob, right: bool) {
    let inner = cell.shrink2(egui::vec2(6.0, 0.0));
    let color = theme::TEXT_1;
    let galley = ui.painter().layout_job(job);
    let x = if right {
        inner.right() - galley.size().x
    } else {
        inner.left()
    };
    ui.painter().with_clip_rect(inner).galley(
        egui::pos2(x, cell.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
}
