//! Port of `multiFluidReal.test.ts` (scientific tier): two CoolProp-class
//! continua (nitrogen default, hydrogen named) on the (P, h) path in one
//! network, coupled only through a solid wall.

use openflume_core::math::DetMath;

mod support;

use openflume_core::fluids::FluidModelExt;
use openflume_core::solver::{build_solver_context, create_initial_state};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady};

fn nitrogen_hydrogen_hx() -> Value {
    let orifice = |id: &str, from: &str, to: &str| {
        json!({ "id": id, "from": from, "to": to,
        "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } })
    };
    json!({
        "meta": { "name": "n2-h2-hx", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "fluids": { "h2": { "model": "realFluid", "params": { "fluidName": "Hydrogen" } } },
        "nodes": [
            { "id": "n2_in", "type": "boundary", "x": 0, "y": 0, "pressure": 200_000, "temperature": 320 },
            { "id": "n2_j", "type": "internal", "x": 1, "y": 0, "pressure": 150_000, "temperature": 320, "volume": 0.01 },
            { "id": "n2_out", "type": "boundary", "x": 2, "y": 0, "pressure": 100_000, "temperature": 320 },
            { "id": "h2_in", "type": "boundary", "x": 0, "y": 1, "pressure": 200_000, "temperature": 280, "fluid": "h2" },
            { "id": "h2_j", "type": "internal", "x": 1, "y": 1, "pressure": 150_000, "temperature": 280, "volume": 0.01, "fluid": "h2" },
            { "id": "h2_out", "type": "boundary", "x": 2, "y": 1, "pressure": 100_000, "temperature": 280, "fluid": "h2" }
        ],
        "solidNodes": [{ "id": "wall", "type": "solid", "x": 1, "y": 0.5, "temperature": 300, "mass": 1, "cp": 500 }],
        "conductors": [
            { "id": "cv_n2", "from": "n2_j", "to": "wall", "type": { "kind": "convection", "h": 200, "area": 0.02 } },
            { "id": "cv_h2", "from": "h2_j", "to": "wall", "type": { "kind": "convection", "h": 200, "area": 0.02 } }
        ],
        "branches": [orifice("n2_1", "n2_in", "n2_j"), orifice("n2_2", "n2_j", "n2_out"), orifice("h2_1", "h2_in", "h2_j"), orifice("h2_2", "h2_j", "h2_out")]
    })
}

fn close(a: f64, b: f64, digits: i32) {
    assert!((a - b).abs() < 0.5 * 10f64.dpowi(-digits), "{a} vs {b}");
}

#[test]
fn uses_per_node_state_ph_and_keeps_nitrogen_vs_hydrogen_densities_distinct() {
    let config = cfg(nitrogen_hydrogen_hx());
    assert_eq!(validate_network(&config), Vec::<String>::new());
    let ctx = build_solver_context(&config).unwrap();
    assert!(ctx.is_real_fluid);
    let n2 = ctx.fluid_assignment.node("n2_j").unwrap().clone();
    let h2 = ctx.fluid_assignment.node("h2_j").unwrap().clone();
    assert_eq!(n2.metadata().name.unwrap(), "Nitrogen");
    assert_eq!(h2.metadata().name.unwrap(), "Hydrogen");
    assert!(std::sync::Arc::ptr_eq(&n2, &ctx.fluid));
    assert!(!std::sync::Arc::ptr_eq(&h2, &ctx.fluid));

    let state = create_initial_state(&ctx, &config).unwrap();
    let node_h = state.node_h.as_ref().expect("coupled h state");
    let (i_n2, i_h2) = (ctx.node_index["n2_j"], ctx.node_index["h2_j"]);
    let ph_n2 = n2.state_ph(state.node_p[i_n2], node_h[i_n2]).unwrap();
    close(ph_n2.rho, state.node_rho[i_n2], 8);
    close(ph_n2.t, state.node_t[i_n2], 8);
    let ph_h2 = h2.state_ph(state.node_p[i_h2], node_h[i_h2]).unwrap();
    close(ph_h2.rho, state.node_rho[i_h2], 8);
    close(ph_h2.t, state.node_t[i_h2], 8);
    assert!(state.node_rho[i_n2] > state.node_rho[i_h2] * 5.0);

    let res = steady(&config);
    assert!(res.converged);
    let n2_solved = n2
        .density(res.nodes["n2_j"].pressure, res.nodes["n2_j"].temperature)
        .unwrap();
    let h2_solved = h2
        .density(res.nodes["h2_j"].pressure, res.nodes["h2_j"].temperature)
        .unwrap();
    close(res.nodes["n2_j"].density, n2_solved, 4);
    close(res.nodes["h2_j"].density, h2_solved, 4);
    assert!((res.nodes["n2_j"].density - res.nodes["h2_j"].density).abs() > 0.05);
    assert!(res.nodes["h2_j"].temperature > 280.0);
    assert!(res.nodes["n2_j"].temperature < 320.0);
}
