//! Port of `realFluidKineticEnergy.test.ts`: `settings.kineticEnergy` with the
//! `realFluid` model, unlocked by the coupled steady h-system.
//!
//! The physics bar: in an adiabatic accelerating duct the STAGNATION enthalpy
//! h₀ = h + v²/2 is transported unchanged while the static temperature falls,
//! measured with live nitrogen properties.  The velocity convention matches
//! the solver's energy rows: v = ṁ/(ρA) with the node's own state and the area
//! of the branch carrying the flux at that node's end.

mod support;

use openflume_core::fluids::{FluidModelExt, RealFluid};
use openflume_core::schema::{NetworkConfig, SteadyResult};
use serde_json::{Value, json};

const D1: f64 = 0.08;
const D2: f64 = 0.05;
const D3: f64 = 0.035;

fn area_of(d: f64) -> f64 {
    (std::f64::consts::PI * d * d) / 4.0
}

/// Converging three-segment nitrogen duct: 5 bar 300 K vapor accelerating
/// toward a 4 bar exit.  Exit Mach ≈ 0.5 — strongly compressible, safely
/// subsonic and far from the dome (Tsat(5 bar) ≈ 94 K).
fn converging_duct() -> Value {
    let pipe = |id: &str, from: &str, to: &str, d: f64| {
        json!({ "id": id, "from": from, "to": to, "initialMdot": 0.8,
        "component": { "type": "pipe", "length": 2, "diameter": d, "roughness": 1e-5 } })
    };
    json!({
        "meta": { "name": "n2 accelerating duct", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 300, "kineticEnergy": true, "momentumFlux": true },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 5e5, "temperature": 300 },
            { "id": "n1", "type": "internal", "x": 1, "y": 0, "pressure": 4.9e5, "temperature": 300 },
            { "id": "n2", "type": "internal", "x": 2, "y": 0, "pressure": 4.6e5, "temperature": 300 },
            { "id": "out", "type": "boundary", "x": 3, "y": 0, "pressure": 4.0e5, "temperature": 300 }
        ],
        "branches": [pipe("p1", "in", "n1", D1), pipe("p2", "n1", "n2", D2), pipe("p3", "n2", "out", D3)]
    })
}

fn decode(v: &Value) -> NetworkConfig {
    support::solve::cfg(v.clone())
}

fn steady_duct() -> SteadyResult {
    let res = support::solve::steady(&decode(&converging_duct()));
    assert!(res.converged);
    res
}

#[test]
fn validates_and_converges_through_the_coupled_h_system() {
    let config = decode(&converging_duct());
    assert_eq!(
        openflume_core::validate::validate_network(&config),
        Vec::<String>::new()
    );
    let res = support::solve::steady(&config);
    assert!(res.converged);
    assert!(res.branches["p2"].mdot > 0.3);
}

#[test]
fn transports_stagnation_enthalpy_and_cools_the_static_state() {
    let res = steady_duct();
    let rf = RealFluid::new("Nitrogen").unwrap();
    let mdot = res.branches["p2"].mdot;
    let h = |id: &str| {
        rf.enthalpy_pt(res.nodes[id].pressure, res.nodes[id].temperature)
            .unwrap()
    };
    // Stagnation enthalpy at each node, with the DOWNSTREAM branch's area
    // carrying the outflow flux (the energy rows' convention).
    let h0 = |id: &str, a_down: f64| {
        let v = mdot / (res.nodes[id].density * a_down);
        h(id) + 0.5 * v * v
    };
    let (i0, i1, i2) = (
        h0("in", area_of(D1)),
        h0("n1", area_of(D2)),
        h0("n2", area_of(D3)),
    );
    // The kinetic term at n2 is ~15 kJ/kg; conservation must hold to a small
    // fraction of that.
    assert!(i2 - h("n2") > 5e3);
    assert!((i1 - i0).abs() < 200.0);
    assert!((i2 - i1).abs() < 200.0);
    // Static temperature falls monotonically as the gas trades enthalpy for
    // kinetic energy (adiabatic, no heat input anywhere).
    let (t_in, t1, t2) = (
        res.nodes["in"].temperature,
        res.nodes["n1"].temperature,
        res.nodes["n2"].temperature,
    );
    assert!(t1 < t_in);
    assert!(t2 < t1);
    // ≥ 6 K of measurable static cooling (limited-upwind faces).
    assert!(t2 < 294.0, "{t2}");
}

#[test]
fn transient_extended_system_also_transports_stagnation_enthalpy() {
    // Same duct with storage volumes, marched to its steady state: the
    // extended [P, ṁ, h] rows carry the same h₀ flux under kineticEnergy.
    let mut v = converging_duct();
    v["settings"] = json!({ "mode": "transient", "tolerance": 1e-6, "maxIterations": 200, "kineticEnergy": true,
        "momentumFlux": true, "dt": 0.02, "endTime": 0.4, "relaxation": 0.5 });
    for n in v["nodes"].as_array_mut().unwrap() {
        if n["type"] == "internal" {
            n["volume"] = json!(2e-3);
        }
    }
    let config = decode(&v);
    assert_eq!(
        openflume_core::validate::validate_network(&config),
        Vec::<String>::new()
    );
    let res = support::solve::transient(&config);
    assert!(res.converged);
    let last = |xs: &[f64]| *xs.last().unwrap();
    let rf = RealFluid::new("Nitrogen").unwrap();
    let mdot = last(&res.branches["p2"].mdot);
    let state = |id: &str| {
        (
            last(&res.nodes[id].pressure),
            last(&res.nodes[id].temperature),
        )
    };
    let h0 = |id: &str, a_down: f64| {
        let (p, t) = state(id);
        let rho = rf.density(p, t).unwrap();
        let v = mdot / (rho * a_down);
        rf.enthalpy_pt(p, t).unwrap() + 0.5 * v * v
    };
    let (i1, i2) = (h0("n1", area_of(D2)), h0("n2", area_of(D3)));
    // Measured settled imbalance is < 1 J/kg; 200 J/kg leaves margin while
    // staying ≪ the ~11 kJ/kg kinetic term.
    assert!((i2 - i1).abs() < 200.0);
    assert!(state("n2").1 < state("n1").1);
}
