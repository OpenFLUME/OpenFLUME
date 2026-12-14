//! Port of `src/ui/tests/integration.test.ts`: solver + shipped examples, as
//! the UI results panel consumes them.

mod support;

use openflume_core::validate::validate_network;
use serde_json::json;
use support::models::{example, json};
use support::solve::{cfg, steady, transient};

#[test]
fn three_pipe_junction_solves_steady_and_converges() {
    let config = example("three-pipe-junction");
    assert_eq!(validate_network(&config), Vec::<String>::new());

    let result = steady(&config);
    assert!(result.converged);
    assert!(result.iterations > 0);
    assert!(result.residual < config.settings.tolerance);

    // Positive flow from the high-pressure inlet to the lower-pressure outlets
    for b in ["b1", "b2", "b3"] {
        assert!(result.branches[b].mdot > 0.0, "{b}");
    }
    for n in ["in", "j", "out1", "out2"] {
        assert!(result.nodes.contains_key(n), "{n}");
    }
    let r = json(&result);
    for k in ["velocity", "dP", "reynolds"] {
        assert!(r["branches"]["b1"].get(k).is_some(), "{k}");
    }
}

#[test]
fn tank_blowdown_solves_transient_and_converges() {
    let config = example("tank-blowdown");
    assert_eq!(validate_network(&config), Vec::<String>::new());

    let result = transient(&config);
    assert!(result.converged);
    assert!(result.times.len() > 1);

    // Tank pressure monotonically decreases toward ambient
    let p = &result.nodes["tank"].pressure;
    for i in 1..p.len() {
        assert!(p[i] <= p[i - 1] + 1e-6, "step {i}"); // tiny numerical wiggle allowed
    }
    let last = *p.last().unwrap();
    assert!(last < p[0]);
    assert!(last >= 101325.0);

    // Positive discharge from tank to ambient, decreasing as it depressurizes
    let mdots = &result.branches["orifice"].mdot;
    assert!(mdots[0] > 0.0);
    assert!(*mdots.last().unwrap() < mdots[0]);
}

#[test]
fn catches_validation_errors_before_solving() {
    let bad = cfg(json!({
        "meta": { "name": "bad", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [{ "id": "A", "type": "boundary", "x": 0, "y": 0 }],
        "branches": [],
    }));
    let errs = validate_network(&bad);
    assert!(!errs.is_empty());
    assert!(errs.iter().any(|e| e.contains("pressure")), "{errs:?}");
}

#[test]
fn steady_result_shape_matches_ui_expectations() {
    let r = json(&steady(&example("three-pipe-junction")));
    for k in ["converged", "iterations", "residual", "nodes", "branches"] {
        assert!(r.get(k).is_some(), "{k}");
    }
    for k in ["pressure", "temperature", "density"] {
        assert!(r["nodes"]["in"].get(k).is_some(), "{k}");
    }
    for k in ["mdot", "velocity", "dP", "reynolds"] {
        assert!(r["branches"]["b1"].get(k).is_some(), "{k}");
    }
}

#[test]
fn transient_result_shape_matches_ui_expectations() {
    let r = json(&transient(&example("tank-blowdown")));
    for k in ["converged", "times", "nodes", "branches"] {
        assert!(r.get(k).is_some(), "{k}");
    }
    assert!(!r["times"].as_array().unwrap().is_empty());
    for k in ["pressure", "temperature", "density"] {
        assert!(r["nodes"]["tank"][k].is_array(), "{k}");
    }
    assert!(r["branches"]["orifice"]["mdot"].is_array());
}
