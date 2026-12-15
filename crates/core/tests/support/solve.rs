//! Solver helpers for integration tests: decode a JSON config (the TS test
//! fixtures are object literals) and solve it.

use openflume_core::config::decode_network_config;
use openflume_core::math::DetMath;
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
    (actual - expected).abs() < 10f64.dpowi(-digits) / 2.0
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
        assert!(
            rel <= tol,
            "{} = {a} vs {e}: rel {rel:e} > {tol:e}",
            stringify!($a)
        );
    }};
}

/// RK4 integrator for dy/dt = f(t, y) (the TS tests' `rk4Vec`).
pub fn rk4_vec(
    f: impl Fn(f64, &[f64]) -> Vec<f64>,
    y0: &[f64],
    t0: f64,
    tf: f64,
    dt: f64,
) -> Vec<f64> {
    let mut y = y0.to_vec();
    let mut t = t0;
    let steps = ((tf - t0) / dt).ceil() as usize;
    let h = (tf - t0) / steps as f64;
    for _ in 0..steps {
        let k1 = f(t, &y);
        let y2: Vec<f64> = y.iter().zip(&k1).map(|(v, k)| v + h * k / 2.0).collect();
        let k2 = f(t + h / 2.0, &y2);
        let y3: Vec<f64> = y.iter().zip(&k2).map(|(v, k)| v + h * k / 2.0).collect();
        let k3 = f(t + h / 2.0, &y3);
        let y4: Vec<f64> = y.iter().zip(&k3).map(|(v, k)| v + h * k).collect();
        let k4 = f(t + h, &y4);
        for j in 0..y.len() {
            y[j] += (h / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]);
        }
        t += h;
    }
    y
}

/// Air tank blowdown (0.1 m³, 1 MPa → 0.1 MPa through a 1e-4 m² Cd 0.6
/// orifice) integrated by RK4: (P_ref, T_ref) at `end`.
pub fn blowdown_reference(end: f64) -> (f64, f64) {
    let (r, cp) = (287.0, 1005.0);
    let cv = cp - r;
    let (t0, v, p0, pout) = (300.0, 0.1, 1e6, 1e5);
    let orifice = openflume_core::components::Orifice::new(1e-4, 0.6);
    let m0 = (p0 * v) / (r * t0);
    let ode = |_t: f64, y: &[f64]| {
        let t = y[1] / (y[0] * cv);
        let p = (y[0] * r * t) / v;
        let mdot = orifice.mass_flow(p, pout, t, r, 1.4);
        vec![-mdot, -mdot * cp * t]
    };
    let y = rk4_vec(ode, &[m0, m0 * cv * t0], 0.0, end, 1e-4);
    let t_ref = y[1] / (y[0] * cv);
    ((y[0] * r * t_ref) / v, t_ref)
}
