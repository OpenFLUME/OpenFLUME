//! Reporting-only derived properties as they reach the published result.

use openflume_core::math::DetMath;

mod support;

use openflume_core::fluids::{FluidModelExt, IdealGas};
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

fn gas_line() -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 4e5, "temperature": 320 },
            { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "p1", "from": "A", "to": "B", "component": { "type": "pipe", "length": 2, "diameter": 0.02, "roughness": 1e-5 } }]
    })
}

#[test]
fn branch_quantities_are_mutually_consistent_with_mass_flow_density_and_area() {
    let res = steady(&cfg(gas_line()));
    let b = &res.branches["p1"];
    let rho = res.nodes["A"].density;
    let area = std::f64::consts::PI * 0.01 * 0.01;
    assert_close!(b.velocity, b.mdot / (rho * area), 9);
    assert_close!(b.volumetric_flow.unwrap(), b.mdot / rho, 9);
    assert_close!(b.mass_flux.unwrap(), b.mdot / area, 6);
    assert_close!(
        b.dynamic_pressure.unwrap(),
        0.5 * rho * b.velocity.dpowi(2),
        6
    );
}

#[test]
fn branch_quantities_carry_the_sign_of_the_flow_except_for_the_magnitudes() {
    let mut c = gas_line();
    c["nodes"] = json!([
        { "id": "A", "type": "boundary", "pressure": 1e5, "temperature": 300 },
        { "id": "B", "type": "boundary", "pressure": 4e5, "temperature": 320 }
    ]);
    let res = steady(&cfg(c));
    let b = &res.branches["p1"];
    assert!(b.mdot < 0.0);
    assert!(b.velocity < 0.0);
    assert!(b.volumetric_flow.unwrap() < 0.0);
    assert!(b.mass_flux.unwrap() < 0.0);
    assert!(b.d_p < 0.0);
    assert!(b.dynamic_pressure.unwrap() > 0.0);
    assert!(b.reynolds > 0.0);
    assert!(b.mach.unwrap() > 0.0);
}

#[test]
fn reports_mach_against_the_upstream_sound_speed_for_a_gas() {
    let res = steady(&cfg(gas_line()));
    let a = IdealGas::air()
        .speed_of_sound(res.nodes["A"].pressure, res.nodes["A"].temperature)
        .unwrap();
    assert_close!(res.nodes["A"].properties.speed_of_sound.unwrap(), a, 6);
    assert_close!(
        res.branches["p1"].mach.unwrap(),
        res.branches["p1"].velocity.abs() / a,
        9
    );
}

#[test]
fn omits_mach_and_sound_speed_for_a_fluid_model_that_has_neither() {
    let mut c = gas_line();
    c["fluid"] = json!({ "model": "incompressible", "preset": "water" });
    let res = steady(&cfg(c));
    assert!(res.branches["p1"].mach.is_none());
    assert!(res.nodes["A"].properties.speed_of_sound.is_none());
    assert!(res.branches["p1"].velocity > 0.0);
    assert!(res.branches["p1"].mass_flux.is_some());
}

#[test]
fn omits_mass_flux_and_dynamic_pressure_for_a_component_with_no_flow_area() {
    let mut c = gas_line();
    // The TS case drops `area` from a `resistance`; the typed schema requires
    // it (as for every built-in), so an inline user component — which
    // declares no flow area — stands in.
    c["componentLibrary"] =
        json!({ "lin": { "format": "inline", "code": "return args.mdot * 1e6;" } });
    c["branches"] = json!([{ "id": "p1", "from": "A", "to": "B", "component": { "type": "userComponent", "component": "lin" } }]);
    let res = steady(&cfg(c));
    let b = &res.branches["p1"];
    assert!(b.mass_flux.is_none());
    assert!(b.dynamic_pressure.is_none());
    assert!(b.volumetric_flow.is_some());
}

#[test]
fn publishes_the_analytic_models_closures_and_omits_what_it_cannot_supply() {
    let res = steady(&cfg(gas_line()));
    let n = &res.nodes["A"];
    let air = IdealGas::air();
    assert_close!(
        n.properties.enthalpy.unwrap(),
        air.enthalpy(n.pressure, n.temperature).unwrap(),
        6
    );
    assert_close!(
        n.properties.internal_energy.unwrap(),
        air.internal_energy(n.pressure, n.temperature).unwrap(),
        6
    );
    assert_close!(n.properties.specific_heat.unwrap(), 1005.0, 6);
    assert_close!(n.properties.viscosity.unwrap(), 1.8e-5, 9);
    assert!(n.properties.entropy.is_none());
    assert!(n.properties.thermal_conductivity.is_none());
}

#[test]
fn conductor_heat_flux_is_the_heat_rate_divided_by_the_transfer_area() {
    let res = steady(&cfg(json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 2e5, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "p1", "from": "A", "to": "B", "component": { "type": "pipe", "length": 1, "diameter": 0.02, "roughness": 1e-5 } }],
        "solidNodes": [
            { "id": "w", "type": "solid", "temperature": 500 },
            { "id": "amb", "type": "ambient", "temperature": 300 }
        ],
        "conductors": [{ "id": "c1", "from": "w", "to": "amb", "type": { "kind": "conduction", "k": 15, "area": 0.25, "length": 0.01 } }]
    })));
    let c = &res.conductors.as_ref().unwrap()["c1"];
    assert_close!(c.heat_flux.unwrap(), c.heat_rate / 0.25, 9);
}

#[test]
fn records_every_steady_branch_node_quantity_as_an_aligned_transient_series() {
    let s = serde_json::to_value(steady(&cfg(gas_line()))).unwrap();
    let mut tc = gas_line();
    tc["settings"] = json!({ "mode": "transient", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9,
        "timeStepping": "fixed", "dt": 0.01, "endTime": 0.05 });
    let t = serde_json::to_value(transient(&cfg(tc))).unwrap();
    for (table, id) in [("branches", "p1"), ("nodes", "A")] {
        let tk = t[table][id].as_object().unwrap();
        for field in s[table][id].as_object().unwrap().keys() {
            assert!(tk.contains_key(field), "{table}.{field}");
        }
    }
    let n = t["times"].as_array().unwrap().len();
    for (table, id) in [("branches", "p1"), ("nodes", "A")] {
        for (field, series) in t[table][id].as_object().unwrap() {
            let Some(arr) = series.as_array() else {
                continue;
            };
            if field == "quality" && arr.is_empty() {
                continue;
            }
            assert_eq!(arr.len(), n, "{field}");
        }
    }
}
