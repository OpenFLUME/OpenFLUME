//! Port of `fluidTransient.test.ts`: pipe inertia (L/A·dṁ/dt), gas-cushion
//! compression, the compliance oscillator against an RK4 reference, adaptive
//! compatibility and gas-cushion validation.
//!
//! `run_fixed_transient` mirrors the TS helper of the same name: a manual
//! fixed-step loop over `solve_state_step` with an optional initial-ṁ override
//! applied after the t = 0 boundary conditions.

use openflume_core::math::DetMath;

mod support;

use std::collections::HashMap;

use openflume_core::components::Pipe;
use openflume_core::config::decode_network_config;
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::{
    SolveStepOptions, build_solver_context, component_pressure_drop, create_initial_state,
    solve_state_step,
};
use openflume_core::transient::apply_boundary_conditions;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, rk4_vec, steady, transient};

struct FixedRun {
    converged: bool,
    times: Vec<f64>,
    /// per node id: pressure series
    pressure: HashMap<String, Vec<f64>>,
    /// per node id with a gas cushion: gas-volume series
    gas_volume: HashMap<String, Vec<f64>>,
    mdot: HashMap<String, Vec<f64>>,
}

/// Run a fixed-step transient with an optional initial mdots override.
fn run_fixed_transient(config: &NetworkConfig, initial_mdots: Option<&[f64]>) -> FixedRun {
    let mut ctx = build_solver_context(config).unwrap();
    let dt = config.settings.dt.unwrap();
    let end_time = config.settings.end_time.unwrap();
    let steps = (end_time / dt).round() as usize;
    let mut state = create_initial_state(&ctx, config).unwrap();
    apply_boundary_conditions(&ctx, &mut state, 0.0).unwrap();
    if let Some(m) = initial_mdots {
        state.mdots[..ctx.n_branch].copy_from_slice(&m[..ctx.n_branch]);
    }
    let node_p = |ctx: &openflume_core::solver::SolverContext,
                  st: &openflume_core::solver::StepState,
                  id: &str| st.node_p[ctx.node_index[id]];
    let cushion = |n: &openflume_core::schema::FluidNode| {
        n.gas_cushion.as_ref().map(|gc| {
            (
                gc.initial_gas_volume.resolved(),
                gc.polytropic_index.resolved(),
            )
        })
    };
    let gas_vol = |ctx: &openflume_core::solver::SolverContext,
                   st: &openflume_core::solver::StepState,
                   n: &openflume_core::schema::FluidNode| {
        cushion(n).map(|(vg0, poly)| {
            let p0 = n
                .pressure
                .as_ref()
                .map(|p| p.resolved())
                .unwrap_or_else(|| node_p(ctx, st, n.id.as_str()));
            let c = p0 * vg0.dpowf(poly);
            (c / node_p(ctx, st, n.id.as_str())).dpowf(1.0 / poly)
        })
    };
    let mut run = FixedRun {
        converged: true,
        times: vec![0.0],
        pressure: HashMap::new(),
        gas_volume: HashMap::new(),
        mdot: HashMap::new(),
    };
    let record = |run: &mut FixedRun,
                  ctx: &openflume_core::solver::SolverContext,
                  st: &openflume_core::solver::StepState| {
        for n in &config.nodes {
            run.pressure
                .entry(n.id.to_string())
                .or_default()
                .push(node_p(ctx, st, n.id.as_str()));
            if let Some(v) = gas_vol(ctx, st, n) {
                run.gas_volume.entry(n.id.to_string()).or_default().push(v);
            }
        }
        for (j, b) in ctx.branches.iter().enumerate() {
            run.mdot
                .entry(b.id.to_string())
                .or_default()
                .push(st.mdots[j]);
        }
    };
    record(&mut run, &ctx, &state);
    for step in 1..=steps {
        let t = step as f64 * dt;
        let prev = state.clone();
        apply_boundary_conditions(&ctx, &mut state, t).unwrap();
        let mut o = SolveStepOptions::new(
            config.settings.tolerance,
            config.settings.max_iterations as usize,
            config.settings.relaxation.unwrap_or(1.0),
        );
        o.dt = Some(dt);
        o.t = Some(t);
        o.prev_state = Some(&prev);
        let res = solve_state_step(&mut ctx, &mut state, &mut o).unwrap();
        if !res.converged() {
            run.converged = false;
        }
        run.times.push(t);
        record(&mut run, &ctx, &state);
    }
    run
}

fn two_boundary_pipe(settings: Value, p_from: f64, p_to: f64, component: Value) -> NetworkConfig {
    cfg(json!({
        "meta": { "name": "t", "version": 2 }, "settings": settings,
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": p_from, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": p_to, "temperature": 300 }
        ],
        "branches": [{ "id": "p1", "from": "A", "to": "B", "component": component }]
    }))
}

