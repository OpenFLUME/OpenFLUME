//! Element-wise comparison of two saved `TransientResult` JSON documents
//! (`scripts/compare-transient-results.ts`), e.g. the files written by the
//! `transient_perf` example before and after a solver change.
//!
//! Every numeric history (node P/T/ρ/h/…, branch ṁ, solid T, conductor Q/h,
//! per-step residual and iteration series) is compared over the common prefix
//! of steps (or the first `steps`), and per-group max |Δ|, max relative Δ and
//! the number of bit-identical entries are reported.  Entity ids collapse
//! into one group per quantity.

use std::collections::BTreeMap;

use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stat {
    pub n: usize,
    pub identical: usize,
    pub max_abs: f64,
    pub max_rel: f64,
    /// `path[i] x vs y` of the largest relative difference.
    pub where_: String,
}

#[derive(Clone, Debug)]
pub struct TransientComparison {
    /// Common time points compared.
    pub n_times: usize,
    /// Last compared time (`times[n_times - 1]` of the first document).
    pub t_last: f64,
    pub groups: BTreeMap<String, Stat>,
}

impl TransientComparison {
    /// Overall max relative difference.
    pub fn worst(&self) -> f64 {
        self.groups.values().fold(0.0, |w, s| w.max(s.max_rel))
    }

    /// The table the TypeScript script printed.
    pub fn format(&self) -> String {
        let mut out = format!(
            "common time points: {} (t = 0 … {})\n",
            self.n_times, self.t_last
        );
        out.push_str(&format!(
            "{:<40} {:>8} {:>10} {:>12} {:>12}\n",
            "group", "entries", "identical", "max|Δ|", "max relΔ"
        ));
        for (g, s) in &self.groups {
            out.push_str(&format!(
                "{:<40} {:>8} {:>10} {:>12.3e} {:>12.3e}{}\n",
                g,
                s.n,
                s.identical,
                s.max_abs,
                s.max_rel,
                if s.max_rel > 0.0 {
                    format!("  @ {}", s.where_)
                } else {
                    String::new()
                }
            ));
        }
        out.push_str(&format!(
            "overall max relative difference: {:.3e}\n",
            self.worst()
        ));
        out
    }
}

fn is_number_series(a: &[Value]) -> bool {
    a.first().is_some_and(Value::is_number)
}

/// JS `Object.is` on doubles: NaN equals NaN, +0 differs from −0.
fn object_is(x: f64, y: f64) -> bool {
    (x.is_nan() && y.is_nan()) || (x == y && x.is_sign_negative() == y.is_sign_negative())
}

fn series_value(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        // TransientResult JSON encodes NaN/±Infinity as strings.
        Value::String(s) => match s.as_str() {
            "NaN" => f64::NAN,
            "Infinity" => f64::INFINITY,
            "-Infinity" => f64::NEG_INFINITY,
            _ => f64::NAN,
        },
        _ => f64::NAN,
    }
}

