//! Small builders for the inline `NetworkConfig` literals of the report
//! scripts (JSON assembled and decoded through the core schema decoder).

use openflume_core::schema::{NetworkConfig, SteadyResult};
use serde_json::{Value, json};

use super::solve_steady;
use crate::error::{Error, Result};
use crate::network::{decode_config, require_valid};

pub fn node(id: &str, kind: &str, x: f64, y: f64, p: f64, t: f64) -> Value {
    json!({ "id": id, "type": kind, "x": x, "y": y, "pressure": p, "temperature": t })
}
pub fn boundary(id: &str, x: f64, y: f64, p: f64, t: f64) -> Value {
    node(id, "boundary", x, y, p, t)
}
pub fn internal(id: &str, x: f64, y: f64, p: f64, t: f64) -> Value {
    node(id, "internal", x, y, p, t)
}
pub fn branch(id: &str, from: &str, to: &str, component: Value) -> Value {
    json!({ "id": id, "from": from, "to": to, "component": component })
}

/// `{ meta: {name, version: 2}, settings, fluid, nodes, branches }` decoded.
pub fn network(
    name: &str,
    settings: Value,
    fluid: Value,
    nodes: Vec<Value>,
    branches: Vec<Value>,
) -> Result<NetworkConfig> {
    decode_config(
        name,
        json!({
            "meta": { "name": name, "version": 2 },
            "settings": settings,
            "fluid": fluid,
            "nodes": nodes,
            "branches": branches,
        }),
    )
}

pub fn steady_settings(relaxation: f64) -> Value {
    json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": relaxation })
}

pub fn water() -> Value {
    json!({ "model": "incompressible", "preset": "water" })
}

/// `runSolve` of the steady scripts: validate, solve, require convergence.
pub fn run_steady(config: &NetworkConfig) -> Result<SteadyResult> {
    require_valid("invalid network", config)
        .map_err(|e| Error::Network(format!("invalid network: {e}")))?;
    let res = solve_steady(config)?;
    if !res.converged {
        return Err(Error::Network(format!(
            "solve did not converge for {}",
            config.meta.name
        )));
    }
    Ok(res)
}

/// Solve without requiring convergence (the compressible report records the
/// `converged` flag in its table instead of aborting).
pub fn run_steady_unchecked_converged(config: &NetworkConfig) -> Result<SteadyResult> {
    solve_steady(config)
}
