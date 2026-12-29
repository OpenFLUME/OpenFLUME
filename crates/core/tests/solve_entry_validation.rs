//! The library solve entry points (`solve_steady`, `solve_transient`) refuse
//! a model that `validate_network` rejects, with a typed
//! [`SolverError::InvalidModel`], instead of converging on it.
//!
//! The reacting-junction case is GitHub issue #85: a `ceaTable` junction with
//! `settings.kineticEnergy` off has no coupled-enthalpy energy row for the CEA
//! closure to replace, so the chamber enthalpy is never set by the table and
//! the chamber settles at a mixing temperature of the cryogenic and ambient
//! inlets (80.68 K, P = 300 125 Pa, ṁ = 1.383 kg/s before the fix).

use openflume_core::config::decode_network_config;
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::{SolverError, SteadyOptions, solve_steady};
use openflume_core::transient::{TransientOptions, solve_transient};
use openflume_core::validate::{ValidationIssue, validate_network, validate_network_issues};
use serde_json::{Value, json};

/// The issue #85 model: the LOX/RP-1 fluids and junction of
/// `examples/lox-rp-1-thruster-combustor.fn` (LOX tank 1.3 MPa / 90 K, RP-1
/// tank 1.3 MPa / 300 K, injector orifices 3.21774e-5 and 1.46885e-5 m² at
/// Cd 0.65), with one orifice of A = π·0.02² m², Cd = 1 from the chamber to
/// 101 325 Pa.
fn issue_85_model(kinetic_energy: bool) -> Value {
    let gas = json!({ "model": "idealGas", "params": { "R": 363.633, "gamma": 1.126691, "mu": 0.00010611, "cp": 3235.32 } });
    json!({
        "meta": { "name": "issue 85", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 800,
                      "relaxation": 0.6, "momentumFlux": true, "kineticEnergy": kinetic_energy },
        "fluid": { "model": "idealGas", "params": { "R": 361.49837, "gamma": 1.2, "mu": 0.00008, "cp": 2168.9902 } },
        "fluids": {
            "gas": gas,
            "lox": { "model": "incompressible", "params": { "rho": 1141, "mu": 0.000195, "cp": 1700 } },
            "rp1": { "model": "incompressible", "params": { "rho": 810, "mu": 0.0017, "cp": 2000 } },
        },
        "junctions": [{
            "id": "mainCombustor", "node": "chamber",
            "inlets": [{ "branch": "loxInjector", "role": "oxidizer" }, { "branch": "fuelInjector", "role": "fuel" }],
            "model": { "type": "ceaTable", "propellants": "lox-rp1", "efficiency": 0.9409 },
            "productFluid": "gas",
        }],
        "nodes": [
            { "id": "loxTank", "type": "boundary", "x": 0, "y": 0, "pressure": 1.3e6, "temperature": 90, "fluid": "lox" },
            { "id": "fuelTank", "type": "boundary", "x": 0, "y": 100, "pressure": 1.3e6, "temperature": 300, "fluid": "rp1" },
            { "id": "chamber", "type": "internal", "x": 100, "y": 50, "pressure": 993567, "temperature": 3192.19, "fluid": "gas" },
            { "id": "exhaust", "type": "boundary", "x": 200, "y": 50, "pressure": 101325, "temperature": 2283.56, "fluid": "gas" },
        ],
        "branches": [
            { "id": "loxInjector", "from": "loxTank", "to": "chamber", "component": { "type": "orifice", "area": 3.21774e-5, "cd": 0.65 } },
            { "id": "fuelInjector", "from": "fuelTank", "to": "chamber", "component": { "type": "orifice", "area": 1.46885e-5, "cd": 0.65 } },
            { "id": "throat", "from": "chamber", "to": "exhaust",
              "component": { "type": "orifice", "area": std::f64::consts::PI * 0.02 * 0.02, "cd": 1.0 } },
        ],
    })
}

