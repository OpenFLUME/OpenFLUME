//! Port of `admissibility.test.ts`: the transonic second-law audit on
//! hand-crafted converged states (pure root inspection).

use openflume_core::math::DetMath;

mod support;

use openflume_core::solver::admissibility::{
    ViolationKind, audit_second_law, reseed_inadmissible, violation_score,
};
use openflume_core::solver::{StepState, build_solver_context};
use serde_json::{Value, json};
use support::solve::cfg;

const R_AIR: f64 = 287.0;
const GAMMA: f64 = 1.4;
const CP: f64 = (GAMMA * R_AIR) / (GAMMA - 1.0);

/// A → M → B chain of areal resistances; M is the only internal node, so only
/// branch b1 (downwind M) is auditable.
fn config(branches: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100,
            "momentumFlux": true, "momentumFluxScheme": "central" },
        "fluid": { "model": "idealGas" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 2e5, "temperature": 300 },
            { "id": "M", "type": "internal" },
            { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": branches
    })
}

fn resistances() -> Value {
    json!([
        { "id": "b1", "from": "A", "to": "M", "component": { "type": "customResistance", "k": 5, "area": 1e-3 } },
        { "id": "b2", "from": "M", "to": "B", "component": { "type": "customResistance", "k": 5, "area": 1e-3 } }
    ])
}

/// Node order A, M, B.
fn make_state(p_m: f64, t_m: f64) -> StepState {
    let p = vec![2e5, p_m, 1e5];
    let t = vec![300.0, t_m, 300.0];
    StepState {
        node_rho: p.iter().zip(&t).map(|(p, t)| p / (R_AIR * t)).collect(),
        node_mu: vec![1.8e-5; 3],
        node_p: p,
        node_t: t,
        node_y: vec![None; 3],
        mdots: vec![0.1, 0.1],
        ..Default::default()
    }
}

#[test]
fn passes_a_friction_consistent_state_entropy_rises_downstream() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    assert!(
        audit_second_law(&ctx, &make_state(1.5e5, 300.0))
            .unwrap()
            .is_empty()
    );
    assert_eq!(violation_score(&[]), 0.0);
}

#[test]
fn flags_an_entropy_destroying_jump_onto_the_internal_node() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    let v = audit_second_law(&ctx, &make_state(2e5, 240.0)).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].branch_id, "b1");
    assert_eq!(v[0].donor, "A");
    assert_eq!(v[0].downwind, "M");
    assert_close!(v[0].delta_s, CP * (240.0_f64 / 300.0).dln(), 6);
    assert_eq!(v[0].allowance, 0.0);
    assert!(v[0].tolerance > 0.0);
    assert!(violation_score(&v) > 0.0);
}

#[test]
fn never_flags_a_branch_whose_downwind_node_is_a_boundary() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    let v = audit_second_law(&ctx, &make_state(1e5, 380.0)).unwrap();
    assert!(v.iter().all(|v| v.branch_id != "b2"));
}

#[test]
fn reverses_flow_donor_and_downwind_follow_the_mdot_sign() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    let mut state = make_state(2e5, 240.0);
    state.mdots = vec![-0.1, -0.1];
    let v = audit_second_law(&ctx, &state).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].branch_id, "b2");
    assert_eq!(v[0].donor, "B");
    assert_eq!(v[0].downwind, "M");
}

#[test]
fn reseed_inadmissible_pulls_the_downwind_node_onto_its_donor() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    let state = make_state(2e5, 240.0);
    let v = audit_second_law(&ctx, &state).unwrap();
    let seeded = reseed_inadmissible(&ctx, &state, &v);
    assert_eq!(seeded.node_p[1], state.node_p[0]);
    assert_eq!(seeded.node_t[1], state.node_t[0]);
    assert_eq!(seeded.node_rho[1], state.node_rho[0]);
    assert_eq!(seeded.node_p[2], 1e5);
    assert_eq!(seeded.mdots, state.mdots);
    assert_eq!(state.node_t[1], 240.0);
}

#[test]
fn flags_the_crossing_in_a_constant_area_chain_even_though_ds_is_positive() {
    let ctx = build_solver_context(&cfg(config(resistances()))).unwrap();
    let v = audit_second_law(&ctx, &make_state(2e4, 300.0)).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].kind, ViolationKind::SonicCrossing);
    assert!(v[0].delta_s > 0.0);
    assert!(v[0].mach_donor < 1.0);
    assert!(v[0].mach_downwind > 1.0);
    assert_close!(
        v[0].defect,
        R_AIR * (v[0].mach_downwind / v[0].mach_donor).dln(),
        9
    );
    assert_close!(violation_score(&v), v[0].defect, 9);
}

#[test]
fn allows_the_crossing_at_a_strict_area_minimum_a_throat() {
    let d1 = (4.0 * 2e-3 / std::f64::consts::PI).sqrt();
    let dt = (4.0 * 1e-3 / std::f64::consts::PI).sqrt();
    let ctx = build_solver_context(&cfg(config(json!([
        { "id": "b1", "from": "A", "to": "M", "component": { "type": "pipe", "length": 0.1, "diameter": d1, "diameterOut": dt, "roughness": 0 } },
        { "id": "b2", "from": "M", "to": "B", "component": { "type": "pipe", "length": 0.1, "diameter": dt, "diameterOut": d1, "roughness": 0 } }
    ]))))
    .unwrap();
    assert!(
        audit_second_law(&ctx, &make_state(2e4, 300.0))
            .unwrap()
            .is_empty()
    );
}