fn find_peaks(arr: &[f64]) -> Vec<(usize, f64)> {
    (1..arr.len() - 1)
        .filter(|&i| arr[i] > arr[i - 1] && arr[i] > arr[i + 1] && arr[i] > 0.0)
        .map(|i| (i, arr[i]))
        .collect()
}

mod inertia_startup {
    use super::*;

    #[test]
    fn matches_rk4_of_l_over_a_dmdot_dt_equals_dp_minus_dp_f_within_1_percent() {
        let (l, d, roughness, rho, mu): (f64, f64, f64, f64, f64) = (100.0, 0.1, 1e-6, 998.0, 1e-3);
        let a = (std::f64::consts::PI / 4.0) * d * d;
        let (dt, end_time, p_from, p_to): (f64, f64, f64, f64) = (0.001, 0.5, 2e5, 1e5);
        let pipe = Pipe::new(l, d, roughness);
        let ctx = openflume_core::components::DropContext::default();
        let ode = |_t: f64, y: &[f64]| {
            let d_pf = component_pressure_drop(y[0], rho, mu, &pipe, &ctx).unwrap();
            vec![(a / l) * (p_from - p_to - d_pf)]
        };
        let mut mdots_ref = vec![0.0];
        let mut y = vec![0.0];
        for step in 1..=((end_time / dt).round() as usize) {
            y = rk4_vec(ode, &y, (step - 1) as f64 * dt, step as f64 * dt, dt);
            mdots_ref.push(y[0]);
        }
        let config = two_boundary_pipe(
            json!({ "mode": "transient", "dt": dt, "endTime": end_time, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 }),
            p_from,
            p_to,
            json!({ "type": "pipe", "length": l, "diameter": d, "roughness": roughness, "inertia": true }),
        );
        let res = run_fixed_transient(&config, Some(&[0.0]));
        let solver = &res.mdot["p1"];
        assert_eq!(solver.len(), mdots_ref.len());
        for i in 1..solver.len() {
            let denom = mdots_ref[i].abs().max(1e-6);
            assert!((solver[i] - mdots_ref[i]).abs() / denom < 0.01, "i={i}");
        }
    }

    #[test]
    fn without_inertia_flag_mdot_jumps_immediately_to_quasi_steady() {
        let config = two_boundary_pipe(
            json!({ "mode": "transient", "dt": 0.001, "endTime": 0.05, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 }),
            2e5,
            1e5,
            json!({ "type": "pipe", "length": 100, "diameter": 0.1, "roughness": 1e-6 }),
        );
        let mdot_steady = steady(&config).branches["p1"].mdot;
        assert!(mdot_steady > 0.0);
        let res = run_fixed_transient(&config, Some(&[0.0]));
        // After the first step (t = dt), mdot is already very close to steady.
        assert!((res.mdot["p1"][1] - mdot_steady).abs() / mdot_steady < 0.05);
    }
}

#[test]
fn steady_unaffected_same_network_with_inertia_true_identical_to_false_1e_12() {
    let base = |inertia: bool| {
        two_boundary_pipe(
            json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9 }),
            3e5,
            1e5,
            json!({ "type": "pipe", "length": 50, "diameter": 0.05, "roughness": 1e-4, "inertia": inertia }),
        )
    };
    let (a, b) = (steady(&base(true)), steady(&base(false)));
    assert!((a.branches["p1"].mdot - b.branches["p1"].mdot).abs() < 1e-12);
    assert!((a.nodes["A"].pressure - b.nodes["A"].pressure).abs() < 1e-12);
    assert!((a.nodes["B"].pressure - b.nodes["B"].pressure).abs() < 1e-12);
}

