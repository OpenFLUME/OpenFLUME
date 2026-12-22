//! The Results tab's tables as plain data: columns and rows with their display
//! text, CSV text and sort key already resolved, so the UI only lays them out
//! and the whole thing is unit-tested without a window.
//!
//! One scale per column (`resolve_scale` over the column's own values), display
//! units from the preferences, significant figures from the Precision selector.
//! A quantity the run does not publish contributes no column at all rather than
//! a column of dashes.  With a steady baseline pinned against a steady run each
//! core column gets a Δ column whose CSV keeps the RAW full-precision delta.

use std::collections::HashMap;

use openflume_core::schema::NetworkConfig;

use super::channels::{
    COMPOSITION_FIELDS, ChannelEntity, ChannelField, ChannelId, channel_field_info,
    resolve_channel_at, result_components,
};
use super::csv::{CsvValue, csv_row};
use super::format::{ScaleChoice, clamp_display_delta, format_sig, resolve_scale};
use super::provenance::provenance_comment_lines;
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences};
use openflume_core::schema::{BranchId, NodeId};

/// Published quantities each table appends beyond its hand-written core columns,
/// in column order.
const NODE_EXTRA: [ChannelField; 9] = [
    ChannelField::Quality,
    ChannelField::Enthalpy,
    ChannelField::InternalEnergy,
    ChannelField::Entropy,
    ChannelField::SpecificHeat,
    ChannelField::Viscosity,
    ChannelField::ThermalConductivity,
    ChannelField::SpeedOfSound,
    ChannelField::GasVolume,
];
const BRANCH_EXTRA: [ChannelField; 4] = [
    ChannelField::VolumetricFlow,
    ChannelField::MassFlux,
    ChannelField::DynamicPressure,
    ChannelField::Mach,
];
const CONDUCTOR_EXTRA: [ChannelField; 2] =
    [ChannelField::HeatFlux, ChannelField::HeatTransferCoeff];
/// Transient branch quantities a steady table already shows inline.
const TRANSIENT_BRANCH_CORE: [ChannelField; 3] = [
    ChannelField::Velocity,
    ChannelField::DP,
    ChannelField::Reynolds,
];

#[derive(Debug, Clone, PartialEq)]
pub struct TableColumn {
    pub key: String,
    pub header: String,
    pub csv_header: String,
    pub numeric: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub text: String,
    pub csv: String,
    /// Numeric sort key (`None` sorts first).
    pub sort: Option<f64>,
    /// Hover text.
    pub title: Option<String>,
    /// Shown muted after the text, never in the CSV or the sort: the
    /// element's id on a Name cell whose name repeats in its table.
    pub detail: Option<String>,
}

impl TableCell {
    /// What the cell shows: the text, then ` · detail` when there is one.
    pub fn shown(&self) -> String {
        match &self.detail {
            Some(d) => format!("{}{DETAIL_SEPARATOR}{d}", self.text),
            None => self.text.clone(),
        }
    }
}

/// Between a cell's text and its detail.
pub const DETAIL_SEPARATOR: &str = " · ";

impl TableCell {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        TableCell {
            csv: text.clone(),
            text,
            sort: None,
            title: None,
            detail: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultTableData {
    /// File-name part and test id: `steady-nodes`, `final-branches`, …
    pub name: String,
    pub title: &'static str,
    /// The element kind of every row (its `id` column names the element).
    pub entity: ChannelEntity,
    pub columns: Vec<TableColumn>,
    /// Rows of cells aligned with `columns`.
    pub rows: Vec<Vec<TableCell>>,
}

impl ResultTableData {
    /// The CSV body (header + rows) in the current row order.
    pub fn csv_body(&self, order: &[usize]) -> String {
        let header: Vec<CsvValue> = self
            .columns
            .iter()
            .map(|c| CsvValue::Text(&c.csv_header))
            .collect();
        let mut lines = vec![csv_row(&header)];
        for &i in order {
            let cells: Vec<CsvValue> = self.rows[i]
                .iter()
                .map(|c| CsvValue::Text(&c.csv))
                .collect();
            lines.push(csv_row(&cells));
        }
        lines.join("\n")
    }

