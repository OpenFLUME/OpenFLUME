//! CI gates for the Anzelius–Schumann verification of transient conjugate
//! wall–fluid heat transfer (port of `schumannConjugate.test.ts`; case 6 of
//! `docs/validation/thermal-network-report.md`).
//!
//! The network (`schumann_conjugate`) is the 26 in × 3/16 in ID × 1/2 in OD
//! aluminium tube of Cross et al. (2002) with constant film coefficient,
//! incompressible constant-property fluid, constant mass flow and no axial
//! wall conduction.  The closed form (`schumann`) is `θ_w = J(τ, ζ)`.  The
//! error metric is the largest wall-temperature deviation over the stations
//! z = 4.55, 31.9, 59.23 cm and t ≤ 150 s, divided by `T_w0 − T_f0`.
//!
//! Measured values (N = 20, Δt = 0.25 s) and gates (1.5 × measured):
//!
//! ```text
//!            measured     gate
//!   b = 0.94  7.11e-3    1.07e-2
//!   b = 4     2.12e-2    3.20e-2
//! ```
//!
//! The scheme is first order (implicit upwind in space, backward Euler in
//! time), so the gate on the refinement study is the observed order.  Refining
//! N = 10/20/40 together with Δt = 1/0.5/0.25 s gave errors 1.72e-2, 8.74e-3,
//! 4.41e-3 (b = 0.94, orders 0.98, 0.99) and 4.35e-2, 2.26e-2, 1.16e-2
//! (b = 4, orders 0.94, 0.96).
//!
//! The solver cases are `#[ignore]`d until the transient solver is ported
//! (PORTING.md); the setup case and the builder golden run now.

mod support;

use openflume_core::validate::validate_network;
use openflume_validation::schumann_conjugate::*;
use serde_json::{Value, json};
use support::{assert_json_close, config_json, golden, solve_transient};

fn run(n: usize, dt: f64, b: f64) -> SchumannRun {
    run_schumann_case(&solve_transient, &SchumannSpec::new(n, dt, b)).unwrap()
}

#[test]
#[ignore = "pending: transient port (solver)"]
fn fast_configuration_n20_dt_0_25() {
    let runs = [("0.94", run(20, 0.25, 0.94)), ("4", run(20, 0.25, 4.0))];
    let r094 = &runs[0].1;
    let r4 = &runs[1].1;
    // b = 0.94 stays within the gate (measured 7.11e-3, gate 1.07e-2); the
    // error is real discretisation error, not a degenerate comparison.
    assert!(r094.max_error < 1.07e-2);
    assert!(r094.max_error > 1e-3);
    // b = 4 stays within the gate (measured 2.12e-2, gate 3.20e-2).
    assert!(r4.max_error < 3.2e-2);
    assert!(r4.max_error > 1e-3);
    // every station is within the gate, not just the worst one
    for (key, gate) in [("0.94", 1.07e-2), ("4", 3.2e-2)] {
        let r = &runs.iter().find(|(k, _)| *k == key).unwrap().1;
        assert_eq!(r.stations.len(), 3);
        for s in &r.stations {
            assert!(s.max_error < gate);
        }
    }
    for (_, r) in &runs {
        // converges with no stalled steps
        assert!(r.converged);
        assert_eq!(r.stalled_steps, 0);
        assert_eq!(r.times.len(), 601);
        // closes the global energy balance (wall + fluid storage = enthalpy
        // carried out); measured 1e-12 (backward Euler with implicit
        // conductors is conservative).
        assert!(r.energy_closure < 1e-8);
        // matches the closed form exactly at t = 0 and cools monotonically
        for s in &r.stations {
            assert_eq!(s.numeric[0], SCHUMANN_PROPERTIES.tw0);
            assert_eq!(s.analytic[0], SCHUMANN_PROPERTIES.tw0);
            for k in 1..s.numeric.len() {
                assert!(s.numeric[k] <= s.numeric[k - 1] + 1e-9);
            }
        }
    }
    // the stations are cooled in order of distance from the inlet
    let k = r094.times.iter().position(|t| *t == 30.0).unwrap();
    let temps: Vec<f64> = r094.stations.iter().map(|s| s.numeric[k]).collect();
    assert!(temps[0] < temps[1]);
    assert!(temps[1] < temps[2]);
}

