//! Continuation (homotopy) solver.

mod support;

use std::cell::Cell;

use openflume_core::continuation::{
    ContinuationOptions, SolveResult, seed_config_from_result, solve_with_continuation,
};
use openflume_core::schema::{NetworkConfig, OptParamExt};
use openflume_core::solver::{SteadyOptions, solve_steady};
use serde_json::{Value, json};
use support::solve::{cfg, steady};

fn settings(max_iter: u32) -> Value {
    json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": max_iter, "relaxation": 0.9 })
}

fn pipe(id: &str, f: &str, t: &str, l: f64) -> Value {
    json!({ "id": id, "from": f, "to": t, "component": { "type": "pipe", "length": l, "diameter": 0.05, "roughness": 0 } })
}

fn node<'a>(c: &'a NetworkConfig, id: &str) -> &'a openflume_core::schema::FluidNode {
    c.nodes.iter().find(|n| n.id == id).unwrap()
}

#[test]
fn seeds_internal_node_p_t_from_a_steady_result() {
    let c = cfg(json!({
        "settings": settings(500),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 300000, "temperature": 300 },
            { "id": "mid", "type": "internal", "pressure": 200000, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": 100000, "temperature": 300 }
        ],
        "branches": [pipe("p1", "in", "mid", 2.0), pipe("p2", "mid", "out", 2.0)]
    }));
    let r = steady(&c);
    assert!(r.converged);
    let mid_p = r.nodes["mid"].pressure;
    let mid_t = r.nodes["mid"].temperature;
    let seeded = seed_config_from_result(&c, &SolveResult::Steady(Box::new(r)));
    assert_eq!(node(&seeded, "mid").pressure.resolved(), Some(mid_p));
    assert_eq!(node(&seeded, "mid").temperature.resolved(), Some(mid_t));
    assert_eq!(node(&seeded, "in").pressure.resolved(), Some(300000.0));
    assert_eq!(node(&seeded, "out").pressure.resolved(), Some(100000.0));
}

#[test]
fn seeds_two_phase_quality_from_a_steady_result_when_present() {
    let c = cfg(json!({
        "settings": settings(500),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "internal", "pressure": 150000, "temperature": 300, "quality": 0.5 }
        ],
        "branches": [pipe("p1", "A", "B", 1.0)]
    }));
    // The quality makes the model invalid, so the result to seed from comes
    // from the same network without it.
    let mut solvable = c.clone();
    solvable.nodes[1].quality = None;
    let r = steady(&solvable);
    // Incompressible results carry no quality: the seed removes it.
    let seeded = seed_config_from_result(&c, &SolveResult::Steady(Box::new(r)));
    assert_eq!(node(&seeded, "B").quality, None);
}

#[test]
fn seeds_solid_node_temperatures_from_a_steady_result() {
    let c = cfg(json!({
        "settings": settings(500),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": 100000, "temperature": 300 }
        ],
        "solidNodes": [{ "id": "wall", "type": "solid", "temperature": 350, "mass": 1, "cp": 500 }],
        "conductors": [{ "id": "c1", "from": "wall", "to": "in", "type": { "kind": "convection", "h": 100, "area": 0.1 } }],
        "branches": [pipe("p1", "in", "out", 1.0)]
    }));
    let r = steady(&c);
    assert!(r.converged);
    let wall = r.solid_nodes.as_ref().unwrap()["wall"].temperature;
    let seeded = seed_config_from_result(&c, &SolveResult::Steady(Box::new(r)));
    let s = seeded
        .solid_nodes
        .as_ref()
        .unwrap()
        .iter()
        .find(|s| s.id == "wall")
        .unwrap();
    assert_eq!(s.temperature.resolved(), wall);
}

fn build(p_out: f64, max_iter: u32) -> NetworkConfig {
    let mut c = cfg(json!({
        "meta": { "name": format!("pipe_{p_out}"), "version": 2 },
        "settings": settings(max_iter),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 300000, "temperature": 300 },
            { "id": "mid", "type": "internal", "pressure": 250000, "temperature": 300 },
            { "id": "out", "type": "boundary", "pressure": p_out, "temperature": 300 }
        ],
        "branches": [pipe("p1", "in", "mid", 2.0), pipe("p2", "mid", "out", 2.0)]
    }));
    c.meta.name = format!(
        "pipe_{}",
        openflume_core::js_compat::js_number_to_string(p_out)
    );
    c
}

#[test]
fn trivial_1_step_continuation_matches_direct_solve_steady() {
    let cont = solve_with_continuation(
        |p| build(p, 500),
        ContinuationOptions {
            param_start: 200000.0,
            param_target: 150000.0,
            initial_step: Some(50000.0),
            max_steps: Some(10),
            ..Default::default()
        },
    );
    assert!(cont.final_result.as_ref().unwrap().converged());
    assert_eq!(cont.history.len(), 2);
    assert_eq!(cont.history[0].param_value, 200000.0);
    assert!(cont.history[0].converged);
    assert_eq!(cont.history[1].param_value, 150000.0);
    assert!(cont.history[1].converged);
    let direct = steady(&build(150000.0, 500));
    assert!(direct.converged);
    let SolveResult::Steady(fin) = cont.final_result.unwrap() else {
        panic!("steady result expected");
    };
    assert_close!(fin.nodes["mid"].pressure, direct.nodes["mid"].pressure, 6);
}

#[test]
fn step_adaptation_shrinks_step_when_solver_fails_and_eventually_succeeds() {
    let last_converged = Cell::new(200000.0_f64);
    let solver = |c: &NetworkConfig| -> Result<SolveResult, String> {
        let p: f64 = c.meta.name.split('_').nth(1).unwrap().parse().unwrap();
        let distance = (p - last_converged.get()).abs();
        let max_iter = if distance < 5000.0 { 10 } else { 4 };
        let mut patched = c.clone();
        patched.settings.max_iterations = max_iter;
        let res = solve_steady(&patched, SteadyOptions::default()).map_err(|e| e.to_string())?;
        if res.converged {
            last_converged.set(p);
        }
        Ok(SolveResult::Steady(Box::new(res)))
    };
    let result = solve_with_continuation(
        |p| build(p, 10),
        ContinuationOptions {
            param_start: 200000.0,
            param_target: 100000.0,
            initial_step: Some(100000.0),
            min_step: Some(10.0),
            max_step: Some(100000.0),
            shrink_factor: Some(0.5),
            grow_factor: Some(1.5),
            max_steps: Some(200),
            solver: Some(Box::new(solver)),
            ..Default::default()
        },
    );
    assert!(result.final_result.as_ref().unwrap().converged());
    assert!((last_converged.get() - 100000.0).abs() < 10.0);
    assert!(result.history.iter().any(|h| !h.converged));
    let last = result.history.last().unwrap();
    assert!(last.converged);
    assert!((last.param_value - 100000.0).abs() < 10.0);
    let saw_shrink = (1..result.history.len()).any(|i| {
        !result.history[i].converged && result.history.get(i + 1).is_some_and(|h| h.converged)
    });
    assert!(saw_shrink);
}
