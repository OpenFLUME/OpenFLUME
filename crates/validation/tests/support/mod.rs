//! Shared helpers of the integration tests.
#![allow(dead_code)]

use std::path::PathBuf;

use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};
use openflume_validation::Error;
use serde_json::Value;

/// Read a golden file of `tests/golden`.
pub fn golden(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Deep comparison of two JSON values.  Numbers compare by value (the
/// TypeScript dump prints `5`, the Rust serializer `5.0`) with relative
/// tolerance `rel` (0 ⇒ exactly equal); objects compare as maps.
pub fn assert_json_close(actual: &Value, expected: &Value, rel: f64, path: &str) {
    if let Err(e) = json_diff(actual, expected, rel, path) {
        panic!("{e}");
    }
}

pub fn json_diff(actual: &Value, expected: &Value, rel: f64, path: &str) -> Result<(), String> {
    match (actual, expected) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            let ok = if rel == 0.0 {
                a == b
            } else {
                (a - b).abs() <= rel * a.abs().max(b.abs())
            };
            if ok {
                Ok(())
            } else {
                Err(format!("{path}: {a} != {b} (rel {rel})"))
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Err(format!("{path}: array length {} != {}", a.len(), b.len()));
            }
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                json_diff(x, y, rel, &format!("{path}[{i}]"))?;
            }
            Ok(())
        }
        (Value::Object(a), Value::Object(b)) => {
            for k in a.keys() {
                if !b.contains_key(k) {
                    return Err(format!(
                        "{path}: unexpected key {k} (value {})",
                        short(&a[k])
                    ));
                }
            }
            for k in b.keys() {
                if !a.contains_key(k) {
                    return Err(format!(
                        "{path}: missing key {k} (expected {})",
                        short(&b[k])
                    ));
                }
            }
            for (k, x) in a {
                json_diff(x, &b[k], rel, &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        (a, b) if a == b => Ok(()),
        (a, b) => Err(format!("{path}: {} != {}", short(a), short(b))),
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 200 {
        format!("{}…", &s[..200])
    } else {
        s
    }
}

/// `serde_json::to_value` of a serializable value.
pub fn to_json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).expect("serializable")
}

/// The steady solver (`openflume_core::solver::solve_steady`) behind the
/// harness's solver seam.
pub fn solve_steady(cfg: &NetworkConfig) -> Result<SteadyResult, Error> {
    openflume_core::solver::solve_steady(cfg, Default::default())
        .map_err(|e| Error::Network(e.to_string()))
}

/// The transient solver (`openflume_core::transient::solve_transient`).
pub fn solve_transient(cfg: &NetworkConfig) -> Result<TransientResult, Error> {
    openflume_core::transient::solve_transient(cfg, Default::default())
        .map_err(|e| Error::Network(e.to_string()))
}

/// Round-trip a config through the persisted JSON form (what the builders'
/// goldens are compared in).
pub fn config_json(cfg: &NetworkConfig) -> Value {
    to_json(cfg)
}

/// The directory of the digitized CSVs.
pub fn digitized_dir() -> PathBuf {
    openflume_validation::data::digitized_dir()
}
