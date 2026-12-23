//! Turbomachines at a `realMixture` node read the node's current
//! composition.
//!
//! Each case feeds a machine from a small internal node that starts as
//! pure nitrogen and fills with a helium–nitrogen stream from a boundary.
//! The node holds 1e-6 m³, so the stream flushes it within a few steps:
//! after 30 backward-Euler steps of 10 ms its composition and the machine
//! downstream sit at the feed composition to far below the solve
//! tolerance.  The same network started at the feed composition is the
//! reference.  A machine that reads the composition the node started with
//! (its isentrope, its outlet state, its reported performance) differs from
//! the reference by the effect of 20 % helium by mass on the gas: c_p of
//! the mixture is 1.8 times nitrogen's at 300 K (5193 and 1040 J/(kg·K)).
//!
//! Tolerance: 1e-6 relative.  Both runs solve to `tol` = 1e-9 on the
//! scaled residual (`docs/solver-convergence.md` §3), and the composition
//! settles to 1e-9 of the feed (the species rows close at the solve
//! tolerance, not exactly).  1e-6 sits far above both and far below the
//! 1e-1 effect of a frozen composition.

mod support;

use openflume_core::schema::{NetworkConfig, TransientResult};
use openflume_core::solver::{
    ProbeOptions, SolveStepOptions, SolverContext, StepState, build_solver_context,
    create_initial_state, probe_jacobians, solve_state_step,
};
use serde_json::{Value, json};
use support::solve::{cfg, last, transient};

fn heos(name: &str) -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": name, "backend": "heos" } })
}

/// The feed's helium mass fraction.
const Y_FEED: f64 = 0.2;

fn compressor_map() -> Value {
    let speeds = [30000.0, 40000.0, 50000.0];
    let flow: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| [0.20, 0.26, 0.30, 0.31].map(|w| w * n / 50000.0).to_vec())
        .collect();
    let pr: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| {
            let k = (n / 50000.0) * (n / 50000.0);
            [1.6, 1.4, 1.0, 0.5].map(|r| 1.0 + r * k).to_vec()
        })
        .collect();
    json!({
        "speeds": speeds, "betas": [0.0, 0.4, 0.8, 1.0], "flow": flow, "pressureRatio": pr,
        "efficiency": [[0.70, 0.78, 0.76, 0.68], [0.72, 0.80, 0.78, 0.70], [0.71, 0.79, 0.77, 0.69]],
        "source": "parametric test map"
    })
}

/// src (feed composition) → r0 → a → c (the machine) → m → r → out.  `a`
/// and `m` start at helium mass fraction `y0`.
fn network(machine: Value, p_src: f64, p_out: f64, t: f64, y0: f64) -> Value {
    let node = |id: &str, boundary: bool, p: f64, y: f64| {
        let mut n = json!({ "id": id, "type": if boundary { "boundary" } else { "internal" },
                            "pressure": p, "temperature": t, "fluid": "gas",
                            "massFractions": { "he": y, "n2": 1.0 - y } });
        if !boundary {
            n["volume"] = json!(1e-6);
        }
        n
    };
    let resistance = json!({ "type": "resistance", "k": 2.0, "area": 1e-5 });
    json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.3,
                      "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": heos("Nitrogen"),
        "fluids": {
            "he": heos("Helium"),
            "n2": heos("Nitrogen"),
            "gas": { "model": "realMixture", "params": { "components": ["he", "n2"] } }
        },
        "nodes": [
            node("src", true, p_src, Y_FEED),
            node("a", false, p_src, y0),
            node("m", false, 0.5 * (p_src + p_out), y0),
            node("out", true, p_out, Y_FEED),
        ],
        "branches": [
            { "id": "r0", "from": "src", "to": "a", "component": resistance },
            { "id": "c", "from": "a", "to": "m", "component": machine },
            { "id": "r", "from": "m", "to": "out", "component": resistance },
        ]
    })
}

fn solve(v: Value) -> TransientResult {
    let r = transient(&cfg(v));
    assert!(r.converged, "transient converges");
    r
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs()
}

/// The final helium mass fraction of node `id`.
fn y_he(r: &TransientResult, id: &str) -> f64 {
    last(&r.nodes[id].mass_fractions.as_ref().unwrap()["he"])
}

