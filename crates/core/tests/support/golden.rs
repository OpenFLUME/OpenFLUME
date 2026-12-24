//! TypeScript solver goldens (`tests/golden/{examples,builders}`): load a case,
//! run the Rust solver per its mode and compare every result field.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use openflume_core::schema::{NetworkConfig, SolveMode};
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::text::parse_text;
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::Value;

use super::js_value::to_js_value;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub struct GoldenCase {
    pub id: String,
    pub config: NetworkConfig,
    pub golden: Value,
}

/// Load `golden/<kind>/<id>.json` and its config.
pub fn load_case(kind: &str, id: &str) -> GoldenCase {
    let gpath = root().join(format!("tests/golden/{kind}/{id}.json"));
    let golden: Value = serde_json::from_str(&fs::read_to_string(&gpath).unwrap()).unwrap();
    GoldenCase {
        golden,
        ..load_model(kind, id)
    }
}

/// Load the config of an example or builder alone (`golden` is null), for
/// tiers that compare two Rust solves and need no TypeScript result.
pub fn load_model(kind: &str, id: &str) -> GoldenCase {
    let cfg_path = if kind == "examples" {
        root().join(format!("../../examples/{id}.fn"))
    } else {
        root().join(format!("tests/golden/builders/{id}.fn"))
    };
    let text = fs::read_to_string(&cfg_path).unwrap_or_else(|e| panic!("{cfg_path:?}: {e}"));
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{id}: {:?}", parsed.errors);
    GoldenCase {
        id: id.to_string(),
        config: parsed.config.unwrap(),
        golden: Value::Null,
    }
}

/// Solve per `settings.mode`; returns the result as JSON (non-finite numbers
/// encoded as the goldens encode them, [`to_js_value`]) and the wall time.
pub fn run_case(case: &GoldenCase) -> (Value, f64) {
    let start = Instant::now();
    let v = match case.config.settings.mode {
        SolveMode::Steady => {
            to_js_value(&solve_steady(&case.config, SteadyOptions::default()).unwrap()).unwrap()
        }
        SolveMode::Transient => {
            to_js_value(&solve_transient(&case.config, TransientOptions::default()).unwrap())
                .unwrap()
        }
    };
    (v, start.elapsed().as_secs_f64() * 1e3)
}

/// Comparison report.
#[derive(Debug, Default)]
pub struct Report {
    /// Largest relative difference of a physical field and its path.
    pub max_rel: f64,
    pub max_rel_path: String,
    /// Largest relative difference of a solver-noise field (residuals).
    pub max_rel_residual: f64,
    /// Integer counters (iterations, …) that differ: (path, golden, rust).
    pub count_mismatches: Vec<(String, f64, f64)>,
    /// Structural differences (missing/extra keys, type/length/string mismatches).
    pub structural: Vec<String>,
}

/// A golden number: JSON numbers, the dumper's `"NaN"`, `"Infinity"`,
/// `"-Infinity"`, `"-0"` strings, and `null` (an `undefined` array element)
/// as NaN.  The comparator tells `null` and NaN apart itself ([`same_class`]).
fn decode(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => match s.as_str() {
            "NaN" => Some(f64::NAN),
            "Infinity" => Some(f64::INFINITY),
            "-Infinity" => Some(f64::NEG_INFINITY),
            "-0" => Some(-0.0),
            _ => None,
        },
        Value::Null => Some(f64::NAN),
        _ => None,
    }
}

/// Same non-finite class: both `null`, or both the same decoded non-finite
/// value (NaN, +∞, −∞).
///
/// One representation difference is accepted, and only on the per-sample
/// node quality series (`….quality[i]`): TypeScript stores `undefined`
/// outside the two-phase dome (dumped as `null`), Rust's `Vec<f64>` stores
/// the NaN sentinel (`schema::results`, `nan`).  A TypeScript NaN or ±∞
/// there would still have to be matched exactly.
fn same_class(path: &str, g: &Value, r: &Value) -> bool {
    let quality_series = path
        .rsplit('.')
        .next()
        .is_some_and(|last| last.starts_with("quality["));
    match (g.is_null(), r.is_null()) {
        (true, true) => true,
        (true, false) if quality_series => decode(r).is_some_and(f64::is_nan),
        (false, false) => match (decode(g), decode(r)) {
            (Some(a), Some(b)) => (a.is_nan() && b.is_nan()) || a == b,
            _ => false,
        },
        _ => false,
    }
}

