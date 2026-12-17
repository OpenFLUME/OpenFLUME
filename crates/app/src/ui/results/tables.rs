//! Result tables: sortable headers, copy-CSV and download-CSV (display units,
//! provenance header).  The data is built by `state::result_tables`.

use egui::text::{LayoutJob, TextFormat};
use egui::{RichText, Ui};
use openflume_core::schema::NetworkConfig;

use super::ResultsAction;
use crate::state::ids::safe_filename;
use crate::state::result_tables::{DETAIL_SEPARATOR, ResultTableData, TableCell};
use crate::ui::icons::{Icon, icon_text_button, relabel};
use crate::ui::theme;
use crate::ui::tokens::{color, radius, space, stroke};

pub type SortState = Option<(usize, bool)>;

/// Where a table's header row is drawn: at its own place, or pinned to the
/// top of the scroll area's viewport once its rows scroll under it, until
/// the last row pushes it up.  `body_bottom` is the table's bottom edge.
pub fn pinned_top(natural: f32, viewport_top: f32, body_bottom: f32, height: f32) -> f32 {
    natural
        .max(viewport_top)
        .min(body_bottom - height)
        .max(natural)
}

/// A cell's text in `color`, then its detail (a repeated name's id) muted:
/// how every result table, the dock's and the Results tab's, shows a cell.
pub fn cell_job(cell: &TableCell, color: egui::Color32, font: &egui::FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(&cell.text, 0.0, TextFormat::simple(font.clone(), color));
    if let Some(d) = &cell.detail {
        job.append(
            &format!("{DETAIL_SEPARATOR}{d}"),
            0.0,
            TextFormat::simple(font.clone(), theme::TEXT_3),
        );
    }
    job
}

pub fn show(
    ui: &mut Ui,
    table: &ResultTableData,
    sort: &mut SortState,
    config: &NetworkConfig,
    model_name: &str,
    now_iso: &str,
    out: &mut Vec<ResultsAction>,
) {
    let order = table.sorted_order(*sort);
    let font = egui::TextStyle::Small.resolve(ui.style());
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} rows", table.rows.len()))
                .small()
                .color(theme::TEXT_3),
        );
        if icon_text_button(ui, Icon::Copy, "Copy CSV")
            .on_hover_text("Copy table as CSV with provenance header (displayed units)")
            .clicked()
        {
            ui.ctx()
                .copy_text(table.csv_with_provenance(&order, config, now_iso));
        }
        if icon_text_button(ui, Icon::Csv, "Download CSV")
            .on_hover_text("Download table as CSV with provenance header (displayed units)")
            .clicked()
        {
            out.push(ResultsAction::Export {
                name: format!("{}-{}.csv", safe_filename(model_name), table.name),
                text: table.csv_with_provenance(&order, config, now_iso),
                filter: "CSV",
                ext: "csv",
            });
        }
    });
    egui::ScrollArea::horizontal()
        .id_salt(("table-scroll", &table.name))
        .show(ui, |ui| {
            // The header cells only hold their place in the grid (so the
            // columns size to them); they are drawn after the rows, pinned
            // to the top of the page while the rows scroll under them.
            let mut header: Vec<(usize, egui::Rect, std::sync::Arc<egui::Galley>)> = Vec::new();
            let grid = egui::Grid::new(("table", &table.name))
                .striped(true)
                // A last, empty column takes the rest of the row, so every
                // numeric column (the last one too) can right-align.
                .num_columns(table.columns.len() + 1)
                .spacing([14.0, 3.0])
                .show(ui, |ui| {
                    for (ci, c) in table.columns.iter().enumerate() {
                        let arrow = match *sort {
                            Some((i, asc)) if i == ci => {
                                if asc {
                                    " ▲"
                                } else {
                                    " ▼"
                                }
                            }
                            _ => "",
                        };
                        let galley = egui::WidgetText::from(
                            RichText::new(format!("{}{arrow}", c.header))
                                .strong()
                                .small(),
                        )
                        .into_galley(
                            ui,
                            Some(egui::TextWrapMode::Extend),
                            f32::INFINITY,
                            egui::TextStyle::Small,
                        );
                        // A numeric column's header aligns with its numbers.
                        let rect = if c.numeric {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.allocate_exact_size(galley.size(), egui::Sense::hover())
                                    .0
                            })
                            .inner
                        } else {
                            ui.allocate_exact_size(galley.size(), egui::Sense::hover())
                                .0
                        };
                        header.push((ci, rect, galley));
                    }
                    ui.label("");
                    ui.end_row();
                    for &ri in &order {
                        for (ci, cell) in table.rows[ri].iter().enumerate() {
                            let text = cell_job(cell, ui.visuals().text_color(), &font);
                            // Numbers right-aligned: the figures are tabular
                            // (`ui::fonts`), so a column lines up.
                            let r = if table.columns[ci].numeric {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| ui.label(text),
                                )
                                .inner
                            } else {
                                ui.label(text)
                            };
                            if let Some(t) = &cell.title {
                                r.on_hover_text(t);
                            }
                        }
                        ui.label("");
                        ui.end_row();
                    }
                });
            pinned_header(ui, table, sort, &header, grid.response.rect);
        });
    ui.add_space(space::S03);
}

/// Draw the Results tab table's header row: at its place in the grid, or
/// pinned to the top of the visible page while the rows scroll under it.
/// The cells keep the grid's x positions, so header and body stay aligned.
fn pinned_header(
    ui: &mut Ui,
    table: &ResultTableData,
    sort: &mut SortState,
    header: &[(usize, egui::Rect, std::sync::Arc<egui::Galley>)],
    grid: egui::Rect,
) {
    let Some(row) = header.iter().map(|(_, r, _)| *r).reduce(|a, b| a.union(b)) else {
        return;
    };
    let row = egui::Rect::from_x_y_ranges(grid.x_range(), row.y_range());
    let top = pinned_top(row.top(), ui.clip_rect().top(), grid.bottom(), row.height());
    let dy = top - row.top();
    if dy > 0.0 {
        let band = row.translate(egui::vec2(0.0, dy));
        ui.painter()
            .rect_filled(band, radius::NONE, color::LAYER_01);
        ui.painter().hline(
            band.x_range(),
            band.bottom(),
            stroke::border(color::BORDER_SUBTLE_00),
        );
    }
    for (ci, rect, galley) in header {
        let rect = rect.translate(egui::vec2(0.0, dy));
        let r = ui.interact(
            rect,
            egui::Id::new(("result-th", &table.name, *ci)),
            egui::Sense::click(),
        );
        relabel(&r, egui::WidgetType::Label, galley.text(), None);
        ui.painter()
            .galley(rect.min, galley.clone(), ui.visuals().strong_text_color());
        if r.clicked() {
            *sort = match *sort {
                Some((i, true)) if i == *ci => Some((*ci, false)),
                _ => Some((*ci, true)),
            };
        }
    }
}