fn walk(
    a: &Value,
    b: &Value,
    path: &mut Vec<String>,
    n_times: usize,
    groups: &mut BTreeMap<String, Stat>,
) {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            if is_number_series(x) {
                let n = x.len().min(y.len()).min(n_times);
                let g: String = path
                    .iter()
                    .filter(|p| !p.starts_with('#'))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(".");
                let s = groups.entry(g).or_default();
                for i in 0..n {
                    let (xv, yv) = (series_value(&x[i]), series_value(&y[i]));
                    s.n += 1;
                    if object_is(xv, yv) {
                        s.identical += 1;
                        continue;
                    }
                    let d = (xv - yv).abs();
                    let r = d / f64::max(f64::max(xv.abs(), yv.abs()), 1e-300);
                    if d > s.max_abs {
                        s.max_abs = d;
                    }
                    if r > s.max_rel {
                        s.max_rel = r;
                        s.where_ = format!("{}[{i}] {xv} vs {yv}", path.join("."));
                    }
                }
                return;
            }
            let n = x.len().min(y.len()).min(n_times);
            for i in 0..n {
                walk(&x[i], &y[i], path, n_times, groups);
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            for (k, xv) in x {
                let Some(yv) = y.get(k) else { continue };
                let is_id = path.last().is_some_and(|l| {
                    ["nodes", "branches", "solidNodes", "conductors", "junctions"]
                        .contains(&l.as_str())
                });
                path.push(if is_id { format!("#{k}") } else { k.clone() });
                walk(xv, yv, path, n_times, groups);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Compare two `TransientResult` documents (see the module docs).  `steps`
/// limits the comparison to the first `steps` steps (`steps + 1` time points).
pub fn compare_transient_results(
    a: &Value,
    b: &Value,
    steps: Option<usize>,
) -> Result<TransientComparison, String> {
    let times = |v: &Value| -> Result<Vec<f64>, String> {
        v.get("times")
            .and_then(Value::as_array)
            .map(|t| t.iter().map(series_value).collect())
            .ok_or_else(|| "document has no `times` array".to_string())
    };
    let (ta, tb) = (times(a)?, times(b)?);
    let n_times = ta
        .len()
        .min(tb.len())
        .min(steps.map_or(usize::MAX, |s| s + 1));
    let mut groups = BTreeMap::new();
    walk(a, b, &mut Vec::new(), n_times, &mut groups);
    Ok(TransientComparison {
        n_times,
        t_last: ta.get(n_times.wrapping_sub(1)).copied().unwrap_or(f64::NAN),
        groups,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(p: &[f64]) -> Value {
        json!({
            "times": [0.0, 1.0, 2.0],
            "nodes": { "a": { "pressure": p, "temperature": [300.0, 300.0, 300.0] },
                       "b": { "pressure": [p[0] * 2.0, p[1] * 2.0, p[2] * 2.0] } },
            "branches": { "x": { "mdot": [0.0, 1.0, 2.0] } },
        })
    }

    #[test]
    fn identical_documents_have_zero_difference() {
        let a = doc(&[1.0, 2.0, 3.0]);
        let c = compare_transient_results(&a, &a, None).unwrap();
        assert_eq!(c.n_times, 3);
        assert_eq!(c.worst(), 0.0);
        let s = &c.groups["nodes.pressure"];
        // Entity ids collapse: a.pressure and b.pressure are one group.
        assert_eq!((s.n, s.identical), (6, 6));
        assert!(
            c.format()
                .contains("overall max relative difference: 0.000e0")
        );
    }

    #[test]
    fn differences_are_grouped_and_located() {
        let a = doc(&[1.0, 2.0, 3.0]);
        let b = doc(&[1.0, 2.0, 3.3]);
        let c = compare_transient_results(&a, &b, None).unwrap();
        let s = &c.groups["nodes.pressure"];
        assert_eq!(s.identical, 4);
        assert!((s.max_abs - 0.6).abs() < 1e-12, "{}", s.max_abs);
        assert!((s.max_rel - 0.3 / 3.3).abs() < 1e-12);
        assert!(s.where_.starts_with("nodes.#a.pressure[2]"), "{}", s.where_);
        assert_eq!(c.groups["nodes.temperature"].identical, 3);
    }

    #[test]
    fn step_limit_truncates_to_a_common_prefix() {
        let a = doc(&[1.0, 2.0, 3.0]);
        let b = doc(&[1.0, 2.0, 3.3]);
        let c = compare_transient_results(&a, &b, Some(1)).unwrap();
        assert_eq!(c.n_times, 2);
        assert_eq!(c.worst(), 0.0);
        assert_eq!(c.groups["nodes.pressure"].n, 4);
    }

    #[test]
    fn missing_times_is_an_error() {
        assert!(compare_transient_results(&json!({}), &json!({}), None).is_err());
    }
}