fn is_residual_key(path: &str) -> bool {
    let last = path.rsplit('.').next().unwrap_or(path);
    let last = last.split('[').next().unwrap_or(last);
    matches!(
        last,
        "residual" | "stepResiduals" | "stepResidualsScaled" | "ptcDeltaTau"
    )
}

fn is_count_key(path: &str) -> bool {
    let last = path.rsplit('.').next().unwrap_or(path);
    let last = last.split('[').next().unwrap_or(last);
    matches!(
        last,
        "iterations"
            | "stepNewtonIterations"
            | "stepOuterIterations"
            | "outerCapSteps"
            | "steps"
            | "rejectedSteps"
            | "dtAtMinCount"
            | "ptcShrinks"
    )
}

/// Absolute floor below which two values count as equal noise (relative to
/// the largest magnitude of the same array/field).
const ABS_FLOOR: f64 = 1e-300;

fn cmp(path: &str, g: &Value, r: &Value, scale: f64, rep: &mut Report) {
    match (g, r) {
        (Value::Object(go), Value::Object(ro)) => {
            for (k, gv) in go {
                let p = format!("{path}.{k}");
                match ro.get(k) {
                    Some(rv) => cmp(&p, gv, rv, 0.0, rep),
                    None => rep.structural.push(format!("missing in rust: {p}")),
                }
            }
            for k in ro.keys() {
                if !go.contains_key(k) {
                    rep.structural.push(format!("extra in rust: {path}.{k}"));
                }
            }
        }
        (Value::Array(ga), Value::Array(ra)) => {
            if ga.len() != ra.len() {
                rep.structural.push(format!(
                    "length {path}: golden {} rust {}",
                    ga.len(),
                    ra.len()
                ));
                return;
            }
            // Per-array scale: noise near zero in a series is judged against
            // the series magnitude.
            let scale = ga
                .iter()
                .filter_map(decode)
                .filter(|x| x.is_finite())
                .fold(0.0_f64, |a, x| a.max(x.abs()));
            for (i, (gv, rv)) in ga.iter().zip(ra).enumerate() {
                cmp(&format!("{path}[{i}]"), gv, rv, scale, rep);
            }
        }
        (Value::Bool(a), Value::Bool(b)) => {
            if a != b {
                rep.structural
                    .push(format!("bool {path}: golden {a} rust {b}"));
            }
        }
        _ => {
            if let (Value::String(a), Value::String(b)) = (g, r)
                && decode(g).is_none()
            {
                if a != b {
                    rep.structural
                        .push(format!("string {path}: golden {a} rust {b}"));
                }
                return;
            }
            let (Some(a), Some(b)) = (decode(g), decode(r)) else {
                rep.structural
                    .push(format!("type {path}: golden {g} rust {r}"));
                return;
            };
            if is_count_key(path) || path.contains("Iterations[") {
                if a != b {
                    rep.count_mismatches.push((path.to_string(), a, b));
                }
                return;
            }
            if !a.is_finite() || !b.is_finite() || g.is_null() || r.is_null() {
                // Both sides spell their class (null / "NaN" / "Infinity" /
                // "-Infinity"; `run_case` encodes the Rust result like the
                // TypeScript dumper), so it must match exactly.
                if !same_class(path, g, r) {
                    rep.structural
                        .push(format!("non-finite {path}: golden {g} rust {r}"));
                }
                return;
            }
            let denom = a.abs().max(b.abs()).max(scale * 1e-6).max(ABS_FLOOR);
            let rel = if a == b { 0.0 } else { (a - b).abs() / denom };
            if is_residual_key(path) {
                if rel > rep.max_rel_residual {
                    rep.max_rel_residual = rel;
                }
            } else if rel > rep.max_rel {
                rep.max_rel = rel;
                rep.max_rel_path = path.to_string();
            }
        }
    }
}