    /// Row indices in display order for a sort (`None` = model order).
    pub fn sorted_order(&self, sort: Option<(usize, bool)>) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.rows.len()).collect();
        if let Some((col, ascending)) = sort {
            let numeric = self.columns.get(col).is_some_and(|c| c.numeric);
            order.sort_by(|&a, &b| {
                let (ca, cb) = (&self.rows[a][col], &self.rows[b][col]);
                let ord = if numeric {
                    ca.sort
                        .unwrap_or(f64::NEG_INFINITY)
                        .total_cmp(&cb.sort.unwrap_or(f64::NEG_INFINITY))
                } else {
                    ca.text.to_lowercase().cmp(&cb.text.to_lowercase())
                };
                if ascending { ord } else { ord.reverse() }
            });
        }
        order
    }

    /// CSV with the `#`-comment provenance block above the header (Excel-safe).
    pub fn csv_with_provenance(
        &self,
        order: &[usize],
        config: &NetworkConfig,
        generated: &str,
    ) -> String {
        let mut lines = provenance_comment_lines(config, generated);
        lines.push(self.csv_body(order));
        lines.join("\n")
    }
}

/// What the tables need to know.
pub struct TableContext<'a> {
    pub config: &'a NetworkConfig,
    pub units: &'a UnitPreferences,
    pub sig_figs: usize,
    /// A steady baseline pinned against a steady run (adds Δ columns).
    pub baseline: Option<&'a SolveOutput>,
}

fn label_of(config: &NetworkConfig, entity: ChannelEntity, id: &str) -> String {
    let label = match entity {
        ChannelEntity::Node => config
            .nodes
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.label.as_deref()),
        ChannelEntity::Branch => config
            .branches
            .iter()
            .find(|n| n.id == id)
            .and_then(|n| n.label.as_deref()),
        ChannelEntity::SolidNode => config
            .solid_nodes
            .iter()
            .flatten()
            .find(|n| n.id == id)
            .and_then(|n| n.label.as_deref()),
        ChannelEntity::Conductor => config
            .conductors
            .iter()
            .flatten()
            .find(|n| n.id == id)
            .and_then(|n| n.label.as_deref()),
        ChannelEntity::Interface => config
            .interfaces
            .iter()
            .flatten()
            .find(|n| n.id == id)
            .and_then(|n| n.label.as_deref()),
        ChannelEntity::Shaft => config
            .shafts
            .iter()
            .flatten()
            .find(|s| s.id == id)
            .and_then(|s| s.label.as_deref()),
        ChannelEntity::Tank => config
            .tanks
            .iter()
            .flatten()
            .find(|t| t.id == id)
            .and_then(|t| t.label.as_deref()),
    };
    label.filter(|l| !l.is_empty()).unwrap_or(id).to_string()
}

struct Row {
    id: String,
    values: HashMap<ChannelField, f64>,
}

fn rows_for(
    result: &SolveOutput,
    entity: ChannelEntity,
    ids: &[String],
    fields: &[ChannelField],
    index: Option<usize>,
) -> Vec<Row> {
    ids.iter()
        .map(|id| Row {
            id: id.clone(),
            values: fields
                .iter()
                .filter_map(|f| {
                    resolve_channel_at(Some(result), &ChannelId::new(entity, id, *f), index)
                        .map(|v| (*f, v))
                })
                .collect(),
        })
        .collect()
}

fn scale_for(
    rows: &[Row],
    f: ChannelField,
    kind: QuantityKind,
    units: &UnitPreferences,
) -> ScaleChoice {
    let values: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.values.get(&f).copied())
        .collect();
    resolve_scale(&values, kind, Some(units.get(kind)))
}

fn delta_text(delta_si: f64, ref_si: f64, scale: &ScaleChoice, sig: usize) -> String {
    let k = scale.unit.delta_factor();
    let d = clamp_display_delta(delta_si * k, ref_si * k, sig);
    format!("{}{}", if d >= 0.0 { "+" } else { "" }, format_sig(d, sig))
}

fn unit_suffix(scale: &ScaleChoice) -> String {
    if scale.unit_label() == "-" {
        String::new()
    } else {
        format!(" ({})", scale.unit_label())
    }
}

