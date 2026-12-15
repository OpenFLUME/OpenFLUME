//! Port of the solver-level blocks of `solver.test.ts` (the "Fluid models"
//! block is the `fluid_models` module at the end, the `validateNetwork` block in
//! `validate_network.rs`).  Plus the cooperative-cancellation contract of the
//! Rust API.

use openflume_core::math::DetMath;

mod support;

use std::cell::Cell;
use std::f64::consts::{PI, SQRT_2};

use openflume_core::components::{BranchComponent, DropContext, Pipe};
use openflume_core::solver::{CancelToken, SteadyOptions, solve_steady};
use serde_json::{Value, json};
use support::solve::{cfg, steady_json};

fn make(nodes: Value, branches: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes,
        "branches": branches,
    })
}

fn bnd(id: &str, p: f64, t: f64) -> Value {
    json!({ "id": id, "type": "boundary", "pressure": p, "temperature": t })
}

fn int(id: &str, p: f64, t: f64) -> Value {
    json!({ "id": id, "type": "internal", "pressure": p, "temperature": t })
}

fn pipe(id: &str, from: &str, to: &str, l: f64, d: f64, eps: f64) -> Value {
    json!({ "id": id, "from": from, "to": to,
        "component": { "type": "pipe", "length": l, "diameter": d, "roughness": eps } })
}

#[test]
fn pipe_laminar_matches_hagen_poiseuille() {
    let (d, l, mu, rho) = (0.01, 10.0, 1e-3, 998.0);
    let a = (PI / 4.0) * d * d;
    let target = 0.007;
    let dp = (128.0 * mu * l * target) / (PI * rho * d.dpowi(4));
    let res = steady_json(make(
        json!([bnd("A", 200000.0, 300.0), bnd("B", 200000.0 - dp, 300.0)]),
        json!([pipe("p1", "A", "B", l, d, 0.0)]),
    ));
    assert!(res.converged);
    let mdot = res.branches["p1"].mdot;
    let v = mdot / (rho * a);
    let re = (rho * v.abs() * d) / mu;
    assert!(re < 2300.0);
    assert_close!(mdot.abs(), target, 2);
}

#[test]
fn pipe_turbulent_friction_matches_colebrook_within_2_percent() {
    let pipe = Pipe::new(1.0, 0.05, 1e-5);
    let (rho, mu, d) = (998.0, 1e-3, 0.05);
    let a = (PI / 4.0) * d * d;
    for re_target in [4000.0, 10000.0, 100000.0, 1e6] {
        let v = (re_target * mu) / (rho * d);
        let mdot = rho * a * v;
        let dp = pipe
            .pressure_drop(mdot, rho, mu, &DropContext::default())
            .unwrap();
        let f_calc = (dp * 2.0 * d) / (pipe.length * rho * v * v.abs());
        let rhs = pipe.roughness / (3.7 * d) + 5.74 / re_target.dpowf(0.9);
        let f_exact = 0.25 / rhs.dlog10().dpowi(2);
        assert!((f_calc - f_exact).abs() / f_exact < 0.02);
    }
}

#[test]
fn self_consistency_directly_inverted_darcy_weisbach() {
    let (d, l, rho, mu) = (0.05, 10.0, 998.0, 1e-3);
    let p = Pipe::new(l, d, 1e-5);
    let a = (PI / 4.0) * d * d;
    let mdot = rho * a * 2.0;
    let dp = p
        .pressure_drop(mdot, rho, mu, &DropContext::default())
        .unwrap();
    let res = steady_json(make(
        json!([bnd("A", 300000.0, 300.0), bnd("B", 300000.0 - dp, 300.0)]),
        json!([pipe("p1", "A", "B", l, d, 1e-5)]),
    ));
    assert!(res.converged);
    assert!((res.branches["p1"].mdot - mdot).abs() / mdot < 0.01);
}

#[test]
fn orifice_matches_analytical_mdot() {
    let (rho, a, cd, dp): (f64, f64, f64, f64) = (998.0, 0.001, 0.6, 10000.0);
    let expected = cd * a * (2.0 * rho * dp).sqrt();
    let res = steady_json(make(
        json!([bnd("A", 200000.0, 300.0), bnd("B", 200000.0 - dp, 300.0)]),
        json!([{ "id": "o1", "from": "A", "to": "B", "component": { "type": "orifice", "area": a, "cd": cd } }]),
    ));
    assert!(res.converged);
    assert!((res.branches["o1"].mdot - expected).abs() / expected < 0.01);
}

