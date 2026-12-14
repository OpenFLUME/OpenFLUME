//! Port of `adaptiveDynamicState.test.ts`: adaptive step doubling controls
//! EVERY dynamic state — fluid-inertia mass flows and stateful components
//! (advanced along both candidates, rolled back on rejection).

mod support;

use openflume_core::components::{BranchComponent, DynamicCheckValve};
use openflume_core::solver::build_solver_context;
use openflume_core::transient::{
    advance_stateful_components, restore_stateful_components, snapshot_stateful_components,
    stateful_component_state,
};
use serde_json::{Value, json};
use support::solve::{cfg, last, transient_json};

fn inertia_ramp(abs_tol_mdot: Option<f64>) -> Value {
    let mut adaptive = json!({ "dtMin": 1e-4, "dtMax": 0.05, "dtInitial": 0.01, "relTol": 1e-3 });
    if let Some(a) = abs_tol_mdot {
        adaptive["absTolMdot"] = json!(a);
    }
    json!({
        "settings": { "mode": "transient", "endTime": 0.5, "timeStepping": "adaptive", "adaptive": adaptive,
            "tolerance": 1e-8, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "tank", "type": "boundary", "pressure": 3e5, "temperature": 300 },
            { "id": "mid", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "valve", "from": "tank", "to": "mid", "initialMdot": 0, "component": { "type": "valve",
                "area": 5e-4, "cd": 0.6, "position": 0, "positionSchedule": [[0, 0], [0.1, 0], [0.2, 1]] } },
            { "id": "line", "from": "mid", "to": "out", "initialMdot": 0, "component": { "type": "pipe",
                "length": 20, "diameter": 0.026, "roughness": 1.5e-6, "inertia": true } }
        ]
    })
}

#[test]
fn tightening_abs_tol_mdot_takes_more_smaller_steps_and_tracks_a_fine_fixed_reference() {
    let loose = transient_json(inertia_ramp(Some(1e3)));
    let tight = transient_json(inertia_ramp(Some(1e-6)));
    assert!(loose.converged && tight.converged);
    assert!(tight.stats.as_ref().unwrap().steps > loose.stats.as_ref().unwrap().steps);
    let mut r = inertia_ramp(None);
    r["settings"]["timeStepping"] = json!("fixed");
    r["settings"]["dt"] = json!(1e-4);
    r["settings"].as_object_mut().unwrap().remove("adaptive");
    let reference = transient_json(r);
    let end = |x: &openflume_core::schema::TransientResult| last(&x.branches["line"].mdot);
    assert!((end(&tight) - end(&reference)).abs() <= (end(&loose) - end(&reference)).abs());
}

#[test]
fn does_not_attempt_a_1e16_s_step_when_accumulated_t_lands_ulps_short_of_end_time() {
    let res = transient_json(inertia_ramp(Some(1e3)));
    assert!(res.converged);
    assert_close!(last(&res.times), 0.5, 10);
    assert_eq!(
        res.stats.as_ref().unwrap().steps as usize,
        res.times.len() - 1
    );
}

fn valve() -> DynamicCheckValve {
    DynamicCheckValve::new(0.001, 0.6, 0.05, 5000.0, 50.0, 5.0, 0.005, None, 0.0)
}

#[test]
fn snapshot_restore_round_trips_the_poppet_state_and_dynamic_state_exposes_the_opening() {
    let mut v = valve();
    let snap = v.snapshot_state().unwrap();
    v.advance_state(0.01, 0.0, 3e5, 1e5);
    assert!(v.position() > 0.0);
    assert_eq!(v.dynamic_state(), vec![v.position()]);
    v.restore_state(snap.as_ref());
    assert_eq!(v.position(), 0.0);
    assert_eq!(v.v, 0.0);
}

#[test]
fn the_transient_helpers_snapshot_advance_and_roll_back_every_stateful_branch() {
    let c = cfg(json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 1, "tolerance": 1e-6, "maxIterations": 50 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 3e5, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300 },
            { "id": "C", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [
            { "id": "dcv", "from": "A", "to": "B", "component": { "type": "dynamicCheckValve", "area": 0.001, "cd": 0.6,
                "mass": 0.05, "springRate": 5000, "preload": 50, "damping": 5, "stroke": 0.005, "initialPosition": 0 } },
            { "id": "p", "from": "B", "to": "C", "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 0 } }
        ]
    }));
    let mut ctx = build_solver_context(&c).unwrap();
    let mut state = openflume_core::solver::create_initial_state(&ctx, &c).unwrap();
    state.mdots = vec![0.0, 0.0];
    let before = snapshot_stateful_components(&ctx);
    advance_stateful_components(&mut ctx, &state, 0.01, f64::NAN);
    let pos = stateful_component_state(&ctx);
    assert_eq!(pos.len(), 1);
    assert!(pos[0] > 0.0);
    restore_stateful_components(&mut ctx, &before);
    assert_eq!(stateful_component_state(&ctx), vec![0.0]);
}

#[test]
fn adaptive_stepping_resolves_a_check_valves_opening_and_agrees_with_fixed_dt() {
    let base = json!({
        "settings": { "mode": "transient", "endTime": 0.05, "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 135000, "temperature": 300 }
        ],
        "branches": [{ "id": "dcv", "from": "A", "to": "B", "component": { "type": "dynamicCheckValve", "area": 0.001,
            "cd": 0.6, "mass": 0.05, "springRate": 5000, "preload": 50, "damping": 5, "stroke": 0.005, "initialPosition": 0 } }]
    });
    let mut f = base.clone();
    f["settings"]["dt"] = json!(0.0001);
    let fixed = transient_json(f);
    let mut a = base;
    a["settings"]["timeStepping"] = json!("adaptive");
    a["settings"]["adaptive"] =
        json!({ "dtMin": 1e-5, "dtMax": 5e-3, "dtInitial": 1e-3, "relTol": 1e-3 });
    let adaptive = transient_json(a);
    assert!(adaptive.converged);
    let m_end = last(&adaptive.branches["dcv"].mdot);
    assert!(m_end > 0.0);
    let mf = last(&fixed.branches["dcv"].mdot);
    assert!((m_end - mf).abs() / mf.abs() < 0.05);
    assert_eq!(
        adaptive.stats.as_ref().unwrap().steps as usize,
        adaptive.times.len() - 1
    );
}
