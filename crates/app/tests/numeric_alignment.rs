//! Columns of numbers line up: the figures are tabular (`ui::fonts`) and
//! numeric cells are right-aligned, so within a column every value ends at
//! the same x (the result tables) and every number ends at the same x
//! before its unit (the inspector's values, `components::value`).
mod common;

use common::channel_fixture::{config, steady};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use openflume_app::state::result_tables::{TableContext, result_tables};
use openflume_app::state::units::si_preset;
use openflume_app::ui::components;
use openflume_app::ui::tokens::color;

/// The right edges of the painted texts equal to `text`.
fn right_edges(shapes: &[egui::epaint::ClippedShape], text: &str) -> Vec<f32> {
    let mut out = Vec::new();
    for s in shapes {
        if let egui::Shape::Text(t) = &s.shape
            && t.galley.job.text == text
        {
            out.push(t.pos.x + t.galley.rect.max.x);
        }
    }
    out
}

#[test]
fn inspector_values_end_at_one_x_before_their_units() {
    let values = [
        "225.6 kPa",
        "239 K",
        "3.288 kg/m³",
        "221,800",
        "0.3472",
        "−12.5 W",
    ];
    let mut h = Harness::builder()
        .with_size(egui::vec2(400.0, 300.0))
        .build_ui(|ui| {
            openflume_app::ui::theme::apply(ui.ctx());
            if ui.ctx().cumulative_pass_nr() == 0 {
                return;
            }
            for v in values {
                components::value(ui, v, color::TEXT_PRIMARY);
            }
        });
    h.run_steps(3);
    let shapes = &h.output().shapes;
    let edges: Vec<f32> = values
        .iter()
        .map(|v| {
            let number = components::split_value(v).0.unwrap();
            let e = right_edges(shapes, number);
            assert_eq!(e.len(), 1, "{number} painted once");
            e[0]
        })
        .collect();
    for (v, e) in values.iter().zip(&edges) {
        assert!(
            (e - edges[0]).abs() < 0.5,
            "{v} ends at {e}, not {}",
            edges[0]
        );
    }
    assert_eq!(components::split_value("—"), (None, ""));
}

#[test]
fn numeric_table_columns_have_equal_right_edges() {
    let cfg = config();
    let units = si_preset();
    let tables = result_tables(
        &steady(),
        &TableContext {
            config: &cfg,
            units: &units,
            sig_figs: 4,
            baseline: None,
        },
    );
    let table = tables[0].clone();
    let rows = table.rows.clone();
    let columns = table.columns.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1400.0, 400.0))
        .build_ui(move |ui| {
            openflume_app::ui::theme::apply(ui.ctx());
            if ui.ctx().cumulative_pass_nr() == 0 {
                return;
            }
            let mut sort = None;
            let mut out = Vec::new();
            openflume_app::ui::results::tables::show(
                ui,
                &table,
                &mut sort,
                &cfg,
                "model",
                "2026-12-16T00:00:00Z",
                &mut out,
            );
        });
    h.run_steps(4);
    // A row's y from its (unique) name in the first column.
    let row_y: Vec<f32> = rows
        .iter()
        .map(|r| {
            h.query_all_by_label(&r[0].text)
                .map(|n| n.rect())
                .min_by(|a, b| a.min.x.total_cmp(&b.min.x))
                .expect("the row's name")
                .center()
                .y
        })
        .collect();
    let mut checked = 0;
    for (ci, col) in columns.iter().enumerate() {
        if !col.numeric {
            continue;
        }
        let edges: Vec<f32> = rows
            .iter()
            .zip(&row_y)
            // A text twice in one row ("—" for two missing values) cannot
            // be told apart by its label.
            .filter(|(r, _)| {
                !r[ci].text.is_empty() && r.iter().filter(|c| c.text == r[ci].text).count() == 1
            })
            .map(|(r, y)| {
                let node = h
                    .query_all_by_label(&r[ci].text)
                    .find(|n| (n.rect().center().y - y).abs() < 2.0)
                    .unwrap_or_else(|| panic!("{} in row {y}", r[ci].text));
                node.rect().max.x
            })
            .collect();
        for e in &edges {
            assert!(
                (e - edges[0]).abs() < 0.5,
                "column {:?}: right edges {edges:?}",
                col.header
            );
        }
        checked += 1;
    }
    assert!(checked >= 3, "the node table has numeric columns");
}
