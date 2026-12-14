//! Port of `momentumFlux.test.ts`: the convective-acceleration term
//! ΔP_accel = (ṁ/A)²·(1/ρ_downstream − 1/ρ_upstream) against the closed form
//! of one resistance between two fixed boundary states.

mod support;

use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady};

const R_AIR: f64 = 287.0;
const P_FROM: f64 = 2.0e5;
const T_FROM: f64 = 300.0;
const P_TO: f64 = 1.0e5;
const T_TO: f64 = 900.0;
const K: f64 = 5.0;
const AREA: f64 = 1e-3;

fn gas_network(momentum_flux: Option<bool>) -> Value {
    let mut settings = json!({ "mode": "steady", "tolerance": 1e-10, "maxIterations": 200 });
    if let Some(m) = momentum_flux {
        settings["momentumFlux"] = json!(m);
    }
    json!({
        "settings": settings,
        "fluid": { "model": "idealGas" },
        "nodes": [
            { "id": "cold", "type": "boundary", "pressure": P_FROM, "temperature": T_FROM },
            { "id": "hot", "type": "boundary", "pressure": P_TO, "temperature": T_TO }
        ],
        "branches": [{ "id": "r", "from": "cold", "to": "hot", "component": { "type": "customResistance", "k": K, "area": AREA } }]
    })
}

fn rho_from() -> f64 {
    P_FROM / (R_AIR * T_FROM)
}

fn rho_to() -> f64 {
    P_TO / (R_AIR * T_TO)
}

const DP: f64 = P_FROM - P_TO;

#[test]
fn reproduces_the_friction_only_flow_when_off_and_by_default() {
    let expected = AREA * ((2.0 * rho_from() * DP) / K).sqrt();
    for mf in [None, Some(false)] {
        let c = cfg(gas_network(mf));
        assert!(validate_network(&c).is_empty());
        let r = steady(&c);
        assert!(r.converged);
        assert_close!(r.branches["r"].mdot / expected, 1.0, 6);
    }
}

#[test]
fn adds_the_acceleration_term_to_the_branch_momentum_balance() {
    let coeff = K / (2.0 * rho_from()) + (1.0 / rho_to() - 1.0 / rho_from());
    let expected = AREA * (DP / coeff).sqrt();
    let c = cfg(gas_network(Some(true)));
    assert!(validate_network(&c).is_empty());
    let r = steady(&c);
    assert!(r.converged);
    assert_close!(r.branches["r"].mdot / expected, 1.0, 6);
    // The reported dP includes the acceleration term (telescopes to the node
    // pressures).
    assert_close!(r.branches["r"].d_p / DP, 1.0, 6);
}

#[test]
fn is_a_real_restriction_expanding_flow_passes_less_for_the_same_dp() {
    let off = steady(&cfg(gas_network(Some(false))));
    let on = steady(&cfg(gas_network(Some(true))));
    assert!(on.branches["r"].mdot < off.branches["r"].mdot);
}

#[test]
fn is_identically_zero_for_constant_density_flow() {
    let water = |mf: bool| {
        cfg(json!({
            "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 200, "momentumFlux": mf },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "a", "type": "boundary", "pressure": 3e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 320 }
            ],
            "branches": [{ "id": "r", "from": "a", "to": "b", "component": { "type": "customResistance", "k": K, "area": AREA } }]
        }))
    };
    assert_eq!(
        steady(&water(true)).branches["r"].mdot,
        steady(&water(false)).branches["r"].mdot
    );
}