/// Compare the flushed run with the reference started at the feed
/// composition: flows, node states and the machine's reported performance.
fn assert_flushed_matches_reference(machine: Value, p_src: f64, p_out: f64, t: f64) {
    let flushed = solve(network(machine.clone(), p_src, p_out, t, 0.0));
    let reference = solve(network(machine, p_src, p_out, t, Y_FEED));
    for id in ["a", "m"] {
        let y = y_he(&flushed, id);
        assert!(rel(y, Y_FEED) < 1e-9, "{id} flushed: Y_He = {y}");
    }
    let mut checks: Vec<(String, f64, f64)> = Vec::new();
    for id in ["r0", "c", "r"] {
        checks.push((
            format!("{id} mdot"),
            last(&flushed.branches[id].mdot),
            last(&reference.branches[id].mdot),
        ));
    }
    for id in ["a", "m"] {
        let (f, r) = (&flushed.nodes[id], &reference.nodes[id]);
        checks.push((format!("{id} P"), last(&f.pressure), last(&r.pressure)));
        checks.push((
            format!("{id} T"),
            last(&f.temperature),
            last(&r.temperature),
        ));
    }
    if let (Some(f), Some(r)) = (
        flushed.branches["c"].flow.turbomachine.as_ref(),
        reference.branches["c"].flow.turbomachine.as_ref(),
    ) {
        checks.push(("power".into(), last(&f.power), last(&r.power)));
        checks.push(("torque".into(), last(&f.torque), last(&r.torque)));
        checks.push((
            "outlet T".into(),
            last(&f.outlet_temperature),
            last(&r.outlet_temperature),
        ));
        checks.push((
            "efficiency".into(),
            last(&f.efficiency),
            last(&r.efficiency),
        ));
        checks.push((
            "pressure ratio".into(),
            last(&f.pressure_ratio),
            last(&r.pressure_ratio),
        ));
        checks.push((
            "corrected flow".into(),
            last(&f.corrected_flow),
            last(&r.corrected_flow),
        ));
    }
    let bad: Vec<String> = checks
        .iter()
        .filter(|(_, f, r)| rel(*f, *r) > 1e-6)
        .map(|(k, f, r)| format!("{k}: {f} vs {r} (rel {:.2e})", rel(*f, *r)))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A turbine expanding the stream, from 1.0 to 0.9 MPa at 300 K.
#[test]
fn a_turbine_at_a_mixture_node_reads_its_current_composition() {
    assert_flushed_matches_reference(turbine(), 1.0e6, 0.9e6, 300.0);
}

/// A compressor on its map, from 1.0 MPa at 300 K to 0.9 MPa.
#[test]
fn a_compressor_at_a_mixture_node_reads_its_current_composition() {
    assert_flushed_matches_reference(compressor(), 1.0e6, 0.9e6, 300.0);
}

/// A pump lifting the stream back to its inlet pressure, 1.0 MPa at 300 K.
#[test]
fn a_pump_at_a_mixture_node_reads_its_current_composition() {
    let pump = json!({ "type": "pump",
        "curve": [[0.0, 1e5], [1e-3, 5e4], [2e-3, 0.0]], "efficiency": 0.7 });
    assert_flushed_matches_reference(pump, 1.0e6, 1.0e6, 300.0);
}

fn turbine() -> Value {
    let (p_src, p_out, t) = (1.0e6, 0.9e6, 300.0);
    let p_mid = 0.5 * (p_src + p_out);
    json!({ "type": "turbine", "speed": 30000, "flowModel": "ellipse",
        "designMassFlow": 0.01, "designInletPressure": p_src, "designInletTemperature": t,
        "designPressureRatio": p_src / p_mid, "efficiency": 0.8 })
}

fn compressor() -> Value {
    json!({ "type": "compressor", "speed": 40000, "map": compressor_map() })
}

/// The state after `steps` backward-Euler steps of 10 ms.
fn advance(config: &NetworkConfig, steps: usize) -> (SolverContext, StepState) {
    let dt = 0.01;
    let mut ctx = build_solver_context(config).unwrap();
    let mut state = create_initial_state(&ctx, config).unwrap();
    for k in 1..=steps {
        let prev = state.clone();
        let mut o = SolveStepOptions::new(config.settings.tolerance, 200, 1.0);
        o.dt = Some(dt);
        o.t = Some(dt * k as f64);
        o.prev_state = Some(&prev);
        let res = solve_state_step(&mut ctx, &mut state, &mut o).unwrap();
        assert!(res.converged(), "step {k} did not converge");
    }
    (ctx, state)
}

/// The hybrid Jacobian (analytic, with the machine's mixture entries
/// FD-patched over its nodes' columns, mass fractions included) against
/// the pure finite-difference one, one step into the flush, while the
/// inlet's composition moves.  Per entry
/// tol = max(1e-9·rowScale, REL·max(|hybrid|, |fd|)) with REL = 1e-4, the
/// bar of `real_mixture_network.rs` for a smooth gas-mixture state (its
/// forward differences truncate at ≤ 7e-6 relative).  A ṁ column takes
/// REL = max(1e-4, δ/|ṁ|): its finite-difference step is δ = 1e-6 kg/s at
/// these flows, and a row quadratic in ṁ (the resistances) has the
/// forward-difference slope error δ/(2|ṁ|), 1.1e-4 at the turbine's
/// 4.7e-3 kg/s (`docs/solver-convergence.md` §3.6).
#[test]
fn the_machine_jacobian_at_a_mixture_node_matches_finite_differences() {
    for (label, machine) in [("turbine", turbine()), ("compressor", compressor())] {
        let config = cfg(network(machine, 1.0e6, 0.9e6, 300.0, 0.0));
        let (ctx, state) = advance(&config, 1);
        let y = ctx.mixture_y(&state, 1).unwrap()[0];
        assert!(
            y > 0.0 && y < Y_FEED,
            "{label}: inlet mid-flush, Y_He = {y}"
        );
        let prev = state.clone();
        let p = probe_jacobians(
            &ctx,
            &state,
            ProbeOptions {
                dt: Some(0.01),
                t: Some(0.01),
                prev_state: Some(&prev),
            },
            None,
        )
        .unwrap();
        let n = p.x.len();
        let mdot_cols = ctx.n_int..ctx.n_int + ctx.n_branch;
        for i in 0..n {
            let row_scale = (0..n)
                .map(|k| p.hybrid[i][k].abs().max(p.fd[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let (a, b) = (p.hybrid[i][k], p.fd[i][k]);
                let rel = if mdot_cols.contains(&k) {
                    (1e-6 / p.x[k].abs()).max(1e-4)
                } else {
                    1e-4
                };
                let tol = (1e-9 * row_scale).max(rel * a.abs().max(b.abs()));
                assert!(
                    (a - b).abs() <= tol,
                    "{label} J[{i}][{k}]: hybrid {a:e} vs fd {b:e} (tol {tol:e})"
                );
            }
        }
    }
}