fn name_id_columns(
    config: &NetworkConfig,
    entity: ChannelEntity,
    rows: &[Row],
) -> (Vec<TableColumn>, Vec<Vec<TableCell>>) {
    let cols = vec![
        TableColumn {
            key: "name".into(),
            header: "Name".into(),
            csv_header: "Name".into(),
            numeric: false,
        },
        TableColumn {
            key: "id".into(),
            header: "ID".into(),
            csv_header: "ID".into(),
            numeric: false,
        },
    ];
    let names: Vec<String> = rows
        .iter()
        .map(|r| label_of(config, entity, &r.id))
        .collect();
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for n in &names {
        *seen.entry(n.as_str()).or_default() += 1;
    }
    // The one rule of every result table (the dock's, which has no ID
    // column, and the Results tab's): a name that repeats in its table
    // carries the element's id.
    let cells = rows
        .iter()
        .zip(&names)
        .map(|(r, n)| {
            let mut name = TableCell::text(n.clone());
            name.title = Some(r.id.clone());
            if seen[n.as_str()] > 1 {
                name.detail = Some(r.id.clone());
            }
            vec![name, TableCell::text(r.id.clone())]
        })
        .collect();
    (cols, cells)
}

/// A core column of one field, in its own scale.
fn value_column(
    key: &str,
    header_label: &str,
    f: ChannelField,
    scale: &ScaleChoice,
    rows: &[Row],
    sig: usize,
) -> (TableColumn, Vec<TableCell>) {
    let col = TableColumn {
        key: key.into(),
        header: format!("{header_label}{}", unit_suffix(scale)),
        csv_header: format!("{header_label}{}", unit_suffix(scale)),
        numeric: true,
    };
    let cells = rows
        .iter()
        .map(|r| match r.values.get(&f) {
            Some(v) => TableCell {
                text: format_sig(scale.convert(*v), sig),
                csv: openflume_core::js_compat::js_number_to_string(scale.convert(*v)),
                sort: Some(*v),
                title: None,
                detail: None,
            },
            None => TableCell {
                text: "—".into(),
                csv: String::new(),
                sort: None,
                title: None,
                detail: None,
            },
        })
        .collect();
    (col, cells)
}

/// A dimensionless core column ("Re") shown unconverted.
fn plain_column(
    key: &str,
    header: &str,
    f: ChannelField,
    rows: &[Row],
    sig: usize,
) -> (TableColumn, Vec<TableCell>) {
    let col = TableColumn {
        key: key.into(),
        header: header.into(),
        csv_header: header.into(),
        numeric: true,
    };
    let cells = rows
        .iter()
        .map(|r| match r.values.get(&f) {
            Some(v) => TableCell {
                text: format_sig(*v, sig),
                csv: openflume_core::js_compat::js_number_to_string(*v),
                sort: Some(*v),
                title: None,
                detail: None,
            },
            None => TableCell {
                text: "—".into(),
                csv: String::new(),
                sort: None,
                title: None,
                detail: None,
            },
        })
        .collect();
    (col, cells)
}

/// The Δ column against the baseline value of the same channel.
fn delta_column(
    key: &str,
    header_label: &str,
    entity: ChannelEntity,
    f: ChannelField,
    scale: &ScaleChoice,
    rows: &[Row],
    ctx: &TableContext<'_>,
) -> (TableColumn, Vec<TableCell>) {
    let unit = scale.unit_label();
    let col = TableColumn {
        key: key.into(),
        header: format!("Δ{header_label} ({unit})"),
        // CSV keeps the RAW full-precision delta; displayed cells are clamped.
        csv_header: format!("Δ{header_label} ({unit}, raw)"),
        numeric: true,
    };
    let k = scale.unit.delta_factor();
    let cells = rows
        .iter()
        .map(|r| {
            let cur = r.values.get(&f).copied();
            let base = resolve_channel_at(ctx.baseline, &ChannelId::new(entity, &r.id, f), None);
            match (cur, base) {
                (Some(c), Some(b)) => TableCell {
                    text: delta_text(c - b, c.abs().max(b.abs()), scale, ctx.sig_figs),
                    csv: openflume_core::js_compat::js_number_to_string((c - b) * k),
                    sort: Some(c - b),
                    title: Some(format!(
                        "Baseline: {} {unit}",
                        format_sig(scale.convert(b), ctx.sig_figs)
                    )),
                    detail: None,
                },
                _ => TableCell {
                    text: "—".into(),
                    csv: String::new(),
                    sort: None,
                    title: Some("Not present in the baseline run".into()),
                    detail: None,
                },
            }
        })
        .collect();
    (col, cells)
}

