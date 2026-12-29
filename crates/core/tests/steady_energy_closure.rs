//! Steady energy closure (`solver::energy_closure`): the closure computation
//! on hand-calculable states, and the soft-convergence exit of the steady
//! outer loop gated on it.

mod support;

use openflume_core::fluids::FluidModelExt;
use openflume_core::schema::NodeId;
use openflume_core::schema::SteadyResult;
use openflume_core::solver::{
    ENERGY_CLOSURE_REL_BOUND, build_solver_context, create_initial_state, steady_energy_closure,
};
use serde_json::{Value, json};
use support::models::{example, json as to_json};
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
    assert_eq!(c.worst_node.as_ref().map(NodeId::as_str), Some("dead"));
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

/// The shipped glycol loop with water (HEOS) instead of INCOMP::MPG[0.4]: a
/// closed pumped loop, 5 kW into the cold plate through a convection
/// conductor, out through the radiator's UA = 400 W/K to a 290 K sink.
fn water_loop() -> SteadyResult {
    let mut v = to_json(&example("glycol-coolant-loop"));
    v["fluid"] =
        json!({ "model": "realFluid", "params": { "fluidName": "Water", "backend": "heos" } });
    steady(&cfg(v))
}

/// The case the gate exists for.  Under the TypeScript soft exit (accept once
/// the per-outer Δh < 10⁴·fluid_tol) this loop certified at outer 13 with
/// 43.8 W unaccounted for at the pump suction — closure 2.2e-3 of the 20 kW
/// throughput, 0.9 % of the 5 kW duty, loop temperatures 0.12 K low against
/// the fully settled state (measured without pump work,
/// docs/dev/verification-record.md).  Gated, it iterates on and closes to
/// 8.8e-5 (1.76 W) without pump work and 9.1e-5 (1.82 W) with the pump's
/// 12 W of shaft power in the balance.
#[test]
fn closed_real_fluid_loop_converges_to_the_closure_bound() {
    let r = water_loop();
    assert!(r.converged);
    let c = r
        .energy_closure
        .as_ref()
        .expect("steady results carry energyClosure");
    assert_eq!(c.bound, ENERGY_CLOSURE_REL_BOUND);
    assert!(c.global_relative <= ENERGY_CLOSURE_REL_BOUND, "{c:?}");
    assert!(c.worst_node_relative <= ENERGY_CLOSURE_REL_BOUND, "{c:?}");
    assert!(r.warnings.is_none(), "{:?}", r.warnings);

    // The same closure, from the reported numbers alone.  The suction node
    // mixes the return flow with the (zero-flow) tank line, so its balance is
    // ṁ_return·(h_radOut − h_suction); the cold plate's is
    // ṁ·(h_discharge − h_plate) + Q_conv.  Each within the bound of the
    // throughput (S ≈ 4 × the 5 kW duty: the duty enters both as a heat rate
    // and as ṁΔh at the plate and at the radiator).
    let h = |n: &str| {
        r.nodes[n]
            .properties
            .enthalpy
            .expect("real-fluid node enthalpy")
    };
    let mdot = r.branches["return"].mdot;
    let s = c.scale_w;
    assert!((s - 4.0 * 5000.0).abs() < 0.01 * s, "scale {s}");
    let suction = mdot * (h("radOut") - h("suction"));
    assert!(
        suction.abs() <= ENERGY_CLOSURE_REL_BOUND * s,
        "suction {suction} W"
    );
    let q_plate = r.conductors.as_ref().unwrap()["plateConv"].heat_rate;
    let plate = r.branches["supply"].mdot * (h("discharge") - h("plate")) + q_plate;
    assert!(
        plate.abs() <= ENERGY_CLOSURE_REL_BOUND * s,
        "plate {plate} W"
    );
}

/// A solid with a heat input cooled by an air stream whose every node
/// starts at the solid's temperature.  The first outer's fluid update sees
/// no wall heat; the wall solve then lifts the solid, and the outer loop must
/// not certify before the fluid has received that heat.
#[test]
fn steady_solid_heat_reaches_fluid_that_starts_at_the_solid_temperature() {
    let v = json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "params": { "rho": 1.16, "mu": 1.85e-5, "cp": 1007.0 } },
        "nodes": [
            { "id": "inlet", "type": "boundary", "pressure": 101325.0, "temperature": 303.15 },
            { "id": "duct", "type": "internal", "pressure": 101325.0, "temperature": 303.15, "volume": 0.002 },
            { "id": "outlet", "type": "boundary", "pressure": 101300.0, "temperature": 303.15 }
        ],
        "branches": [
            { "id": "fan", "from": "inlet", "to": "duct", "component": { "type": "flowSource", "massFlow": 0.05 } },
            { "id": "vent", "from": "duct", "to": "outlet", "component": { "type": "orifice", "area": 0.01, "cd": 0.6 } }
        ],
        "solidNodes": [{ "id": "pack", "type": "solid", "temperature": 303.15, "mass": 1.0, "cp": 900.0, "heatInput": 80.0 }],
        "conductors": [{ "id": "cool", "from": "pack", "to": "duct", "type": { "kind": "convection", "h": 70.0, "area": 0.5 } }]
    });
    let r = steady(&cfg(v));
    assert!(r.converged);
    // Energy balance of the duct, closed form: T = T_in + Q/(ṁ cp) and the
    // solid sits Q/(hA) above it.  The settle bar is tol·1e3 = 1e-5 K.
    let t_duct = 303.15 + 80.0 / (0.05 * 1007.0);
    assert!(
        (r.nodes["duct"].temperature - t_duct).abs() < 1e-4,
        "{}",
        r.nodes["duct"].temperature
    );
    let t_pack = t_duct + 80.0 / 35.0;
    let pack = &r.solid_nodes.as_ref().unwrap()["pack"];
    assert!((pack.temperature - t_pack).abs() < 1e-4);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.global_relative < ENERGY_CLOSURE_REL_BOUND, "{c:?}");
    assert!(r.warnings.is_none(), "{:?}", r.warnings);
}

/// The shipped examples whose solids start at their coolant's temperature
/// close their energy balance when run steady.  The models stay transient,
/// as `solve --mode steady` runs them: in steady mode they would not
/// validate (a controller and a current schedule).
#[test]
fn steady_runs_of_solid_heat_examples_close_their_energy_balance() {
    for slug in [
        "phase-change-battery-buffer",
        "thermoelectric-detector-cooler",
    ] {
        let config = example(slug);
        let r = steady(&config);
        assert!(r.converged, "{slug}");
        let c = r.energy_closure.as_ref().unwrap();
        assert!(
            c.global_relative < ENERGY_CLOSURE_REL_BOUND
                && c.worst_node_relative < ENERGY_CLOSURE_REL_BOUND,
            "{slug}: {c:?}"
        );
    }
}
