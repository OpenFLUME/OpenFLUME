//! Result tables: sortable headers, copy-CSV and download-CSV (display units,
//! provenance header).  The data is built by `state::result_tables`.

use egui::text::{LayoutJob, TextFormat};
use egui::{RichText, Ui};
use openflume_core::schema::NetworkConfig;

use super::ResultsAction;
use crate::state::ids::safe_filename;
use crate::state::result_tables::{DETAIL_SEPARATOR, ResultTableData, TableCell};
use crate::ui::icons::{Icon, icon_text_button};
use crate::ui::theme;
use crate::ui::tokens::space;

pub type SortState = Option<(usize, bool)>;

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
            egui::Grid::new(("table", &table.name))
                .striped(true)
                .num_columns(table.columns.len())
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
                        let r = ui.add(
                            egui::Label::new(
                                RichText::new(format!("{}{arrow}", c.header))
                                    .strong()
                                    .small(),
                            )
                            .sense(egui::Sense::click()),
                        );
                        if r.clicked() {
                            *sort = match *sort {
                                Some((i, true)) if i == ci => Some((ci, false)),
                                _ => Some((ci, true)),
                            };
                        }
                    }
                    ui.end_row();
                    for &ri in &order {
                        for (ci, cell) in table.rows[ri].iter().enumerate() {
                            let text = cell_job(cell, ui.visuals().text_color(), &font);
                            // Numbers in Plex Sans too: its figures are
                            // tabular, so a right-aligned column lines up
                            // (the last column would take the rest of the
                            // row, so it stays left-aligned).
                            let last = ci + 1 == table.columns.len();
                            let r = if table.columns[ci].numeric && !last {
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
                        ui.end_row();
                    }
                });
        });
    ui.add_space(space::S03);
}