#[test]
fn series_pipes_intermediate_pressure_is_mean_for_identical_pipes() {
    let (d, l, dp) = (0.02, 5.0, 5000.0);
    let res = steady_json(make(
        json!([
            bnd("A", 200000.0, 300.0),
            int("M", 200000.0 - dp / 2.0, 300.0),
            bnd("B", 200000.0 - dp, 300.0)
        ]),
        json!([
            pipe("p1", "A", "M", l, d, 1e-5),
            pipe("p2", "M", "B", l, d, 1e-5)
        ]),
    ));
    assert!(res.converged);
    let mid = res.nodes["M"].pressure;
    assert!((mid - (200000.0 - dp / 2.0)).abs() / dp < 0.01);
    let single = steady_json(make(
        json!([bnd("A", 200000.0, 300.0), bnd("B", 200000.0 - dp, 300.0)]),
        json!([pipe("p1", "A", "B", l, d, 1e-5)]),
    ));
    assert!(single.converged);
    let expected = single.branches["p1"].mdot / SQRT_2;
    assert!((res.branches["p1"].mdot - expected).abs() / expected < 0.05);
}

#[test]
fn parallel_identical_branches_split_flow_equally() {
    let (d, l, dp) = (0.02, 5.0, 5000.0);
    let res = steady_json(make(
        json!([bnd("A", 200000.0, 300.0), bnd("B", 200000.0 - dp, 300.0)]),
        json!([
            pipe("p1", "A", "B", l, d, 1e-5),
            pipe("p2", "A", "B", l, d, 1e-5)
        ]),
    ));
    assert!(res.converged);
    let (m1, m2) = (res.branches["p1"].mdot, res.branches["p2"].mdot);
    assert!((m1 - m2).abs() / m1.abs() < 0.01);
    let single = steady_json(make(
        json!([bnd("A", 200000.0, 300.0), bnd("B", 200000.0 - dp, 300.0)]),
        json!([pipe("p1", "A", "B", l, d, 1e-5)]),
    ));
    assert!(single.converged);
    let s2 = single.branches["p1"].mdot * 2.0;
    assert!((m1 + m2 - s2).abs() / s2 < 0.02);
}

#[test]
fn t_junction_net_mass_imbalance_below_1e9_of_throughput() {
    let res = steady_json(make(
        json!([
            bnd("in", 300000.0, 300.0),
            int("j", 250000.0, 300.0),
            bnd("out1", 200000.0, 300.0),
            bnd("out2", 150000.0, 300.0)
        ]),
        json!([
            pipe("b1", "in", "j", 2.0, 0.03, 1e-5),
            pipe("b2", "j", "out1", 3.0, 0.02, 1e-5),
            pipe("b3", "j", "out2", 4.0, 0.015, 1e-5)
        ]),
    ));
    assert!(res.converged);
    let b = &res.branches;
    let imbalance = (b["b1"].mdot - b["b2"].mdot - b["b3"].mdot).abs();
    assert!(imbalance / b["b1"].mdot.abs() < 1e-9);
}

#[test]
fn energy_mixing_outlet_temperature_is_enthalpy_weighted_average() {
    let (t1, t2, p, a, cd) = (350.0, 300.0, 200000.0, 0.001, 0.6);
    let orif = |id: &str, f: &str, t: &str, area: f64| json!({ "id": id, "from": f, "to": t, "component": { "type": "orifice", "area": area, "cd": cd } });
    let res = steady_json(make(
        json!([
            bnd("in1", p + 10000.0, t1),
            bnd("in2", p + 10000.0, t2),
            int("mix", p, 320.0),
            bnd("out", p - 10000.0, 300.0)
        ]),
        json!([
            orif("b1", "in1", "mix", a),
            orif("b2", "in2", "mix", a),
            orif("b3", "mix", "out", a * 2.0)
        ]),
    ));
    assert!(res.converged);
    let (m1, m2) = (res.branches["b1"].mdot, res.branches["b2"].mdot);
    let expected = (m1 * t1 + m2 * t2) / (m1 + m2);
    assert!((res.nodes["mix"].temperature - expected).abs() / expected < 0.001);
}

#[test]
fn elevation_static_column_pressure_difference_is_rho_g_h() {
    let (g, rho, h, d) = (9.80665, 998.0, 10.0, 0.02);
    let dp = rho * g * h;
    let res = steady_json(make(
        json!([
            bnd("bot", 300000.0, 300.0),
            bnd("top", 300000.0 - dp, 300.0)
        ]),
        json!([{ "id": "p1", "from": "bot", "to": "top",
            "component": { "type": "pipe", "length": h, "diameter": d, "roughness": 0, "elevationChange": h } }]),
    ));
    assert!(res.converged);
    assert!(res.branches["p1"].mdot.abs() < 1e-4);
    assert!((res.branches["p1"].d_p - dp).abs() / dp < 0.005);
}