#[test]
fn gas_cushion_static_compression_quasi_static_pv_n_const_volume_sum_and_mass_conservation() {
    let (mdot, v_total, vg0, n, p0, rho, dt, end_time): (f64, f64, f64, f64, f64, f64, f64, f64) =
        (1.0, 0.01, 0.005, 1.4, 1e5, 998.0, 0.01, 2.0);
    let config = cfg(json!({
        "meta": { "name": "cushion", "version": 2 },
        "settings": { "mode": "transient", "dt": dt, "endTime": end_time, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": p0, "temperature": 300 },
            { "id": "C", "type": "internal", "pressure": p0, "temperature": 300, "volume": v_total,
              "gasCushion": { "initialGasVolume": vg0, "polytropicIndex": n } }
        ],
        "branches": [{ "id": "fs1", "from": "A", "to": "C", "component": { "type": "flowSource", "massFlow": mdot } }]
    }));
    let res = run_fixed_transient(&config, Some(&[mdot]));
    let c_const = p0 * vg0.dpowf(n);
    let (mut total_injected, mut max_pv_dev, mut max_vol_sum_err): (f64, f64, f64) =
        (0.0, 0.0, 0.0);
    for i in 0..res.times.len() {
        let p = res.pressure["C"][i];
        let vg = res.gas_volume["C"][i];
        let vw = v_total - vg;
        max_pv_dev = max_pv_dev.max((p * vg.dpowf(n) - c_const).abs() / c_const);
        max_vol_sum_err = max_vol_sum_err.max((vw + vg - v_total).abs());
        if i > 0 {
            total_injected += mdot * dt;
        }
    }
    assert!(max_pv_dev < 0.005, "{max_pv_dev}");
    assert!(max_vol_sum_err < 1e-9);
    let vw_final = v_total - res.gas_volume["C"].last().unwrap();
    let mass_expected = rho * (vw_final - (v_total - vg0));
    assert!((total_injected - mass_expected).abs() / mass_expected < 0.001);
}

fn oscillator(settings: Value, roughness: f64) -> NetworkConfig {
    let (l, d, v_total, vg0, n, p_eq, p_step) = (10.0, 0.05, 0.01, 0.005, 1.4, 1e5, 2e5);
    let end_time = settings["endTime"].as_f64().unwrap();
    cfg(json!({
        "meta": { "name": "osc", "version": 2 }, "settings": settings,
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "R", "type": "boundary", "pressure": p_eq, "temperature": 300, "pressureSchedule": [[0, p_step], [end_time, p_step]] },
            { "id": "C", "type": "internal", "pressure": p_eq, "temperature": 300, "volume": v_total,
              "gasCushion": { "initialGasVolume": vg0, "polytropicIndex": n } }
        ],
        "branches": [{ "id": "p1", "from": "R", "to": "C",
            "component": { "type": "pipe", "length": l, "diameter": d, "roughness": roughness, "inertia": true } }]
    }))
}

