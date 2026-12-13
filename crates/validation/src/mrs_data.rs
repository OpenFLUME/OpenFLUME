//! MRS validation data readers and the pre-registered metrics
//! (docs/validation/mrs-protocol.md).  Pure functions over CSV text so the
//! module has no file-system dependency: the CI gates and the report script
//! read validation/data/digitized/mrs/*.csv and pass the text in.

use std::collections::BTreeMap;

use indexmap::IndexMap;

use crate::data::js_number;
use crate::error::{Error, Result};
use openflume_core::js_compat::js_max_all;

/// Parse CSV text with double-quote quoting into rows of fields.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if in_quotes {
            if ch == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    field.push('"');
                    i += 1;
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            row.push(std::mem::take(&mut field));
        } else if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(std::mem::take(&mut field));
            if row.len() > 1 || !row[0].is_empty() {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            field.push(ch);
        }
        i += 1;
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

/// One CSV record keyed by header name.
pub type CsvRecord = IndexMap<String, String>;

/// Parse CSV text into records keyed by the header row.
pub fn parse_csv_records(text: &str) -> Vec<CsvRecord> {
    let mut rows = parse_csv(text).into_iter();
    let Some(head) = rows.next() else {
        return Vec::new();
    };
    rows.map(|r| {
        let mut rec = CsvRecord::new();
        for (i, h) in head.iter().enumerate() {
            rec.insert(h.clone(), r.get(i).cloned().unwrap_or_default());
        }
        rec
    })
    .collect()
}

/// `s.trim() === "" ? undefined : Number(s)`.
fn num(s: Option<&String>) -> Option<f64> {
    let s = s?;
    if s.trim().is_empty() {
        None
    } else {
        Some(js_number(s))
    }
}

