//! Port of `mixedEos.test.ts` — an idealGas hot duct thermally coupled through
//! a solid wall to a realFluid (CoolProp Water) coolant loop.  Every case is a
//! whole-network solve over a real fluid.
//!
//! Fluid-level behaviour it relies on (per-node property dispatch through the
//! `FluidModel` trait, capabilities declaring the energy unknown) is covered
//! in `fluid_capabilities.rs`.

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

#[test]
#[ignore = "pending: heos adapter + solver port"]
fn steady_segregated_solve_converges_with_per_node_property_dispatch() {
    unimplemented!("mixedEos › steady segregated");
}

#[test]
#[ignore = "pending: heos adapter + solver port"]
fn steady_coupled_h_system_kinetic_energy_carries_both_eos_classes() {
    unimplemented!("mixedEos › steady coupled h-system (KE)");
}

#[test]
#[ignore = "pending: heos adapter + transient port"]
fn transient_extended_system_marches_the_mixed_network_to_the_steady_state() {
    unimplemented!("mixedEos › transient");
}