/// A column per extra field that at least one row carries, sized to its own values.
fn extra_columns(
    fields: &[ChannelField],
    rows: &[Row],
    units: &UnitPreferences,
    sig: usize,
) -> Vec<(TableColumn, Vec<TableCell>)> {
    let mut out = Vec::new();
    for f in fields {
        let Some(info) = channel_field_info(f.as_str()) else {
            continue;
        };
        if !rows.iter().any(|r| r.values.contains_key(f)) {
            continue;
        }
        let scale = scale_for(rows, *f, info.quantity, units);
        let (mut col, cells) = value_column(f.as_str(), info.label, *f, &scale, rows, sig);
        col.header = format!("{}{}", info.label, unit_suffix(&scale));
        col.csv_header = col.header.clone();
        out.push((col, cells));
    }
    out
}

/// The composition columns of the node table: per composition field (mass
/// and mole fraction, partial pressure, condensate fraction), one column for
/// each component a node's result carries, keyed by the channel's field name
/// (`massFraction[he]`) and headed "Mass fraction (he)", sized to its own
/// values.
fn composition_columns(
    result: &SolveOutput,
    ids: &[String],
    units: &UnitPreferences,
    sig: usize,
) -> Vec<(TableColumn, Vec<TableCell>)> {
    let mut out = Vec::new();
    for (field, m) in COMPOSITION_FIELDS {
        for component in result_components(result, field) {
            let channel =
                |id: &str| ChannelId::of_component(ChannelEntity::Node, id, field, &component);
            let rows: Vec<Row> = ids
                .iter()
                .map(|id| Row {
                    id: id.clone(),
                    values: resolve_channel_at(Some(result), &channel(id), None)
                        .map(|v| (field, v))
                        .into_iter()
                        .collect(),
                })
                .collect();
            if rows.iter().all(|r| r.values.is_empty()) {
                continue;
            }
            let scale = scale_for(&rows, field, m.quantity, units);
            let label = channel("").label();
            let key = channel("").field_name();
            out.push(value_column(&key, &label, field, &scale, &rows, sig));
        }
    }
    out
}

fn assemble(
    name: &str,
    title: &'static str,
    config: &NetworkConfig,
    entity: ChannelEntity,
    rows: &[Row],
    parts: Vec<(TableColumn, Vec<TableCell>)>,
) -> ResultTableData {
    let (mut columns, mut body) = name_id_columns(config, entity, rows);
    for (c, cells) in parts {
        columns.push(c);
        for (r, cell) in cells.into_iter().enumerate() {
            body[r].push(cell);
        }
    }
    ResultTableData {
        name: name.into(),
        title,
        entity,
        columns,
        rows: body,
    }
}

fn ids_of(entries: impl Iterator<Item = String>) -> Vec<String> {
    entries.collect()
}

struct Ids {
    nodes: Vec<String>,
    branches: Vec<String>,
    solids: Vec<String>,
    conductors: Vec<String>,
}

fn ids(result: &SolveOutput) -> Ids {
    match result {
        SolveOutput::Steady(r) => Ids {
            nodes: ids_of(r.nodes.keys().map(ToString::to_string)),
            branches: ids_of(r.branches.keys().map(ToString::to_string)),
            solids: ids_of(r.solid_nodes.iter().flatten().map(|(k, _)| k.to_string())),
            conductors: ids_of(r.conductors.iter().flatten().map(|(k, _)| k.to_string())),
        },
        SolveOutput::Transient(r) => Ids {
            nodes: ids_of(r.nodes.keys().map(ToString::to_string)),
            branches: ids_of(r.branches.keys().map(ToString::to_string)),
            solids: ids_of(r.solid_nodes.iter().flatten().map(|(k, _)| k.to_string())),
            conductors: ids_of(r.conductors.iter().flatten().map(|(k, _)| k.to_string())),
        },
    }
}