fn decode(v: &Value) -> NetworkConfig {
    decode_network_config(v).unwrap_or_else(|e| panic!("fixture decodes: {e}"))
}

const JUNCTION_ISSUE: &str = "Junctions require settings.kineticEnergy";

fn assert_refused_for_kinetic_energy(err: &SolverError) {
    let SolverError::InvalidModel { issues } = err else {
        panic!("expected InvalidModel, got {err}");
    };
    assert!(
        issues
            .iter()
            .any(|i| i.to_string().contains(JUNCTION_ISSUE)),
        "{err}"
    );
    assert!(err.to_string().contains(JUNCTION_ISSUE), "{err}");
}

#[test]
fn a_reacting_junction_without_kinetic_energy_is_refused_by_solve_steady() {
    let cfg = decode(&issue_85_model(false));
    let issues = validate_network(&cfg);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains(JUNCTION_ISSUE), "{issues:?}");
    // Before the fix: converged, T_ch = 80.68 K, P_ch = 300 125 Pa,
    // ṁ = 1.383 kg/s.
    let err = solve_steady(&cfg, SteadyOptions::default()).unwrap_err();
    assert_refused_for_kinetic_energy(&err);
}

#[test]
fn a_reacting_junction_without_kinetic_energy_is_refused_by_solve_transient() {
    let mut v = issue_85_model(false);
    v["settings"]["mode"] = json!("transient");
    v["settings"]["dt"] = json!(0.005);
    v["settings"]["endTime"] = json!(0.01);
    v["nodes"][2]["volume"] = json!(1e-4);
    let cfg = decode(&v);
    let err = solve_transient(&cfg, TransientOptions::default()).unwrap_err();
    assert_refused_for_kinetic_energy(&err);
}

/// With kinetic energy on, the same model is valid and solves as before:
/// T_ch = 3195.2 K, P_ch = 1 009 048 Pa, ṁ = 0.746 kg/s (issue #85, solved by
/// the 0.5.1 solver).  The issue quotes the result to the digits shown, so
/// the tolerance is half a unit in the last quoted digit.  Steady continuity
/// at the chamber, ṁ_ox + ṁ_fuel = ṁ_throat, holds to 1e-6 relative (the
/// Newton tolerance is 1e-8 on scaled residuals).
#[test]
fn the_same_junction_with_kinetic_energy_solves_and_conserves_mass() {
    let cfg = decode(&issue_85_model(true));
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let r = solve_steady(&cfg, SteadyOptions::default()).expect("valid model solves");
    assert!(r.converged);
    let t = r.nodes["chamber"].temperature;
    let p = r.nodes["chamber"].pressure;
    let m_ox = r.branches["loxInjector"].mdot;
    let m_fuel = r.branches["fuelInjector"].mdot;
    let m_out = r.branches["throat"].mdot;
    assert!((t - 3195.2).abs() <= 0.05, "T_ch = {t} K");
    assert!((p - 1_009_048.0).abs() <= 0.5, "P_ch = {p} Pa");
    assert!((m_out - 0.746).abs() <= 0.0005, "mdot = {m_out} kg/s");
    let imbalance = (m_ox + m_fuel - m_out).abs() / m_out;
    assert!(imbalance <= 1e-6, "continuity defect {imbalance:e}");
}

/// The refusal carries the typed issues `validate_network_issues` reports,
/// in the same order.
#[test]
fn the_refusal_carries_the_validator_issues() {
    let mut v = issue_85_model(false);
    v["branches"][2]["component"]["area"] = json!(0.0);
    let cfg = decode(&v);
    let expected: Vec<ValidationIssue> = validate_network_issues(&cfg);
    assert_eq!(expected.len(), 2, "{expected:?}");
    let err = solve_steady(&cfg, SteadyOptions::default()).unwrap_err();
    let SolverError::InvalidModel { issues } = &err else {
        panic!("expected InvalidModel, got {err}");
    };
    assert_eq!(issues, &expected);
}
