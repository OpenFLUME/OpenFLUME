//! Channel CSV export (the CSV half of `channelContext.ts`).
//!
//! Deterministic text for selected channels resolved against a CAPTURED result
//! and config (a run record's snapshot), so a model edited after the run never
//! changes historical output.  Provenance comments come from the captured
//! config and hash, never from live state.
//!
//! * WIDE (`time (<unit>),<label> (<unit>)…`) whenever every resolved channel
//!   is a time series: rows follow the ascending union of the time grids, and
//!   a channel with no finite sample at an instant leaves the cell blank.
//! * LONG (one row per channel/sample) for steady sets (no time column at all)
//!   and the defensive scalar/series mix.
//! * Unresolvable channels are reported as `# skipped=<key>` comments.
//! * Values are raw SI unless unit preferences are supplied.

use std::collections::{BTreeSet, HashMap, HashSet};

use openflume_core::js_compat::js_number_to_string;
use openflume_core::schema::{NetworkConfig, SolveMode};

use super::channels::{ChannelData, ChannelDescriptor, resolve_channel};
use super::csv::{csv_comment_value, csv_text_cell};
use super::js_fmt::to_precision;
use super::provenance::{config_hash, settings_summary};
use super::solve::SolveOutput;
use super::units::{QuantityKind, UnitPreferences, base_unit, unit_def};

pub struct ChannelCsvOptions<'a> {
    pub config: &'a NetworkConfig,
    pub result: Option<&'a SolveOutput>,
    pub channels: &'a [ChannelDescriptor],
    /// The hash captured at run time; computed from `config` when absent.
    pub config_hash: Option<&'a str>,
    /// ISO timestamp (inject for deterministic output).
    pub generated_at: &'a str,
    pub units: Option<&'a UnitPreferences>,
}

/// Shortest round-trip formatting at 12 significant digits: exact for raw SI
/// values and trims IEEE conversion noise (300 K → `26.85`, never
/// `26.850000000000023`).  Non-finite values never reach the output.
pub fn csv_number(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    if v == 0.0 {
        return "0".into();
    }
    let rounded: f64 = to_precision(v, 12).parse().unwrap_or(v);
    js_number_to_string(rounded)
}

pub fn quantity_id(q: QuantityKind) -> String {
    serde_json::to_value(q)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

struct EffectiveUnit {
    symbol: &'static str,
    def: &'static super::units::UnitDef,
}

impl EffectiveUnit {
    fn of(kind: QuantityKind, units: Option<&UnitPreferences>) -> Self {
        let id = units.map_or_else(|| base_unit(kind), |u| u.get(kind));
        let def = unit_def(kind, id);
        EffectiveUnit {
            symbol: def.symbol,
            def,
        }
    }
    fn convert(&self, v: f64) -> f64 {
        self.def.from_si(v)
    }
}

const LONG_HEADER: &str = "channel_key,entity_kind,entity_id,field,quantity,unit,time,value";
const LONG_STEADY_HEADER: &str = "channel_key,entity_kind,entity_id,field,quantity,unit,value";

struct Resolved<'a> {
    d: &'a ChannelDescriptor,
    data: ChannelData,
    unit: EffectiveUnit,
}

fn ordered_bits(v: f64) -> u64 {
    // Total order for finite floats, usable as a set key.
    let b = v.to_bits();
    if b >> 63 == 1 { !b } else { b | (1 << 63) }
}