/// The steady result tables ("Nodes", "Branches", and — when present — "Solid
/// Nodes" and "Conductors").  `index` is the transient sample for final-state
/// tables (`None` = last).
pub fn result_tables(result: &SolveOutput, ctx: &TableContext<'_>) -> Vec<ResultTableData> {
    let steady = matches!(result, SolveOutput::Steady(_));
    let prefix = if steady { "steady" } else { "final" };
    let id = ids(result);
    let delta = steady
        && ctx
            .baseline
            .is_some_and(|b| matches!(b, SolveOutput::Steady(_)));
    let ctx_delta = TableContext {
        baseline: ctx.baseline.filter(|_| delta),
        ..*ctx
    };
    let ctx_ref = &ctx_delta;
    let (cfg, units, sig) = (ctx.config, ctx.units, ctx.sig_figs);
    let mut tables = Vec::new();

    // Nodes
    let node_fields: Vec<ChannelField> = [
        ChannelField::Pressure,
        ChannelField::Temperature,
        ChannelField::Density,
    ]
    .into_iter()
    .chain(NODE_EXTRA)
    .collect();
    let rows = rows_for(result, ChannelEntity::Node, &id.nodes, &node_fields, None);
    let (p, t, d) = (
        scale_for(&rows, ChannelField::Pressure, QuantityKind::Pressure, units),
        scale_for(
            &rows,
            ChannelField::Temperature,
            QuantityKind::Temperature,
            units,
        ),
        scale_for(&rows, ChannelField::Density, QuantityKind::Density, units),
    );
    let mut parts = vec![value_column(
        "p",
        "Pressure",
        ChannelField::Pressure,
        &p,
        &rows,
        sig,
    )];
    if delta {
        parts.push(delta_column(
            "dp",
            "P",
            ChannelEntity::Node,
            ChannelField::Pressure,
            &p,
            &rows,
            ctx_ref,
        ));
    }
    parts.push(value_column(
        "t",
        "Temperature",
        ChannelField::Temperature,
        &t,
        &rows,
        sig,
    ));
    if delta {
        parts.push(delta_column(
            "dt",
            "T",
            ChannelEntity::Node,
            ChannelField::Temperature,
            &t,
            &rows,
            ctx_ref,
        ));
    }
    parts.push(value_column(
        "d",
        "Density",
        ChannelField::Density,
        &d,
        &rows,
        sig,
    ));
    parts.extend(extra_columns(&NODE_EXTRA, &rows, units, sig));
    parts.extend(composition_columns(result, &id.nodes, units, sig));
    tables.push(assemble(
        &format!("{prefix}-nodes"),
        "Nodes",
        cfg,
        ChannelEntity::Node,
        &rows,
        parts,
    ));

    // Branches
    let branch_fields: Vec<ChannelField> = [
        ChannelField::Mdot,
        ChannelField::Velocity,
        ChannelField::DP,
        ChannelField::Reynolds,
    ]
    .into_iter()
    .chain(BRANCH_EXTRA)
    .collect();
    let rows = rows_for(
        result,
        ChannelEntity::Branch,
        &id.branches,
        &branch_fields,
        None,
    );
    let m = scale_for(&rows, ChannelField::Mdot, QuantityKind::MassFlow, units);
    let mut parts = vec![value_column(
        "mdot",
        "Mass flow",
        ChannelField::Mdot,
        &m,
        &rows,
        sig,
    )];
    if delta {
        parts.push(delta_column(
            "dmdot",
            "ṁ",
            ChannelEntity::Branch,
            ChannelField::Mdot,
            &m,
            &rows,
            ctx_ref,
        ));
    }
    if steady {
        let v = scale_for(&rows, ChannelField::Velocity, QuantityKind::Velocity, units);
        let dp = scale_for(&rows, ChannelField::DP, QuantityKind::Pressure, units);
        parts.push(value_column(
            "v",
            "Velocity",
            ChannelField::Velocity,
            &v,
            &rows,
            sig,
        ));
        parts.push(value_column("dp", "ΔP", ChannelField::DP, &dp, &rows, sig));
        if delta {
            parts.push(delta_column(
                "ddp",
                "ΔP",
                ChannelEntity::Branch,
                ChannelField::DP,
                &dp,
                &rows,
                ctx_ref,
            ));
        }
        parts.push(plain_column("re", "Re", ChannelField::Reynolds, &rows, sig));
        parts.extend(extra_columns(&BRANCH_EXTRA, &rows, units, sig));
    } else {
        let fields: Vec<ChannelField> = TRANSIENT_BRANCH_CORE
            .into_iter()
            .chain(BRANCH_EXTRA)
            .collect();
        parts.extend(extra_columns(&fields, &rows, units, sig));
    }
    tables.push(assemble(
        &format!("{prefix}-branches"),
        "Branches",
        cfg,
        ChannelEntity::Branch,
        &rows,
        parts,
    ));

    // Solid nodes
    if !id.solids.is_empty() {
        let rows = rows_for(
            result,
            ChannelEntity::SolidNode,
            &id.solids,
            &[ChannelField::Temperature],
            None,
        );
        let t = scale_for(
            &rows,
            ChannelField::Temperature,
            QuantityKind::Temperature,
            units,
        );
        let mut parts = vec![value_column(
            "t",
            "Temperature",
            ChannelField::Temperature,
            &t,
            &rows,
            sig,
        )];
        if delta {
            parts.push(delta_column(
                "dt",
                "T",
                ChannelEntity::SolidNode,
                ChannelField::Temperature,
                &t,
                &rows,
                ctx_ref,
            ));
        }
        tables.push(assemble(
            &format!("{prefix}-solid-nodes"),
            "Solid nodes",
            cfg,
            ChannelEntity::SolidNode,
            &rows,
            parts,
        ));
    }

    // Conductors
    if !id.conductors.is_empty() {
        let fields: Vec<ChannelField> = [ChannelField::HeatRate]
            .into_iter()
            .chain(CONDUCTOR_EXTRA)
            .collect();
        let rows = rows_for(
            result,
            ChannelEntity::Conductor,
            &id.conductors,
            &fields,
            None,
        );
        let q = scale_for(&rows, ChannelField::HeatRate, QuantityKind::Power, units);
        let mut parts = vec![value_column(
            "q",
            "Heat rate",
            ChannelField::HeatRate,
            &q,
            &rows,
            sig,
        )];
        if delta {
            parts.push(delta_column(
                "dq",
                "Q",
                ChannelEntity::Conductor,
                ChannelField::HeatRate,
                &q,
                &rows,
                ctx_ref,
            ));
        }
        parts.extend(extra_columns(&CONDUCTOR_EXTRA, &rows, units, sig));
        tables.push(assemble(
            &format!("{prefix}-conductors"),
            "Conductors",
            cfg,
            ChannelEntity::Conductor,
            &rows,
            parts,
        ));
    }
    tables
}