fn hooks_config() -> Value {
    make(
        json!([
            bnd("in", 300000.0, 300.0),
            { "id": "j", "type": "internal", "pressure": 250000, "temperature": 300, "heatInput": 50000 },
            bnd("out", 200000.0, 300.0)
        ]),
        json!([
            pipe("b1", "in", "j", 2.0, 0.03, 1e-5),
            pipe("b2", "j", "out", 3.0, 0.02, 1e-5)
        ]),
    )
}

#[test]
fn on_progress_called_with_monotonically_increasing_iteration() {
    let mut calls: Vec<(usize, f64)> = Vec::new();
    let res = {
        let opts = SteadyOptions {
            on_progress: Some(Box::new(|p| calls.push((p.iteration, p.residual)))),
            ..Default::default()
        };
        solve_steady(&cfg(hooks_config()), opts).unwrap()
    };
    assert!(!calls.is_empty());
    for w in calls.windows(2) {
        assert!(w[1].0 >= w[0].0);
    }
    assert!(res.converged);
}

#[test]
fn should_abort_returns_early_with_aborted_flag() {
    let calls = Cell::new(0);
    let opts = SteadyOptions {
        should_abort: Some(Box::new(|| {
            calls.set(calls.get() + 1);
            calls.get() == 2
        })),
        ..Default::default()
    };
    let res = solve_steady(&cfg(hooks_config()), opts).unwrap();
    assert_eq!(res.aborted, Some(true));
}

#[test]
fn a_cancelled_token_aborts_a_steady_solve() {
    let token = CancelToken::new();
    token.cancel();
    let opts = SteadyOptions {
        cancel: Some(token),
        ..Default::default()
    };
    let res = solve_steady(&cfg(hooks_config()), opts).unwrap();
    assert_eq!(res.aborted, Some(true));
    assert!(!res.converged);
}

// ── "Fluid models" block of solver.test.ts (toBeCloseTo(x, 6) ⇒ |Δ| < 5e-7) ──

mod fluid_models {
    use openflume_core::fluids::{
        FluidModelExt, IdealGas, IncompressibleLiquid, create_fluid_model,
    };
    use openflume_core::schema::{FluidModelKind, FluidPreset};

    fn close6(a: f64, e: f64) {
        assert!((a - e).abs() < 5e-7, "{a} vs {e}");
    }

    #[test]
    fn water_preset_matches_constants() {
        let water = IncompressibleLiquid::water();
        close6(water.density(1e5, 300.0).unwrap(), 998.0);
        close6(water.viscosity(1e5, 300.0).unwrap(), 1e-3);
        close6(water.cp(1e5, 300.0).unwrap(), 4182.0);
        close6(water.enthalpy(1e5, 300.0).unwrap(), 4182.0 * 300.0);
    }

    #[test]
    fn air_preset_matches_constants() {
        let air = IdealGas::air();
        close6(
            air.density(101325.0, 300.0).unwrap(),
            101325.0 / (287.0 * 300.0),
        );
        close6(air.viscosity(101325.0, 300.0).unwrap(), 1.8e-5);
        close6(air.cp(101325.0, 300.0).unwrap(), 1005.0);
        close6(air.enthalpy(101325.0, 300.0).unwrap(), 1005.0 * 300.0);
    }

    #[test]
    fn ideal_gas_law_spot_checks() {
        let gas = IdealGas::new(287.0, 1.4, 1.8e-5, 1005.0);
        close6(
            gas.density(200000.0, 400.0).unwrap(),
            200000.0 / (287.0 * 400.0),
        );
        close6(
            gas.density(50000.0, 250.0).unwrap(),
            50000.0 / (287.0 * 250.0),
        );
    }

    #[test]
    fn incompressible_params() {
        let oil = IncompressibleLiquid::new(850.0, 0.05, 2000.0);
        assert_eq!(oil.density(1e5, 350.0).unwrap(), 850.0);
        assert_eq!(oil.viscosity(1e5, 350.0).unwrap(), 0.05);
        assert_eq!(oil.cp(1e5, 350.0).unwrap(), 2000.0);
    }

    #[test]
    fn create_fluid_model_presets() {
        let w = create_fluid_model(
            FluidModelKind::Incompressible,
            Some(FluidPreset::Water),
            None,
        )
        .unwrap();
        assert_eq!(w.density(1e5, 300.0).unwrap(), 998.0);
        let a = create_fluid_model(FluidModelKind::IdealGas, Some(FluidPreset::Air), None).unwrap();
        close6(
            a.density(101325.0, 300.0).unwrap(),
            101325.0 / (287.0 * 300.0),
        );
    }
}