/// Build the CSV (never panics).
pub fn build_channels_csv(opts: &ChannelCsvOptions<'_>) -> String {
    let mut seen = HashSet::new();
    let mut resolved: Vec<Resolved> = Vec::new();
    let mut skipped: Vec<&str> = Vec::new();
    for d in opts.channels {
        if !seen.insert(d.key.as_str()) {
            continue;
        }
        match resolve_channel(opts.result, &d.channel) {
            None => skipped.push(&d.key),
            Some(data) => resolved.push(Resolved {
                d,
                data,
                unit: EffectiveUnit::of(d.quantity, opts.units),
            }),
        }
    }

    let series_count = resolved
        .iter()
        .filter(|r| matches!(r.data, ChannelData::Series { .. }))
        .count();
    let wide = !resolved.is_empty() && series_count == resolved.len();
    let steady_long = !wide && !resolved.is_empty() && series_count == 0;
    let grid = |r: &Resolved| match &r.data {
        ChannelData::Series { times, .. } => times.clone(),
        ChannelData::Scalar(_) => Vec::new(),
    };
    let homogeneous = wide
        && resolved
            .iter()
            .map(|r| r.d.quantity)
            .collect::<HashSet<_>>()
            .len()
            == 1
        && resolved
            .iter()
            .map(|r| r.unit.symbol)
            .collect::<HashSet<_>>()
            .len()
            == 1;
    let times: Vec<f64> = if wide {
        let mut set: BTreeSet<u64> = BTreeSet::new();
        for r in &resolved {
            for t in grid(r) {
                set.insert(ordered_bits(t));
            }
        }
        let mut ts: Vec<f64> = set
            .into_iter()
            .map(|b| f64::from_bits(if b >> 63 == 1 { b & !(1 << 63) } else { !b }))
            .collect();
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ts
    } else {
        Vec::new()
    };
    let ragged = wide && !resolved.iter().all(|r| grid(r) == times);

    let time_unit = EffectiveUnit::of(QuantityKind::Time, opts.units);
    let converted = opts.units.is_some();

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "# model={}",
        csv_comment_value(&opts.config.meta.name)
    ));
    lines.push(format!(
        "# generated={}",
        csv_comment_value(opts.generated_at)
    ));
    lines.push(format!(
        "# mode={}",
        match opts.config.settings.mode {
            SolveMode::Steady => "steady",
            SolveMode::Transient => "transient",
        }
    ));
    lines.push(format!(
        "# settings={}",
        csv_comment_value(&settings_summary(opts.config))
    ));
    lines.push(format!(
        "# config_hash={}",
        opts.config_hash
            .map(str::to_string)
            .unwrap_or_else(|| config_hash(opts.config))
    ));
    lines.push(if converted {
        "# units=converted from SI per supplied unit preferences".into()
    } else {
        "# units=SI (raw solver values, no conversion applied)".into()
    });
    lines.push(format!("# format={}", if wide { "wide" } else { "long" }));
    if wide {
        if homogeneous {
            lines.push(format!(
                "# quantity={}",
                quantity_id(resolved[0].d.quantity)
            ));
            lines.push(format!("# unit={}", resolved[0].unit.symbol));
        }
        lines.push(format!("# time_unit={}", time_unit.symbol));
        if ragged {
            lines.push("# gaps=blank cell = no finite sample for that channel at that time".into());
        }
    }
    for k in &skipped {
        lines.push(format!("# skipped={k}"));
    }

    let mut rows: Vec<String> = Vec::new();
    if wide {
        let mut header = vec![csv_text_cell(&format!("time ({})", time_unit.symbol))];
        header.extend(
            resolved
                .iter()
                .map(|r| csv_text_cell(&format!("{} ({})", r.d.label, r.unit.symbol))),
        );
        rows.push(header.join(","));
        let by_time: Vec<HashMap<u64, f64>> = resolved
            .iter()
            .map(|r| match &r.data {
                ChannelData::Series { times, values } => times
                    .iter()
                    .zip(values)
                    .map(|(t, v)| (ordered_bits(*t), *v))
                    .collect(),
                ChannelData::Scalar(_) => HashMap::new(),
            })
            .collect();
        for t in &times {
            let mut cells = vec![csv_number(time_unit.convert(*t))];
            for (c, r) in resolved.iter().enumerate() {
                cells.push(
                    by_time[c]
                        .get(&ordered_bits(*t))
                        .map_or(String::new(), |v| csv_number(r.unit.convert(*v))),
                );
            }
            rows.push(cells.join(","));
        }
    } else {
        rows.push(
            if steady_long {
                LONG_STEADY_HEADER
            } else {
                LONG_HEADER
            }
            .into(),
        );
        for r in &resolved {
            let head = [
                csv_text_cell(&r.d.key),
                csv_text_cell(r.d.channel.entity.as_str()),
                csv_text_cell(&r.d.channel.id),
                csv_text_cell(r.d.channel.field.as_str()),
                csv_text_cell(&quantity_id(r.d.quantity)),
                csv_text_cell(r.unit.symbol),
            ]
            .join(",");
            match &r.data {
                ChannelData::Scalar(v) => {
                    let value = csv_number(r.unit.convert(*v));
                    rows.push(if steady_long {
                        format!("{head},{value}")
                    } else {
                        format!("{head},,{value}")
                    });
                }
                ChannelData::Series { times, values } => {
                    for (t, v) in times.iter().zip(values) {
                        rows.push(format!(
                            "{head},{},{}",
                            csv_number(time_unit.convert(*t)),
                            csv_number(r.unit.convert(*v))
                        ));
                    }
                }
            }
        }
    }
    let mut out = lines.into_iter().chain(rows).collect::<Vec<_>>().join("\n");
    out.push('\n');
    out
}

fn sanitize_filename_part(name: &str) -> String {
    let mut out = String::new();
    let mut in_bad = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
            out.push(c);
            in_bad = false;
        } else if !in_bad {
            out.push('-');
            in_bad = true;
        }
    }
    // collapse '-' runs
    let mut collapsed = String::new();
    for c in out.chars() {
        if c == '-' && collapsed.ends_with('-') {
            continue;
        }
        collapsed.push(c);
    }
    let trimmed = collapsed
        .trim_start_matches(['.', '-'])
        .trim_end_matches(['.', '-'])
        .to_string();
    if trimmed.chars().count() > 48 {
        trimmed
            .chars()
            .take(48)
            .collect::<String>()
            .trim_end_matches(['.', '-'])
            .to_string()
    } else {
        trimmed
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelsExportKind {
    View,
    All,
}

/// `<model>-channels-<n>.csv` / `<model>-all-channels-<n>.csv`.
pub fn channels_export_filename(
    config: Option<&NetworkConfig>,
    channel_count: usize,
    kind: ChannelsExportKind,
) -> String {
    let base = config
        .map(|c| sanitize_filename_part(&c.meta.name))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "network".into());
    let suffix = match kind {
        ChannelsExportKind::All => "all-channels",
        ChannelsExportKind::View => "channels",
    };
    format!("{base}-{suffix}-{channel_count}.csv")
}