/// Column keys of the compact tables in the results dock: the headline values
/// per element kind (node P, T, ρ and quality; branch ṁ, v, ΔP, Re; solid T;
/// conductor Q)
/// and their Δ against a pinned baseline.  The full tables stay on the
/// Results tab.
const COMPACT_COLUMNS: [&str; 15] = [
    "name", "p", "dp", "t", "dt", "d", "quality", "mdot", "dmdot", "v", "ddp", "re", "q", "dq",
    "id",
];

/// A narrow column header: the quantity's symbol and the header's unit
/// ("P (kPa)" for "Pressure (kPa)").
fn compact_header(key: &str, header: &str, entity: ChannelEntity) -> String {
    let symbol = match (key, entity) {
        ("p", _) => "P",
        ("dp", ChannelEntity::Node) => "±P",
        ("t", _) => "T",
        ("dt", _) => "±T",
        ("d", _) => "ρ",
        ("quality", _) => "x",
        ("mdot", _) => "Flow",
        ("dmdot", _) => "±Flow",
        ("v", _) => "v",
        ("dp", _) => "ΔP",
        ("ddp", _) => "±ΔP",
        ("q", _) => "Q",
        ("dq", _) => "±Q",
        _ => return header.to_string(),
    };
    match header.rfind(" (") {
        Some(i) => format!("{symbol}{}", &header[i..]),
        None => symbol.to_string(),
    }
}

