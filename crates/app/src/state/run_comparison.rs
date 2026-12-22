//! The comparison CSV of the run-history panel: long format, one row per
//! element × quantity, current vs baseline in a shared display scale, with the
//! delta computed in SI and converted by the unit's delta factor (offset-safe).
//! Transient runs are compared at the final recorded step.

use std::collections::HashMap;

use super::channels::{ChannelEntity, ChannelField, ChannelId, resolve_channel_at};
use super::csv::{CsvValue, csv_row};
use super::format::resolve_scale;
use super::provenance::{iso_timestamp, provenance_comment_lines};
use super::run_history::{RunMode, RunRecord};
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences};

fn label_map(r: &RunRecord) -> HashMap<String, String> {
    let c = &r.config;
    let mut m = HashMap::new();
    let mut put = |id: &str, label: Option<&str>| {
        m.insert(
            id.to_string(),
            label.filter(|l| !l.is_empty()).unwrap_or(id).to_string(),
        );
    };
    for n in &c.nodes {
        put(n.id.as_str(), n.label.as_deref());
    }
    for b in &c.branches {
        put(b.id.as_str(), b.label.as_deref());
    }
    for s in c.solid_nodes.iter().flatten() {
        put(s.id.as_str(), s.label.as_deref());
    }
    for k in c.conductors.iter().flatten() {
        put(k.id.as_str(), k.label.as_deref());
    }
    m
}

fn ids(r: &SolveOutput, entity: ChannelEntity) -> Vec<String> {
    match (r, entity) {
        (SolveOutput::Steady(s), ChannelEntity::Node) => {
            s.nodes.keys().map(ToString::to_string).collect()
        }
        (SolveOutput::Steady(s), ChannelEntity::Branch) => {
            s.branches.keys().map(ToString::to_string).collect()
        }
        (SolveOutput::Steady(s), ChannelEntity::SolidNode) => s
            .solid_nodes
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Steady(s), ChannelEntity::Conductor) => s
            .conductors
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Transient(t), ChannelEntity::Node) => {
            t.nodes.keys().map(ToString::to_string).collect()
        }
        (SolveOutput::Transient(t), ChannelEntity::Branch) => {
            t.branches.keys().map(ToString::to_string).collect()
        }
        (SolveOutput::Transient(t), ChannelEntity::SolidNode) => t
            .solid_nodes
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Transient(t), ChannelEntity::Conductor) => t
            .conductors
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Steady(s), ChannelEntity::Interface) => s
            .interfaces
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Transient(t), ChannelEntity::Interface) => t
            .interfaces
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
        (SolveOutput::Steady(s), ChannelEntity::Shaft) => {
            s.shafts.iter().flatten().map(|(k, _)| k.clone()).collect()
        }
        (SolveOutput::Transient(t), ChannelEntity::Shaft) => {
            t.shafts.iter().flatten().map(|(k, _)| k.clone()).collect()
        }
        // Tanks are transient only.
        (SolveOutput::Steady(_), ChannelEntity::Tank) => Vec::new(),
        (SolveOutput::Transient(t), ChannelEntity::Tank) => t
            .tanks
            .iter()
            .flatten()
            .map(|(k, _)| k.to_string())
            .collect(),
    }
}

/// `(header, lines)` of the comparison table.
pub fn comparison_rows(
    current: &RunRecord,
    baseline: &RunRecord,
    units: &UnitPreferences,
) -> (String, Vec<String>) {
    let header = csv_row(
        &[
            "section",
            "element_id",
            "name",
            "quantity",
            "unit",
            "current",
            "baseline",
            "delta",
        ]
        .map(CsvValue::Text),
    );
    let labels = label_map(current);
    let mut lines = Vec::new();
    type Emit<'a> = (&'a str, ChannelEntity, ChannelField, &'a str, QuantityKind);
    let table: [Emit; 6] = [
        (
            "nodes",
            ChannelEntity::Node,
            ChannelField::Pressure,
            "pressure",
            QuantityKind::Pressure,
        ),
        (
            "nodes",
            ChannelEntity::Node,
            ChannelField::Temperature,
            "temperature",
            QuantityKind::Temperature,
        ),
        (
            "branches",
            ChannelEntity::Branch,
            ChannelField::Mdot,
            "mass flow",
            QuantityKind::MassFlow,
        ),
        (
            "branches",
            ChannelEntity::Branch,
            ChannelField::DP,
            "pressure drop",
            QuantityKind::Pressure,
        ),
        (
            "solidNodes",
            ChannelEntity::SolidNode,
            ChannelField::Temperature,
            "temperature",
            QuantityKind::Temperature,
        ),
        (
            "conductors",
            ChannelEntity::Conductor,
            ChannelField::HeatRate,
            "heat rate",
            QuantityKind::Power,
        ),
    ];
    for (section, entity, field, quantity, kind) in table {
        // Branch dP is steady-only in the comparison.
        if field == ChannelField::DP && current.mode == RunMode::Transient {
            continue;
        }
        let at = |r: &SolveOutput, id: &str| {
            resolve_channel_at(Some(r), &ChannelId::new(entity, id, field), None)
        };
        let rows: Vec<(String, f64, f64)> = ids(&current.result, entity)
            .into_iter()
            .filter_map(|id| {
                Some((
                    id.clone(),
                    at(&current.result, &id)?,
                    at(&baseline.result, &id)?,
                ))
            })
            .collect();
        if rows.is_empty() {
            continue;
        }
        let all: Vec<f64> = rows.iter().flat_map(|(_, c, b)| [*c, *b]).collect();
        let scale = resolve_scale(&all, kind, Some(units.get(kind)));
        for (id, c, b) in rows {
            let name = labels.get(&id).cloned().unwrap_or_else(|| id.clone());
            let cells = [
                CsvValue::Text(section),
                CsvValue::Text(&id),
                CsvValue::Text(&name),
                CsvValue::Text(quantity),
                CsvValue::Text(scale.unit_label()),
                CsvValue::Number(scale.convert(c)),
                CsvValue::Number(scale.convert(b)),
                CsvValue::Number((c - b) * scale.unit.delta_factor()),
            ];
            lines.push(csv_row(&cells));
        }
    }
    (header, lines)
}

/// The whole comparison file: provenance comments, the baseline line, the note
/// for transient runs, header and rows.
pub fn comparison_csv(
    current: &RunRecord,
    baseline: &RunRecord,
    units: &UnitPreferences,
    generated: &str,
) -> String {
    let mut meta = provenance_comment_lines(&current.config, generated);
    meta.push(format!(
        "# baseline={} ({}, {})",
        baseline.name,
        baseline.config_hash.chars().take(12).collect::<String>(),
        iso_timestamp(baseline.timestamp)
    ));
    if current.mode == RunMode::Transient {
        meta.push("# note=values compared at final recorded time step".into());
    }
    let (header, lines) = comparison_rows(current, baseline, units);
    meta.into_iter()
        .chain(std::iter::once(header))
        .chain(lines)
        .collect::<Vec<_>>()
        .join("\n")
}
