//! Solver helpers for integration tests: decode a JSON config (the TS test
//! fixtures are object literals) and solve it.

use openflume_core::config::decode_network_config;
use openflume_core::schema::{NetworkConfig, SteadyResult, TransientResult};
use openflume_core::solver::{SolverError, SteadyOptions, solve_steady};
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::Value;

/// Decode a JSON network config; panics with the decode error.  Fills in
/// `meta` and canvas coordinates when the fixture omits them.
pub fn cfg(v: Value) -> NetworkConfig {
    let mut v = v;
    if v.get("meta").is_none() {
        v["meta"] = serde_json::json!({ "name": "test", "version": 2 });
    }
    for key in ["nodes", "solidNodes"] {
        if let Some(arr) = v.get_mut(key).and_then(Value::as_array_mut) {
            for n in arr {
                if n.get("x").is_none() {
                    n["x"] = 0.into();
                }
                if n.get("y").is_none() {
                    n["y"] = 0.into();
                }
            }
        }
    }
    decode_network_config(&v).unwrap_or_else(|e| panic!("fixture decodes: {e}"))
}

pub fn steady(c: &NetworkConfig) -> SteadyResult {
    solve_steady(c, SteadyOptions::default()).expect("steady solve")
}

pub fn try_steady(c: &NetworkConfig) -> Result<SteadyResult, SolverError> {
    solve_steady(c, SteadyOptions::default())
}

pub fn transient(c: &NetworkConfig) -> TransientResult {
    solve_transient(c, TransientOptions::default()).expect("transient solve")
}

pub fn try_transient(c: &NetworkConfig) -> Result<TransientResult, SolverError> {
    solve_transient(c, TransientOptions::default())
}

pub fn steady_json(v: Value) -> SteadyResult {
    steady(&cfg(v))
}

pub fn transient_json(v: Value) -> TransientResult {
    transient(&cfg(v))
}

/// Last element of a series.
pub fn last(v: &[f64]) -> f64 {
    *v.last().expect("non-empty series")
}

/// `toBeCloseTo(expected, digits)`: |a − e| < 10^(−digits) / 2.
pub fn close_to(actual: f64, expected: f64, digits: i32) -> bool {
    (actual - expected).abs() < 10f64.powi(-digits) / 2.0
}

#[macro_export]
macro_rules! assert_close {
    ($a:expr, $e:expr, $digits:expr) => {{
        let (a, e): (f64, f64) = ($a, $e);
        assert!(
            $crate::support::solve::close_to(a, e, $digits),
            "{} = {a} not close to {e} ({} digits)",
            stringify!($a),
            $digits
        );
    }};
}

#[macro_export]
macro_rules! assert_rel {
    ($a:expr, $e:expr, $tol:expr) => {{
        let (a, e, tol): (f64, f64, f64) = ($a, $e, $tol);
        let rel = (a - e).abs() / e.abs().max(1e-300);
        assert!(rel <= tol, "{} = {a} vs {e}: rel {rel:e} > {tol:e}", stringify!($a));
    }};
}