/// The result tables reduced to their headline columns, for the dock.  The
/// `id` column is kept (last) so a row can select its element; the dock does
/// not draw it.
pub fn compact_result_tables(result: &SolveOutput, ctx: &TableContext<'_>) -> Vec<ResultTableData> {
    result_tables(result, ctx)
        .into_iter()
        .map(|mut t| {
            // A branch table's "dp" is ΔP, a node table's the Δ of P: both stay.
            let mut keep: Vec<usize> = (0..t.columns.len())
                .filter(|&i| COMPACT_COLUMNS.contains(&t.columns[i].key.as_str()))
                .filter(|&i| t.columns[i].key != "id")
                .collect();
            if let Some(id) = t.columns.iter().position(|c| c.key == "id") {
                keep.push(id);
            }
            t.columns = keep
                .iter()
                .map(|&i| {
                    let mut c = t.columns[i].clone();
                    c.header = compact_header(&c.key, &c.header, t.entity);
                    c
                })
                .collect();
            t.rows = t
                .rows
                .into_iter()
                .map(|row| keep.iter().map(|&i| row[i].clone()).collect())
                .collect();
            t
        })
        .collect()
}

/// "Download complete time series": t + every node P/T + every branch ṁ in one
/// CSV (display units, captured-config provenance).  Transient only.
pub fn time_series_csv(
    config: &NetworkConfig,
    result: &SolveOutput,
    units: &UnitPreferences,
    generated: &str,
) -> Option<String> {
    let SolveOutput::Transient(r) = result else {
        return None;
    };
    let node_ids: Vec<&str> = r.nodes.keys().map(NodeId::as_str).collect();
    let branch_ids: Vec<&str> = r.branches.keys().map(BranchId::as_str).collect();
    let all =
        |f: &dyn Fn(&&str) -> Vec<f64>, ids: &[&str]| ids.iter().flat_map(f).collect::<Vec<f64>>();
    let p_scale = resolve_scale(
        &all(&|id| r.nodes[*id].pressure.clone(), &node_ids),
        QuantityKind::Pressure,
        Some(units.get(QuantityKind::Pressure)),
    );
    let t_scale = resolve_scale(
        &all(&|id| r.nodes[*id].temperature.clone(), &node_ids),
        QuantityKind::Temperature,
        Some(units.get(QuantityKind::Temperature)),
    );
    let m_scale = resolve_scale(
        &all(&|id| r.branches[*id].mdot.clone(), &branch_ids),
        QuantityKind::MassFlow,
        Some(units.get(QuantityKind::MassFlow)),
    );
    let tm_scale = resolve_scale(
        &r.times,
        QuantityKind::Time,
        Some(units.get(QuantityKind::Time)),
    );
    let label = |entity, id: &str| label_of(config, entity, id);
    let mut header: Vec<String> = vec![format!("t ({})", tm_scale.unit_label())];
    header.extend(node_ids.iter().map(|id| {
        format!(
            "{} P ({})",
            label(ChannelEntity::Node, id),
            p_scale.unit_label()
        )
    }));
    header.extend(node_ids.iter().map(|id| {
        format!(
            "{} T ({})",
            label(ChannelEntity::Node, id),
            t_scale.unit_label()
        )
    }));
    header.extend(branch_ids.iter().map(|id| {
        format!(
            "{} mdot ({})",
            label(ChannelEntity::Branch, id),
            m_scale.unit_label()
        )
    }));
    let hv: Vec<CsvValue> = header.iter().map(|h| CsvValue::Text(h)).collect();
    let mut lines = vec![csv_row(&hv)];
    let num = |v: f64| openflume_core::js_compat::js_number_to_string(v);
    for i in 0..r.times.len() {
        let mut row: Vec<String> = vec![num(tm_scale.convert(r.times[i]))];
        row.extend(node_ids.iter().map(|id| {
            num(p_scale.convert(r.nodes[*id].pressure.get(i).copied().unwrap_or(f64::NAN)))
        }));
        row.extend(node_ids.iter().map(|id| {
            num(t_scale.convert(r.nodes[*id].temperature.get(i).copied().unwrap_or(f64::NAN)))
        }));
        row.extend(branch_ids.iter().map(|id| {
            num(m_scale.convert(r.branches[*id].mdot.get(i).copied().unwrap_or(f64::NAN)))
        }));
        let rv: Vec<CsvValue> = row.iter().map(|c| CsvValue::Text(c)).collect();
        lines.push(csv_row(&rv));
    }
    let mut out = provenance_comment_lines(config, generated);
    out.extend(lines);
    Some(out.join("\n"))
}
