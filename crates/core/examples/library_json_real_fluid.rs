//! Build a network as JSON in code and solve it with a real fluid
//! (user manual §5.5).
//!
//! `cargo run --release -p openflume-core --example library_json_real_fluid`
//!
//! Nitrogen at 300 K flows through an orifice from 10 bar to 8 bar. The
//! real-fluid equation of state (`openflume-heos`) is built in: there is no
//! initialisation step and nothing to download.
use openflume_core::config::decode_and_validate_network;
use openflume_core::solver::{SteadyOptions, solve_steady};
use serde_json::json;

fn main() {
    let model = json!({
        "meta": { "version": 2, "name": "N2 orifice" },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "in",  "type": "boundary", "x": 0, "y": 0, "pressure": 1.0e6, "temperature": 300.0 },
            { "id": "out", "type": "boundary", "x": 200, "y": 0, "pressure": 0.8e6, "temperature": 300.0 }
        ],
        "branches": [
            { "id": "o", "from": "in", "to": "out",
              "component": { "type": "orifice", "area": 1.0e-4, "cd": 0.6 } }
        ]
    });

    // Rejects unknown fields and wrong types with a path (`Err`); semantic
    // problems come back as strings in `errors` (empty means runnable).
    let decoded = decode_and_validate_network(&model).expect("structurally valid");
    assert!(
        decoded.errors.is_empty(),
        "invalid network: {:?}",
        decoded.errors
    );

    let result = solve_steady(&decoded.config, SteadyOptions::default()).expect("solves");
    assert!(result.converged, "residual = {:e}", result.residual);
    println!("mdot = {:.5} kg/s", result.branches["o"].mdot);
    println!("density in = {:.3} kg/m3", result.nodes["in"].density);
}