/// Steady branches whose golden flow is a round-off zero (a dead end or a
/// hydrostatic column at rest: |ṁ| < 1e-8 · max(max |ṁ|, 1e-3 kg/s)).  Their
/// flow-derived fields (ṁ, velocity, Re, Q, G, ½ρV², Mach, and ΔP when it is
/// itself round-off) are solver noise and are reported, not asserted.
fn noise_branches(g: &Value) -> Vec<String> {
    let Some(br) = g.get("branches").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mdot = |v: &Value| v.get("mdot").and_then(decode);
    let max = br
        .values()
        .filter_map(mdot)
        .filter(|m| m.is_finite())
        .fold(0.0_f64, |a, m| a.max(m.abs()));
    let bar = 1e-8 * max.max(1e-3);
    br.iter()
        .filter(|(_, v)| mdot(v).is_some_and(|m| m.abs() < bar))
        .map(|(k, _)| k.clone())
        .collect()
}

pub fn compare(golden_result: &Value, rust: &Value) -> Report {
    let mut rep = Report::default();
    let noise = noise_branches(golden_result);
    if noise.is_empty() {
        cmp("", golden_result, rust, 0.0, &mut rep);
        return rep;
    }
    let mut g = golden_result.clone();
    let mut r = rust.clone();
    for id in &noise {
        let gb = g["branches"][id].take();
        let rb = r["branches"]
            .get_mut(id)
            .map(Value::take)
            .unwrap_or(Value::Null);
        let mut sub = Report::default();
        cmp(&format!(".branches.{id}"), &gb, &rb, 0.0, &mut sub);
        rep.structural.extend(sub.structural);
        rep.max_rel_residual = rep
            .max_rel_residual
            .max(sub.max_rel)
            .max(sub.max_rel_residual);
        g["branches"][id] = Value::Null;
        r["branches"][id] = Value::Null;
    }
    cmp("", &g, &r, 0.0, &mut rep);
    rep
}

/// Cut a transient result to its first `n` samples (time-aligned arrays) and
/// `n − 1` steps (per-step diagnostics), recursively.
/// Takes the Rust-only steady `energyClosure` field out of a result (the
/// TypeScript goldens never carried it, and its W values are residuals —
/// round-off of a converged balance, not comparable across solvers or
/// backends) and asserts it instead: a converged steady result closes its
/// energy balance, globally and at every node, within the bound it reports.
/// Prints the closure; a no-op on results without the field (transient).
/// The Rust-only `newtonIterations` count goes too: the goldens never
/// carried it, and it is solver work, not a result.  So does the Rust-only
/// transient `stepConverged`, after the check that `converged` is the AND
/// of its flags.
pub fn take_energy_closure(id: &str, r: &mut Value) {
    if let Some(o) = r.as_object_mut() {
        o.remove("newtonIterations");
        if let Some(flags) = o.remove("stepConverged") {
            let all = flags
                .as_array()
                .expect("stepConverged is an array")
                .iter()
                .all(|f| f.as_bool() == Some(true));
            assert_eq!(
                o.get("converged"),
                Some(&Value::Bool(all)),
                "{id}: converged is the AND of stepConverged"
            );
        }
    }
    let Some(c) = r.as_object_mut().and_then(|o| o.remove("energyClosure")) else {
        return;
    };
    let bound = c["bound"].as_f64().unwrap();
    let rel = |k: &str| c[k].as_f64().unwrap_or(f64::NAN);
    if r["converged"] == Value::Bool(true) {
        for key in ["globalRelative", "worstNodeRelative"] {
            assert!(
                rel(key) <= bound,
                "{id}: energyClosure.{key} = {:e} > {bound:e}",
                rel(key)
            );
        }
    }
    println!(
        "  energy closure: global {:.2e}, worst node {:.2e} ({}) of {:.4e} W",
        rel("globalRelative"),
        rel("worstNodeRelative"),
        c["worstNode"].as_str().unwrap_or("-"),
        rel("scaleW"),
    );
}

pub fn truncate_samples(v: &mut Value, n: usize) {
    let Some(len) = v.get("times").and_then(Value::as_array).map(Vec::len) else {
        return;
    };
    fn walk(v: &mut Value, len: usize, n: usize) {
        match v {
            Value::Object(o) => {
                for (k, x) in o.iter_mut() {
                    if k == "events" {
                        continue;
                    }
                    walk(x, len, n);
                }
            }
            Value::Array(a) => {
                if a.len() == len {
                    a.truncate(n);
                } else if a.len() + 1 == len {
                    a.truncate(n - 1);
                }
                for x in a.iter_mut() {
                    walk(x, len, n);
                }
            }
            _ => {}
        }
    }
    walk(v, len, n);
}
