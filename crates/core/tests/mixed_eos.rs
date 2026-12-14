//! Port of `mixedEos.test.ts` — an idealGas hot duct thermally coupled through
//! a solid wall to a realFluid (CoolProp Water) coolant loop.  Every case is a
//! whole-network solve over a real fluid.
//!
//! Fluid-level behaviour it relies on (per-node property dispatch through the
//! `FluidModel` trait, capabilities declaring the energy unknown) is covered
//! in `fluid_capabilities.rs`.

mod support;

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

/// Hot air (idealGas, default fluid) at 700 K over a wall cooled by liquid
/// water (realFluid, named) at 300 K.  Tsat(2 bar) ≈ 393 K — the coolant node
/// stays deeply subcooled at these heat rates.
fn gas_over_water_jacket() -> Value {
    let pipe = |id: &str, from: &str, to: &str, d: f64| {
        json!({ "id": id, "from": from, "to": to,
                "component": { "type": "pipe", "length": 0.5, "diameter": d, "roughness": 1e-5 } })
    };
    json!({
        "meta": { "name": "mixed-eos jacket", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 300 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "fluids": { "h2o": { "model": "realFluid", "params": { "fluidName": "Water" } } },
        "nodes": [
            { "id": "g_in", "type": "boundary", "x": 0, "y": 1, "pressure": 3.0e5, "temperature": 700 },
            { "id": "g", "type": "internal", "x": 1, "y": 1, "pressure": 2.95e5, "temperature": 700, "volume": 1e-3 },
            { "id": "g_out", "type": "boundary", "x": 2, "y": 1, "pressure": 2.9e5, "temperature": 700 },
            { "id": "c_in", "type": "boundary", "x": 0, "y": 0, "pressure": 2.2e5, "temperature": 300, "fluid": "h2o" },
            { "id": "c", "type": "internal", "x": 1, "y": 0, "pressure": 2.1e5, "temperature": 300, "volume": 1e-3, "fluid": "h2o" },
            { "id": "c_out", "type": "boundary", "x": 2, "y": 0, "pressure": 2.0e5, "temperature": 300, "fluid": "h2o" },
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 1, "y": 0.5, "temperature": 400, "mass": 0.05, "cp": 385 },
        ],
        "conductors": [
            { "id": "cv_g", "from": "g", "to": "wall", "type": { "kind": "convection", "h": 400, "area": 0.05 } },
            { "id": "cv_c", "from": "c", "to": "wall", "type": { "kind": "convection", "h": 800, "area": 0.05 } },
        ],
        "branches": [
            pipe("g1", "g_in", "g", 0.02),
            pipe("g2", "g", "g_out", 0.02),
            pipe("c1", "c_in", "c", 0.01),
            pipe("c2", "c", "c_out", 0.01),
        ],
    })
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

#[test]
fn validates_unlike_eos_classes_are_accepted_wall_only_coupling() {
    assert_eq!(validate(&gas_over_water_jacket()), Vec::<String>::new());
}

/// The `validateNetwork` assertions embedded in the KE / transient cases.
#[test]
fn the_kinetic_energy_and_transient_variants_also_validate() {
    let mut ke = gas_over_water_jacket();
    ke["settings"]["kineticEnergy"] = json!(true);
    assert_eq!(validate(&ke), Vec::<String>::new());

    let mut transient = gas_over_water_jacket();
    transient["settings"] = json!({
        "mode": "transient", "tolerance": 1e-6, "dt": 0.05, "endTime": 3.0,
        "maxIterations": 200, "relaxation": 0.7,
    });
    assert_eq!(validate(&transient), Vec::<String>::new());
}

fn steady_of(doc: &Value) -> openflume_core::schema::SteadyResult {
    support::solve::steady(&support::solve::cfg(doc.clone()))
}

fn expect_jacket_physics(res: &openflume_core::schema::SteadyResult) {
    let (tg, tc) = (res.nodes["g"].temperature, res.nodes["c"].temperature);
    let tw = res.solid_nodes.as_ref().unwrap()["wall"].temperature;
    // Flow direction as configured (pressure-driven, both loops).
    assert!(res.branches["g1"].mdot > 0.0);
    assert!(res.branches["c1"].mdot > 0.0);
    // Heat path: hot gas above the wall, wall above the coolant.
    assert!(tg > tw && tw > tc);
    // Gas measurably cooled below its inlet, coolant measurably warmed.
    assert!(tg < 699.5);
    assert!(tc > 300.01);
    // Coolant stays liquid (deeply subcooled: Tsat(2 bar) ≈ 393 K).
    assert!(tc < 390.0);
    assert!(res.nodes["c"].density > 900.0);
    // Steady wall stores nothing: the g→wall and c→wall rates are equal and
    // opposite.
    let conductors = res.conductors.as_ref().unwrap();
    let (qg, qc) = (conductors["cv_g"].heat_rate, conductors["cv_c"].heat_rate);
    assert!(qg > 50.0); // a real heat duty, not numerical dust
    assert!((qg + qc).abs() < 0.02 * qg.abs());
}

#[test]
fn steady_segregated_solve_converges_with_per_node_property_dispatch() {
    let res = steady_of(&gas_over_water_jacket());
    assert!(res.converged);
    expect_jacket_physics(&res);
}

#[test]
fn steady_coupled_h_system_kinetic_energy_carries_both_eos_classes() {
    let mut config = gas_over_water_jacket();
    config["settings"]["kineticEnergy"] = json!(true);
    assert_eq!(validate(&config), Vec::<String>::new());
    let res = steady_of(&config);
    assert!(res.converged);
    expect_jacket_physics(&res);
    // The coupled answer agrees with the segregated one to within the genuine
    // KE effect: the gas runs ≈ 120 m/s here, so stagnation-enthalpy
    // transport shifts the static gas temperature by ≲ 1 K (TS measured 0.7 K).
    let reference = steady_of(&gas_over_water_jacket());
    assert!((res.nodes["g"].temperature - reference.nodes["g"].temperature).abs() < 1.5);
    assert!((res.nodes["c"].temperature - reference.nodes["c"].temperature).abs() < 0.5);
    let wall = |r: &openflume_core::schema::SteadyResult| {
        r.solid_nodes.as_ref().unwrap()["wall"].temperature
    };
    assert!((wall(&res) - wall(&reference)).abs() < 1.0);
}

#[test]
fn transient_extended_system_marches_the_mixed_network_to_the_steady_state() {
    let mut config = gas_over_water_jacket();
    config["settings"] = json!({
        "mode": "transient", "tolerance": 1e-6, "dt": 0.05, "endTime": 3.0,
        "maxIterations": 200, "relaxation": 0.7,
    });
    assert_eq!(validate(&config), Vec::<String>::new());
    let res = support::solve::transient(&support::solve::cfg(config));
    assert!(res.converged);
    let steady = steady_of(&gas_over_water_jacket());
    // The slowest pole is the coolant node's flush time ρV/ṁ (a few seconds):
    // at 3 s the march sits within ~1.3 K of the steady solve and still
    // approaching — a 1.5 K bar proves convergence to the right answer.
    let last = |v: &[f64]| *v.last().unwrap();
    assert!(
        (last(&res.solid_nodes.as_ref().unwrap()["wall"].temperature)
            - steady.solid_nodes.as_ref().unwrap()["wall"].temperature)
            .abs()
            < 1.5
    );
    assert!((last(&res.nodes["g"].temperature) - steady.nodes["g"].temperature).abs() < 1.5);
    assert!((last(&res.nodes["c"].temperature) - steady.nodes["c"].temperature).abs() < 1.5);
    // The transient records real-fluid extras for the coolant node.
    assert_eq!(
        res.nodes["c"]
            .phase
            .as_ref()
            .unwrap()
            .last()
            .unwrap()
            .as_deref(),
        Some("liquid")
    );
}
