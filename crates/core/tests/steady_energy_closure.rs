//! Steady energy closure (`solver::energy_closure`): the closure computation
//! on hand-calculable states, and the soft-convergence exit of the steady
//! outer loop gated on it.

mod support;

use openflume_core::fluids::FluidModelExt;
use openflume_core::solver::{
    ENERGY_CLOSURE_REL_BOUND, build_solver_context, create_initial_state, steady_energy_closure,
};
use serde_json::{Value, json};
use support::solve::{cfg, steady};

/// in (boundary, 300 K) → b1 → n1 (internal, 310 K, 1 kW heat input,
/// convection from a 350 K solid with h·A = 10 W/(m²·K) · 2 m²) → b2 → out.
fn chain(fluid: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": fluid,
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 2e5, "temperature": 300 },
            { "id": "n1", "type": "internal", "pressure": 1.5e5, "temperature": 310,
              "heatInput": 1000 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 },
        ],
        "solidNodes": [ { "id": "s", "type": "solid", "temperature": 350, "mass": 1, "cp": 500 } ],
        "branches": [
            { "id": "b1", "from": "in", "to": "n1",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "b2", "from": "n1", "to": "out",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
        ],
        "conductors": [
            { "id": "c", "from": "s", "to": "n1", "type": { "kind": "convection", "h": 10, "area": 2 } },
        ],
    })
}

/// Legacy (analytic) path, incompressible liquid with h = cp·T:
/// R = ṁ·cp·(T_in − T_n1) + Q + h·A·(T_s − T_n1)
///   = 0.1·4000·(300 − 310) + 1000 + 20·(350 − 310) = −4000 + 1000 + 800 = −2200 W,
/// scale S = ṁ·cp·|T_in − T_n1| + |Q| + |h·A·ΔT| = 4000 + 1000 + 800 = 5800 W.
#[test]
fn closure_of_a_hand_calculable_legacy_state() {
    let config = cfg(chain(json!({
        "model": "incompressible", "params": { "rho": 1000, "mu": 0.001, "cp": 4000 }
    })));
    let ctx = build_solver_context(&config).unwrap();
    let mut state = create_initial_state(&ctx, &config).unwrap();
    state.mdots.fill(0.1);
    let h_map = vec![None; ctx.conductors.len()];
    let c = steady_energy_closure(&ctx, &state, &h_map, false).unwrap();
    assert_eq!(c.nodes_checked, 1);
    assert_eq!(c.nodes_excluded, 0);
    assert_eq!(c.worst_node, Some(ctx.node_index["n1"]));
    // Exact up to the round-off of cp·T products of ~1.2e5 W (≤ 1e-9 W).
    assert!((c.global_w - -2200.0).abs() < 1e-9, "{}", c.global_w);
    assert!(
        (c.worst_node_w - -2200.0).abs() < 1e-9,
        "{}",
        c.worst_node_w
    );
    assert!((c.scale_w - 5800.0).abs() < 1e-9, "{}", c.scale_w);
    assert!((c.global_rel() - 2200.0 / 5800.0).abs() < 1e-15);
    assert!(!c.within(ENERGY_CLOSURE_REL_BOUND));

    // No flow at all: the node's balance does not determine its state, but a
    // convection conductor still couples it — it stays checked (R = Q + q_conv).
    state.mdots.fill(0.0);
    let c = steady_energy_closure(&ctx, &state, &h_map, false).unwrap();
    assert_eq!(c.nodes_checked, 1);
    assert!((c.global_w - 1800.0).abs() < 1e-9, "{}", c.global_w);
    // An offset-free scale: the 1.8 kW of heat, no enthalpy magnitude.
    assert!((c.scale_w - 1800.0).abs() < 1e-9, "{}", c.scale_w);
}

/// Segregated real-fluid path: the enthalpies are the state's h unknowns,
/// read back here from the state the closure saw (water, HEOS).
#[test]
fn closure_of_a_hand_calculable_real_fluid_state() {
    let config = cfg(chain(json!({
        "model": "realFluid", "params": { "fluidName": "Water", "backend": "heos" }
    })));
    let ctx = build_solver_context(&config).unwrap();
    let mut state = create_initial_state(&ctx, &config).unwrap();
    state.mdots.fill(0.1);
    let (i_in, i_n1) = (ctx.node_index["in"], ctx.node_index["n1"]);
    let (h_in, h_n1) = (state.h(i_in).unwrap(), state.h(i_n1).unwrap());
    // The state's h is the EOS enthalpy at the configured (P, T).
    let water = &ctx.node_fluid[i_n1];
    assert_eq!(h_n1, water.enthalpy_pt(1.5e5, 310.0).unwrap());
    let t_n1 = state.node_t[i_n1];
    let expect = 0.1 * (h_in - h_n1) + 1000.0 + 20.0 * (350.0 - t_n1);
    let scale = 0.1 * (h_in - h_n1).abs() + 1000.0 + (20.0 * (350.0 - t_n1)).abs();
    let h_map = vec![None; ctx.conductors.len()];
    let c = steady_energy_closure(&ctx, &state, &h_map, false).unwrap();
    assert_eq!(c.nodes_checked, 1);
    assert!(
        (c.global_w - expect).abs() <= 1e-12 * scale,
        "{} vs {expect}",
        c.global_w
    );
    assert!(
        (c.scale_w - scale).abs() <= 1e-12 * scale,
        "{} vs {scale}",
        c.scale_w
    );
}

/// A converged steady result that does not close carries a warning, whatever
/// exit certified it.  A stagnant real-fluid node (a dead end off a flowing
/// line) heated through a convection conductor from a solid with a 100 W
/// load has no steady state: the heat has nowhere to go.  The segregated
/// update holds the node's h (no outflow), the wall settles at the conductor
/// ΔT that carries 100 W, and the strict settle bar certifies the state — with
/// the whole 100 W unbalanced at the node.
#[test]
fn a_converged_state_that_does_not_close_is_flagged() {
    let r = steady(&cfg(json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Water", "backend": "heos" } },
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 2e5, "temperature": 300 },
            { "id": "tee", "type": "internal", "pressure": 1.5e5, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "dead", "type": "internal", "pressure": 1.5e5, "temperature": 300 },
        ],
        "solidNodes": [ { "id": "s", "type": "solid", "temperature": 300, "mass": 1, "cp": 500,
                          "heatInput": 100 } ],
        "branches": [
            { "id": "b1", "from": "in", "to": "tee",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "b2", "from": "tee", "to": "out",
              "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } },
            { "id": "stub", "from": "tee", "to": "dead",
              "component": { "type": "pipe", "length": 0.1, "diameter": 0.01, "roughness": 1e-5 } },
        ],
        "conductors": [
            { "id": "c", "from": "s", "to": "dead", "type": { "kind": "convection", "h": 100, "area": 0.1 } },
        ],
    })));
    let c = r.energy_closure.as_ref().unwrap();
    assert!(r.converged, "{c:?}");
    assert_eq!(c.worst_node.as_deref(), Some("dead"));
    // The full 100 W, to the solid's settle tolerance.
    assert!((c.worst_node_w - 100.0).abs() < 1e-3, "{c:?}");
    assert!(c.worst_node_relative > ENERGY_CLOSURE_REL_BOUND);
    let warnings = r.warnings.as_deref().unwrap_or_default();
    assert!(
        warnings
            .iter()
            .any(|w| w.starts_with("energy balance closes only to") && w.contains("dead")),
        "{warnings:?}"
    );
}