#[test]
fn builds_a_valid_network_whose_derived_groups_reproduce_a_and_b() {
    for b in [0.94, 4.0] {
        let spec = SchumannSpec::new(10, 1.0, b);
        let cfg = build_schumann_network(&spec).unwrap();
        assert!(validate_network(&cfg).is_empty());
        let p = schumann_parameters(&spec);
        let SchumannGeometry { id, od, l } = SCHUMANN_GEOMETRY;
        let SchumannProperties {
            rho_w, c_w, c_f, ..
        } = SCHUMANN_PROPERTIES;
        let aw = (std::f64::consts::PI / 4.0) * (od * od - id * id);
        // Re-derive a and b from what the builder actually wrote into the network.
        let conductors = cfg.conductors.as_ref().unwrap();
        let conv0 = conductors.iter().find(|c| c.id == "conv5").unwrap();
        let h = match &conv0.spec {
            openflume_core::schema::ConductorType::Convection { h: Some(h), .. } => {
                h.value().unwrap()
            }
            other => panic!("not a convection conductor: {other:?}"),
        };
        let source = cfg.branches.iter().find(|br| br.id == "pipe0").unwrap();
        let mdot = match &source.component {
            openflume_core::schema::BranchComponent::FlowSource { mass_flow, .. } => {
                mass_flow.value().unwrap()
            }
            other => panic!("not a flow source: {other:?}"),
        };
        let hp = h * std::f64::consts::PI * id;
        assert!((hp / (rho_w * c_w * aw) - SCHUMANN_A).abs() < 5e-13);
        assert!((hp / (mdot * c_f) - b).abs() < 5e-13);
        // Total wall mass and fluid volume are those of the tube.
        let wall_mass: f64 = cfg
            .solid_nodes
            .as_ref()
            .unwrap()
            .iter()
            .map(|n| n.mass.as_ref().unwrap().value().unwrap())
            .sum();
        assert!((wall_mass - rho_w * aw * l).abs() < 5e-11);
        assert!((p.mdot - mdot).abs() < 5e-16);
        // The fluid transit time is short against the wall time constant
        // (plug-flow limit, 0.16 s and 0.68 s against 26 s).
        assert!(l / p.u < 0.05 / SCHUMANN_A);
    }
}

fn convergence_study(b: f64) -> Vec<(f64, f64)> {
    [(10, 1.0), (20, 0.5), (40, 0.25)]
        .into_iter()
        .map(|(n, dt)| {
            let r = run(n, dt, b);
            assert!(r.converged);
            assert_eq!(r.stalled_steps, 0);
            (1.0 / n as f64, r.max_error)
        })
        .collect()
}

#[test]
#[ignore = "pending: transient port (solver)"]
fn first_order_convergence_b_0_94() {
    check_order(&convergence_study(0.94));
}

#[test]
#[ignore = "pending: transient port (solver)"]
fn first_order_convergence_b_4() {
    check_order(&convergence_study(4.0));
}

/// Observed order is 1 (0.8 to 1.2) with N and dt refined together.
fn check_order(series: &[(f64, f64)]) {
    for i in 1..series.len() {
        assert!(series[i].1 < series[i - 1].1);
    }
    let orders = observed_orders(series);
    assert_eq!(orders.len(), 2);
    for p in orders {
        assert!(p > 0.8 && p < 1.2, "{p}");
    }
}