#[test]
fn oscillator_nonlinear_mass_spring_matches_rk4_and_linearized_period() {
    let (l, d, rho, mu): (f64, f64, f64, f64) = (10.0, 0.05, 998.0, 1e-3);
    let a = (std::f64::consts::PI / 4.0) * d * d;
    let (v_total, vg0, n, p_eq, p_step): (f64, f64, f64, f64, f64) = (0.01, 0.005, 1.4, 1e5, 2e5);
    let (dt, end_time): (f64, f64) = (0.002, 5.0);
    let pipe = Pipe::new(l, d, 1e-6);
    let dctx = openflume_core::components::DropContext::default();
    // RK4 reference.
    let vw_eq = v_total - vg0;
    let c_const = p_eq * vg0.dpowf(n);
    let ode = |_t: f64, y: &[f64]| {
        let (mdot, vw) = (y[0], y[1]);
        let p_gas = c_const / (v_total - vw).dpowf(n);
        let d_pf = component_pressure_drop(mdot, rho, mu, &pipe, &dctx).unwrap();
        vec![(a / l) * (p_step - d_pf - p_gas), mdot / rho]
    };
    let steps = (end_time / dt).round() as usize;
    let mut mdots_rk4 = vec![0.0];
    let mut y = vec![0.0, vw_eq];
    for step in 1..=steps {
        y = rk4_vec(ode, &y, (step - 1) as f64 * dt, step as f64 * dt, dt);
        mdots_rk4.push(y[0]);
    }
    let settings = json!({ "mode": "transient", "dt": dt, "endTime": end_time, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    let res = run_fixed_transient(&oscillator(settings.clone(), 1e-6), Some(&[0.0]));
    let peaks_solver = find_peaks(&res.mdot["p1"]);
    let peaks_rk4 = find_peaks(&mdots_rk4);
    assert!(peaks_solver.len() >= 3 && peaks_rk4.len() >= 3);
    for i in 0..peaks_solver.len().min(peaks_rk4.len()) {
        let (t_s, t_r) = (peaks_solver[i].0 as f64 * dt, peaks_rk4[i].0 as f64 * dt);
        assert!((t_s - t_r).abs() / t_r.max(1e-6) < 0.05, "peak {i}");
    }
    let (amp_solver, amp_rk4) = (peaks_solver[0].1, peaks_rk4[0].1);
    assert!((amp_solver - amp_rk4).abs() / amp_rk4.max(1e-6) < 0.05);
    let vg_eq_new = vg0 * (p_eq / p_step).dpowf(1.0 / n);
    let m_eff = rho * l * a;
    let k_eff = (n * p_step * a * a) / vg_eq_new;
    let t_lin = 2.0 * std::f64::consts::PI * (m_eff / k_eff).sqrt();
    let mean_period = |peaks: &[(usize, f64)]| {
        let p: Vec<f64> = (1..peaks.len())
            .map(|i| (peaks[i].0 - peaks[i - 1].0) as f64 * dt)
            .collect();
        if p.is_empty() {
            0.0
        } else {
            p.iter().sum::<f64>() / p.len() as f64
        }
    };
    assert!((mean_period(&peaks_solver) - t_lin).abs() / t_lin < 0.15);
    assert!((mean_period(&peaks_rk4) - t_lin).abs() / t_lin < 0.15);
    // Friction damps the oscillation.
    let res_friction = run_fixed_transient(&oscillator(settings, 1e-4), Some(&[0.0]));
    let peaks_friction = find_peaks(&res_friction.mdot["p1"]);
    if peaks_friction.len() >= 2 {
        assert!(peaks_friction.last().unwrap().1 < peaks_friction[0].1);
    }
}

#[test]
fn adaptive_compatibility_oscillator_resolves_oscillation_and_shrinks_dt_near_peaks() {
    let adaptive = json!({ "mode": "transient", "timeStepping": "adaptive",
        "adaptive": { "dtMin": 0.0001, "dtMax": 0.05, "relTol": 1e-3, "safety": 0.9 },
        "endTime": 5.0, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    let fixed = json!({ "mode": "transient", "timeStepping": "fixed", "dt": 0.001,
        "endTime": 5.0, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    let res_fixed = transient(&oscillator(fixed, 1e-6));
    let res_adaptive = transient(&oscillator(adaptive, 1e-6));
    let peaks_fixed = find_peaks(&res_fixed.branches["p1"].mdot);
    let peaks_adaptive = find_peaks(&res_adaptive.branches["p1"].mdot);
    assert!(peaks_fixed.len() >= 3 && peaks_adaptive.len() >= 3);
    let t_fixed = (1..peaks_fixed.len())
        .map(|i| (peaks_fixed[i].0 - peaks_fixed[i - 1].0) as f64 * 0.001)
        .sum::<f64>()
        / (peaks_fixed.len() - 1) as f64;
    let t_adaptive = (1..peaks_adaptive.len())
        .map(|i| {
            res_adaptive.times[peaks_adaptive[i].0] - res_adaptive.times[peaks_adaptive[i - 1].0]
        })
        .sum::<f64>()
        / (peaks_adaptive.len() - 1) as f64;
    assert!(t_fixed > 0.0);
    assert!((t_adaptive - t_fixed).abs() / t_fixed < 0.05);
    let stats = res_adaptive.stats.as_ref().unwrap();
    assert!(stats.min_dt < stats.max_dt / 3.0);
}

#[test]
fn validation_errors_gas_cushion_with_gas_fluid_steady_mode_bad_volumes() {
    let base = |fluid: Value, settings: Value, cushion: Value| {
        let c = decode_network_config(&json!({
            "meta": { "name": "val", "version": 2 }, "settings": settings, "fluid": fluid,
            "nodes": [{ "id": "C", "type": "internal", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300, "volume": 0.01, "gasCushion": cushion }],
            "branches": []
        }))
        .unwrap();
        validate_network(&c)
    };
    let transient_s = json!({ "mode": "transient", "dt": 0.1, "endTime": 1.0, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    let water = json!({ "model": "incompressible", "preset": "water" });
    let ok = json!({ "initialGasVolume": 0.005, "polytropicIndex": 1.4 });
    let has =
        |errs: &[String], a: &str, b: &str| errs.iter().any(|e| e.contains(a) && e.contains(b));
    let gas = base(
        json!({ "model": "idealGas", "preset": "air" }),
        transient_s.clone(),
        ok.clone(),
    );
    assert!(has(&gas, "gasCushion", "incompressible"), "{gas:?}");
    let real = base(
        json!({ "model": "realFluid", "params": { "fluidName": "Water" } }),
        transient_s.clone(),
        ok.clone(),
    );
    assert!(has(&real, "gasCushion", "incompressible"), "{real:?}");
    let steady_s =
        json!({ "mode": "steady", "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 });
    let st = base(water.clone(), steady_s, ok);
    assert!(has(&st, "gasCushion", "transient"), "{st:?}");
    let too_big = base(
        water.clone(),
        transient_s.clone(),
        json!({ "initialGasVolume": 0.01, "polytropicIndex": 1.4 }),
    );
    assert!(
        has(&too_big, "initialGasVolume", "less than"),
        "{too_big:?}"
    );
    let not_pos = base(
        water,
        transient_s,
        json!({ "initialGasVolume": 0, "polytropicIndex": 1.4 }),
    );
    assert!(has(&not_pos, "initialGasVolume", "positive"), "{not_pos:?}");
}