/// `Number(r.key)` (a missing key reads `undefined`, i.e. NaN).
fn number_of(r: &CsvRecord, key: &str) -> f64 {
    r.get(key).map_or(f64::NAN, |s| js_number(s))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MrsSet {
    Primary,
    Secondary,
    Excluded,
}

impl MrsSet {
    pub fn as_str(self) -> &'static str {
        match self {
            MrsSet::Primary => "primary",
            MrsSet::Secondary => "secondary",
            MrsSet::Excluded => "excluded",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MrsRegistryEntry {
    pub test_point: String,
    pub configuration: String,
    /// Series chains, panel numbers in flow order.
    pub legs: Vec<Vec<u32>>,
    pub set: MrsSet,
    pub set_reason: String,
    /// 1 or 2 radiating sides.
    pub sides: u8,
    pub tin_f: f64,
    pub total_flow_lbhr: f64,
    /// Leg fractions used, one per leg.
    pub fractions: Vec<f64>,
    /// Absorbed flux per panel number \[Btu/hr-ft2\].
    pub flux: BTreeMap<u32, f64>,
    pub tmix_main_test_f: Option<f64>,
    pub tmix_main_1973_f: Option<f64>,
}

pub fn read_registry(text: &str) -> Result<Vec<MrsRegistryEntry>> {
    parse_csv_records(text)
        .into_iter()
        .map(|r| {
            let mut flux = BTreeMap::new();
            for i in 1..=8u32 {
                if let Some(v) = num(r.get(&format!("absorbed_panel{i}_Btuhr_ft2"))) {
                    flux.insert(i, v);
                }
            }
            let get = |k: &str| r.get(k).cloned().unwrap_or_default();
            let set = match get("set").as_str() {
                "primary" => MrsSet::Primary,
                "secondary" => MrsSet::Secondary,
                "excluded" => MrsSet::Excluded,
                other => {
                    // TypeScript casts the string and carries it along; the
                    // protocol only defines these three sets.
                    return Err(Error::Data(format!(
                        "readRegistry: test point {} has unknown set \"{other}\"",
                        get("test_point")
                    )));
                }
            };
            let legs_text = get("legs");
            let legs = if legs_text.is_empty() {
                Vec::new()
            } else {
                legs_text
                    .split(';')
                    .map(|l| l.split('-').map(|x| js_number(x) as u32).collect())
                    .collect()
            };
            let fr = get("leg_fraction_used");
            Ok(MrsRegistryEntry {
                test_point: get("test_point"),
                configuration: get("configuration"),
                legs,
                set,
                set_reason: get("set_reason"),
                sides: if number_of(&r, "sides_radiating") == 2.0 {
                    2
                } else {
                    1
                },
                tin_f: number_of(&r, "Tin_main_F"),
                total_flow_lbhr: number_of(&r, "total_main_flow_lbhr"),
                fractions: if fr.is_empty() {
                    Vec::new()
                } else {
                    fr.split(';').map(js_number).collect()
                },
                flux,
                tmix_main_test_f: num(r.get("Tmix_main_test_F")),
                tmix_main_1973_f: num(r.get("Tmix_main_1973model_F")),
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MrsPanelOutlet {
    pub test_f: Option<f64>,
    pub model_1973_f: Option<f64>,
}

/// Panel main outlet temperatures from the maps: test point then panel.
pub fn read_panel_outlets(text: &str) -> IndexMap<String, BTreeMap<u32, MrsPanelOutlet>> {
    let mut out: IndexMap<String, BTreeMap<u32, MrsPanelOutlet>> = IndexMap::new();
    for r in parse_csv_records(text) {
        let tp = r.get("test_point").cloned().unwrap_or_default();
        let panel = number_of(&r, "panel") as u32;
        out.entry(tp).or_default().insert(
            panel,
            MrsPanelOutlet {
                test_f: num(r.get("Tout_panel_test_F")),
                model_1973_f: num(r.get("Tout_panel_1973model_F")),
            },
        );
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MrsSystemOutlet {
    pub tmix_main_test_f: Option<f64>,
    pub tmix_main_1973_f: Option<f64>,
}

pub fn read_system_outlets(text: &str) -> IndexMap<String, MrsSystemOutlet> {
    let mut out = IndexMap::new();
    for r in parse_csv_records(text) {
        out.insert(
            r.get("test_point").cloned().unwrap_or_default(),
            MrsSystemOutlet {
                tmix_main_test_f: num(r.get("Tout_main_mixed_test_F")),
                tmix_main_1973_f: num(r.get("Tout_main_mixed_1973model_F")),
            },
        );
    }
    out
}

/* ------------------------------------------------------------------ */
/* Metrics                                                              */
/* ------------------------------------------------------------------ */

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ErrorStats {
    pub n: usize,
    pub rms: f64,
    pub max_abs: f64,
    pub bias: f64,
}

pub fn error_stats(e: &[f64]) -> ErrorStats {
    let n = e.len();
    if n == 0 {
        return ErrorStats {
            n: 0,
            rms: f64::NAN,
            max_abs: f64::NAN,
            bias: f64::NAN,
        };
    }
    ErrorStats {
        n,
        rms: (e.iter().fold(0.0, |s, x| s + x * x) / n as f64).sqrt(),
        max_abs: js_max_all(e.iter().map(|x| x.abs())),
        bias: e.iter().fold(0.0, |s, x| s + x) / n as f64,
    }
}

/// Leg-end result of one test point: calculated panel outlet temperatures \[F\].
pub type MrsPointResult = BTreeMap<u32, f64>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MrsPanelError {
    pub panel: u32,
    pub calc: f64,
    pub test: f64,
    pub model_1973: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MrsTriple {
    pub calc: Option<f64>,
    pub test: Option<f64>,
    pub model_1973: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MrsPrinted {
    pub test: Option<f64>,
    pub model_1973: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MrsPointMetrics {
    pub test_point: String,
    pub panel_errors: Vec<MrsPanelError>,
    /// Bank heat \[Btu/hr\] from leg end temperatures, calculated / test / 1973 model.
    pub q_bank: MrsTriple,
    /// Mixed main outlet \[F\] from leg end temperatures.
    pub tmix: MrsTriple,
    /// Printed test and 1973 mixed main outlet from the map.
    pub tmix_printed: MrsPrinted,
}

/// Per-point metrics.  `h(T)` is one enthalpy function \[J/kg\] used for the
/// calculated, test and 1973-model temperatures alike, and `entry.tin_f` is the
/// registry main inlet.
pub fn point_metrics(
    entry: &MrsRegistryEntry,
    calc: &MrsPointResult,
    outlets: &BTreeMap<u32, MrsPanelOutlet>,
    system: Option<&MrsSystemOutlet>,
    h: &dyn Fn(f64) -> f64,
    t_inverse: &dyn Fn(f64) -> f64,
) -> MrsPointMetrics {
    let mut panel_errors = Vec::new();
    for (&p, &t) in calc {
        if let Some(o) = outlets.get(&p)
            && let Some(test) = o.test_f
        {
            panel_errors.push(MrsPanelError {
                panel: p,
                calc: t,
                test,
                model_1973: o.model_1973_f,
            });
        }
    }
    let total = entry.total_flow_lbhr;
    let h_in = h(entry.tin_f);
    // (q, t) of one temperature source; `None` when a leg end is missing.
    let q_of = |get: &dyn Fn(u32) -> Option<f64>| -> (Option<f64>, Option<f64>) {
        let mut q = 0.0;
        let mut hm = 0.0;
        for (i, leg) in entry.legs.iter().enumerate() {
            let Some(last) = leg.last() else {
                return (None, None);
            };
            let Some(t) = get(*last) else {
                return (None, None);
            };
            let frac = entry.fractions.get(i).copied().unwrap_or(f64::NAN);
            let m = total * frac;
            // lb/hr * J/kg -> Btu/hr : 1 J/kg = 4.2992261e-4 Btu/lb
            q += m * (h_in - h(t)) * 4.2992261e-4;
            hm += frac * h(t);
        }
        (Some(q), Some(t_inverse(hm)))
    };
    let (qc, tc) = q_of(&|p| calc.get(&p).copied());
    let (qt, tt) = q_of(&|p| outlets.get(&p).and_then(|o| o.test_f));
    let (qm, tm) = q_of(&|p| outlets.get(&p).and_then(|o| o.model_1973_f));
    MrsPointMetrics {
        test_point: entry.test_point.clone(),
        panel_errors,
        q_bank: MrsTriple {
            calc: qc,
            test: qt,
            model_1973: qm,
        },
        tmix: MrsTriple {
            calc: tc,
            test: tt,
            model_1973: tm,
        },
        tmix_printed: MrsPrinted {
            test: system.and_then(|s| s.tmix_main_test_f),
            model_1973: system.and_then(|s| s.tmix_main_1973_f),
        },
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MrsSummary {
    pub panel_openflume: ErrorStats,
    pub panel_1973: ErrorStats,
    pub tmix_printed_openflume: ErrorStats,
    pub tmix_printed_1973: ErrorStats,
    pub tmix_recomputed_openflume: ErrorStats,
    pub q_bank_openflume_pct: ErrorStats,
    pub q_bank_1973_pct: ErrorStats,
    pub per_point_q_pct: IndexMap<String, f64>,
}

/// Aggregate per-point metrics over a set of test points.
pub fn summarize(points: &[MrsPointMetrics]) -> MrsSummary {
    let pe: Vec<&MrsPanelError> = points.iter().flat_map(|p| p.panel_errors.iter()).collect();
    let e_o: Vec<f64> = pe.iter().map(|x| x.calc - x.test).collect();
    let e73: Vec<f64> = pe
        .iter()
        .filter_map(|x| x.model_1973.map(|m| m - x.test))
        .collect();
    let mut tp_o = Vec::new();
    let mut tp73 = Vec::new();
    let mut tp_re = Vec::new();
    let mut q_o = Vec::new();
    let mut q73 = Vec::new();
    let mut per_point = IndexMap::new();
    for p in points {
        let calc_t = p.tmix.calc;
        if let (Some(c), Some(test)) = (calc_t, p.tmix_printed.test) {
            tp_o.push(c - test);
            if let Some(m) = p.tmix_printed.model_1973 {
                tp73.push(m - test);
            }
        }
        if let (Some(c), Some(t)) = (calc_t, p.tmix.test) {
            tp_re.push(c - t);
        }
        // `p.qBank.test` is also a truthiness test: zero and NaN are out.
        if let (Some(c), Some(test)) = (p.q_bank.calc, p.q_bank.test)
            && test != 0.0
            && !test.is_nan()
        {
            let e = 100.0 * (c / test - 1.0);
            q_o.push(e);
            per_point.insert(p.test_point.clone(), e);
            if let Some(m) = p.q_bank.model_1973 {
                q73.push(100.0 * (m / test - 1.0));
            }
        }
    }
    MrsSummary {
        panel_openflume: error_stats(&e_o),
        panel_1973: error_stats(&e73),
        tmix_printed_openflume: error_stats(&tp_o),
        tmix_printed_1973: error_stats(&tp73),
        tmix_recomputed_openflume: error_stats(&tp_re),
        q_bank_openflume_pct: error_stats(&q_o),
        q_bank_1973_pct: error_stats(&q73),
        per_point_q_pct: per_point,
    }
}