#[test]
fn observed_orders_recovers_the_exponent_of_a_power_law() {
    let series: Vec<(f64, f64)> = [0.1, 0.05, 0.025]
        .iter()
        .map(|h: &f64| (*h, 3.0 * h.powf(1.3)))
        .collect();
    for p in observed_orders(&series) {
        assert!((p - 1.3).abs() < 1e-12);
    }
}

// Issue #54: at N ≥ 60 and tolerance 1e-10 the raw inner-Newton residual sits
// on a floating-point floor of ~1.1e-10, just above tol, while the certifying
// scaled residual is ~1e-14.  The inner loop used to run to maxIterations on
// every outer iteration (500 Jacobians per step, 52 s for these 20 steps at
// N = 60) before the step certified anyway.  The round-off floor exit
// (INNER_FLOOR_STALL_ITERS in core/solver/step.ts) stops it after two
// non-improving iterations; the trajectory is bit-identical, because the
// iterate does not move while the loop grinds.
#[test]
#[ignore = "pending: transient port (solver)"]
fn inner_newton_stops_on_its_round_off_floor_at_n_60_and_80_issue_54() {
    for n in [60usize, 80] {
        let spec = SchumannSpec {
            t_end: Some(5.0),
            ..SchumannSpec::new(n, 0.25, 0.94)
        };
        let cfg = build_schumann_network(&spec).unwrap();
        assert_eq!(cfg.settings.tolerance, 1e-10);
        assert_eq!(cfg.settings.max_iterations, 100);
        let res = solve_transient(&cfg).unwrap();
        assert!(res.converged);
        let iters = res.step_newton_iterations.as_ref().unwrap();
        assert_eq!(iters.len(), 20);
        // Measured 43 over the 20 steps (5 on the first, 2 on each later one);
        // 10 000 before the fix.
        assert!(iters.iter().sum::<u32>() <= 100);
        assert!(*iters.iter().max().unwrap() < cfg.settings.max_iterations);
    }
}

// ---- cross-check against the TypeScript builder ---------------------------------

#[test]
fn builder_produces_the_typescript_network_config() {
    let g = golden("builder_configs.json");
    for case in g["schumann"].as_array().unwrap() {
        let s = &case["spec"];
        let spec = SchumannSpec {
            n: s["N"].as_u64().unwrap() as usize,
            dt: s["dt"].as_f64().unwrap(),
            b: s["b"].as_f64().unwrap(),
            a: s.get("a").and_then(Value::as_f64),
            t_end: s.get("tEnd").and_then(Value::as_f64),
            k_axial: s.get("kAxial").and_then(Value::as_f64),
        };
        let cfg = build_schumann_network(&spec).unwrap();
        assert_json_close(
            &config_json(&cfg),
            &case["config"],
            0.0,
            &format!("schumann {}", json!(s)),
        );
    }
}

#[test]
fn derived_parameters_match_the_typescript_values() {
    let g = golden("pure_cases.json");
    for case in g["schumannParameters"].as_array().unwrap() {
        let s = &case["spec"];
        let spec = SchumannSpec {
            a: s.get("a").and_then(Value::as_f64),
            ..SchumannSpec::new(
                s["N"].as_u64().unwrap() as usize,
                s["dt"].as_f64().unwrap(),
                s["b"].as_f64().unwrap(),
            )
        };
        let p = schumann_parameters(&spec);
        for (key, have) in [
            ("a", p.a),
            ("Af", p.af),
            ("Aw", p.aw),
            ("Pw", p.pw),
            ("hP", p.hp),
            ("h", p.h),
            ("mdot", p.mdot),
            ("u", p.u),
        ] {
            assert_eq!(have, case[key].as_f64().unwrap(), "{key}");
        }
    }
    let orders = observed_orders(&[(0.1, 1.72e-2), (0.05, 8.74e-3), (0.025, 4.41e-3)]);
    let want: Vec<f64> = g["observedOrders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for (h, w) in orders.iter().zip(want) {
        assert!((h - w).abs() <= 1e-13 * w.abs());
    }
}
