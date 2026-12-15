//! Port of the solver blocks of `transient.test.ts` (the validation block is
//! in `validate_network.rs`), plus the cancellation contract.

use openflume_core::math::DetMath;

mod support;

use std::cell::{Cell, RefCell};

use openflume_core::components::Orifice;
use openflume_core::js_compat::js_round;
use openflume_core::solver::CancelToken;
use openflume_core::transient::{TransientOptions, solve_transient};
use serde_json::{Value, json};
use support::solve::{cfg, last, transient_json};

/// RK4 integrator for dy/dt = f(t, y).
fn rk4_vec(f: impl Fn(f64, &[f64]) -> Vec<f64>, y0: &[f64], t0: f64, tf: f64, dt: f64) -> Vec<f64> {
    let mut y = y0.to_vec();
    let mut t = t0;
    let steps = ((tf - t0) / dt).ceil() as usize;
    let h = (tf - t0) / steps as f64;
    for _ in 0..steps {
        let k1 = f(t, &y);
        let y2: Vec<f64> = y.iter().zip(&k1).map(|(v, k)| v + h * k / 2.0).collect();
        let k2 = f(t + h / 2.0, &y2);
        let y3: Vec<f64> = y.iter().zip(&k2).map(|(v, k)| v + h * k / 2.0).collect();
        let k3 = f(t + h / 2.0, &y3);
        let y4: Vec<f64> = y.iter().zip(&k3).map(|(v, k)| v + h * k).collect();
        let k4 = f(t + h, &y4);
        for j in 0..y.len() {
            y[j] += (h / 6.0) * (k1[j] + 2.0 * k2[j] + 2.0 * k3[j] + k4[j]);
        }
        t += h;
    }
    y
}

fn settings(dt: f64, end: f64) -> Value {
    json!({ "mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 })
}

fn blowdown(dt: f64, end: f64) -> Value {
    json!({
        "settings": settings(dt, end),
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 1e6, "temperature": 300, "volume": 0.1 },
            { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 }
        ],
        "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
    })
}

#[test]
fn tank_blowdown_matches_rk4_within_2_percent_with_first_order_convergence() {
    let (r, cp) = (287.0, 1005.0);
    let cv = cp - r;
    let (t0, v, p0, pout) = (300.0, 0.1, 1e6, 1e5);
    let orifice = Orifice::new(1e-4, 0.6);
    let m0 = (p0 * v) / (r * t0);
    let ode = |_t: f64, y: &[f64]| {
        let t = y[1] / (y[0] * cv);
        let p = (y[0] * r * t) / v;
        let mdot = orifice.mass_flow(p, pout, t, r, 1.4);
        vec![-mdot, -mdot * cp * t]
    };
    let y = rk4_vec(ode, &[m0, m0 * cv * t0], 0.0, 2.0, 1e-4);
    let t_ref = y[1] / (y[0] * cv);
    let p_ref = (y[0] * r * t_ref) / v;
    let p1 = last(&transient_json(blowdown(0.1, 2.0)).nodes["tank"].pressure);
    let p2 = last(&transient_json(blowdown(0.05, 2.0)).nodes["tank"].pressure);
    let (e1, e2) = ((p1 - p_ref).abs(), (p2 - p_ref).abs());
    let drop = p0 - p_ref;
    assert!(e1 / drop < 0.02);
    assert!(e2 / drop < 0.02);
    let ratio = e1 / e2;
    assert!((1.5..=3.0).contains(&ratio), "ratio {ratio}");
}

fn fill(dt: f64) -> Value {
    json!({
        "settings": settings(dt, 5.0),
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 1e5, "temperature": 300, "volume": 0.1 },
            { "id": "sup", "type": "boundary", "pressure": 5e5, "temperature": 300 }
        ],
        "branches": [{ "id": "r1", "from": "sup", "to": "tank", "component": { "type": "resistance", "k": 10, "area": 0.001 } }]
    })
}

fn fill_reference() -> (f64, f64) {
    let (r, cp) = (287.0, 1005.0);
    let cv = cp - r;
    let (ts, v, p0, ps, a, k) = (300.0, 0.1, 1e5, 5e5, 0.001, 10.0);
    let rho_s = ps / (r * ts);
    let m0 = (p0 * v) / (r * ts);
    let ode = |_t: f64, y: &[f64]| {
        let t = y[1] / (y[0] * cv);
        let p = (y[0] * r * t) / v;
        let dp = (ps - p).max(1e-6);
        let mdot = a * ((2.0 * rho_s * dp) / k).sqrt();
        vec![mdot, mdot * cp * ts]
    };
    let y = rk4_vec(ode, &[m0, m0 * cv * ts], 0.0, 5.0, 1e-4);
    let t_ref = y[1] / (y[0] * cv);
    ((y[0] * r * t_ref) / v, t_ref)
}

#[test]
fn tank_pressurization_matches_rk4_within_2_percent() {
    let (p_ref, _) = fill_reference();
    let p = last(&transient_json(fill(0.05)).nodes["tank"].pressure);
    assert!((p - p_ref).abs() / (5e5 - 1e5) < 0.02);
}

fn liquid_tank() -> (Value, f64, f64) {
    let (rho, v, a, cd, dp): (f64, f64, f64, f64, f64) = (998.0, 0.01, 0.001, 0.6, 50000.0);
    let mdot = cd * a * (2.0 * rho * dp).sqrt();
    let tau = (rho * v) / mdot;
    let dt = tau / 50.0;
    let c = json!({
        "settings": settings(dt, 3.0 * tau),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 2e5 + dp, "temperature": 350 },
            { "id": "tank", "type": "internal", "pressure": 2e5, "temperature": 300, "volume": v },
            { "id": "out", "type": "boundary", "pressure": 2e5 - dp, "temperature": 300 }
        ],
        "branches": [
            { "id": "o1", "from": "in", "to": "tank", "component": { "type": "orifice", "area": a, "cd": cd } },
            { "id": "o2", "from": "tank", "to": "out", "component": { "type": "orifice", "area": a, "cd": cd } }
        ]
    });
    (c, tau, dt)
}

fn check_liquid_tank() {
    let (c, tau, dt) = liquid_tank();
    let analytical = |t: f64| 350.0 + (300.0 - 350.0) * (-t / tau).dexp();
    let res = transient_json(c);
    let i1 = js_round(tau / dt) as usize;
    let i3 = js_round(3.0 * tau / dt) as usize;
    let t = &res.nodes["tank"].temperature;
    assert!((t[i1] - analytical(tau)).abs() / 350.0 < 0.02);
    assert!((t[i3] - analytical(3.0 * tau)).abs() / 350.0 < 0.02);
}

#[test]
fn thermal_transient_matches_analytical_exponential_within_2_percent() {
    check_liquid_tank();
}

#[test]
fn liquid_regression_still_matches_analytical_exponential_after_core_fix() {
    check_liquid_tank();
}

#[test]
fn valve_schedule_mdot_matches_quasi_steady_within_1_percent() {
    let (rho, a, cd, dp, end): (f64, f64, f64, f64, f64) = (998.0, 0.001, 0.6, 10000.0, 1.0);
    let res = transient_json(json!({
        "settings": settings(0.01, end),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 190000, "temperature": 300 }
        ],
        "branches": [{ "id": "v1", "from": "A", "to": "B", "component": {
            "type": "valve", "area": a, "cd": cd, "position": 0, "positionSchedule": [[0, 0], [end, 1]] } }]
    }));
    let m = &res.branches["v1"].mdot;
    for i in 1..m.len() {
        let pos = res.times[i] / end;
        let eff = (cd * a * pos).max(1e-9);
        let expected = eff * (2.0 * rho * dp).sqrt();
        assert!((m[i] - expected).abs() / expected < 0.01, "i={i}");
    }
}

#[test]
fn blowdown_mass_balance_discharged_mass_equals_tank_mass_change() {
    let dt = 0.1;
    let res = transient_json(blowdown(dt, 2.0));
    let m = &res.branches["o1"].mdot;
    let discharged: f64 = m[1..].iter().map(|x| x.abs() * dt).sum();
    let rho0 = 1e6 / (287.0 * 300.0);
    let change = 0.1 * (rho0 - last(&res.nodes["tank"].density));
    assert!((discharged - change).abs() / change < 0.005);
}

#[test]
fn adiabatic_blowdown_obeys_t_over_t0_equals_m_ratio_to_gamma_minus_1() {
    let (r, gamma, t0, v, dt) = (287.0, 1.4_f64, 300.0, 0.1, 0.05);
    let res = transient_json(blowdown(dt, 2.0));
    let m0 = (1e6 * v) / (r * t0);
    for t in [0.5, 1.0, 1.5, 2.0] {
        let idx = js_round(t / dt) as usize;
        if idx >= res.times.len() {
            continue;
        }
        let m = res.nodes["tank"].density[idx] * v;
        let tt = res.nodes["tank"].temperature[idx];
        let expected = t0 * (m / m0).dpowf(gamma - 1.0);
        assert!((tt - expected).abs() / t0 < 0.01);
    }
    assert!(last(&res.nodes["tank"].temperature) < 0.95 * t0);
}

#[test]
fn adiabatic_fill_heats_above_supply_and_below_gamma_times_supply() {
    let (_, t_ref) = fill_reference();
    let tf = last(&transient_json(fill(0.05)).nodes["tank"].temperature);
    assert!(tf > 300.0);
    assert!(tf < 1.4 * 300.0);
    assert!((tf - t_ref).abs() / t_ref < 0.02);
}

#[test]
fn isothermal_limit_blowdown_with_huge_convection_conductor_stays_within_1k() {
    let mut c = blowdown(0.1, 2.0);
    c["solidNodes"] = json!([{ "id": "amb", "type": "ambient", "temperature": 300 }]);
    c["conductors"] = json!([{ "id": "c1", "from": "tank", "to": "amb",
        "type": { "kind": "convection", "h": 1e6, "area": 1.0 } }]);
    let res = transient_json(c);
    for t in &res.nodes["tank"].temperature {
        assert!((t - 300.0).abs() < 1.0);
    }
}

fn hooks() -> Value {
    json!({
        "settings": settings(0.1, 5.0),
        "fluid": { "model": "idealGas", "preset": "air" },
        "nodes": [
            { "id": "tank", "type": "internal", "pressure": 500000, "temperature": 300, "volume": 0.1 },
            { "id": "ambient", "type": "boundary", "pressure": 101325, "temperature": 300 }
        ],
        "branches": [{ "id": "orifice", "from": "tank", "to": "ambient", "component": { "type": "orifice", "area": 0.0001, "cd": 0.6 } }]
    })
}

#[test]
fn on_progress_monotone_step_and_time_with_matching_array_lengths() {
    let calls = RefCell::new(Vec::new());
    let res = solve_transient(
        &cfg(hooks()),
        TransientOptions {
            on_progress: Some(Box::new(|p| calls.borrow_mut().push(p.clone()))),
            ..Default::default()
        },
    )
    .unwrap();
    let calls = calls.into_inner();
    assert!(!calls.is_empty());
    let steps = js_round(5.0 / 0.1) as usize;
    assert_eq!(calls[0].step, 0);
    assert_eq!(calls.last().unwrap().step, steps);
    for w in calls.windows(2) {
        assert!(w[1].step >= w[0].step);
        assert!(w[1].time >= w[0].time);
    }
    let lastp = &calls.last().unwrap().partial;
    assert_eq!(lastp.times.len(), res.times.len());
    assert_eq!(
        lastp.nodes["tank"].pressure.len(),
        res.nodes["tank"].pressure.len()
    );
    assert_eq!(
        lastp.branches["orifice"].mdot.len(),
        res.branches["orifice"].mdot.len()
    );
}

#[test]
fn default_progress_interval_is_about_every_200_emissions_max() {
    let steps = 500;
    let mut c = hooks();
    c["settings"]["dt"] = json!(0.01);
    c["settings"]["endTime"] = json!(steps as f64 * 0.01);
    let calls = RefCell::new(Vec::new());
    solve_transient(
        &cfg(c),
        TransientOptions {
            on_progress: Some(Box::new(|p| calls.borrow_mut().push(p.step))),
            ..Default::default()
        },
    )
    .unwrap();
    let calls = calls.into_inner();
    let expected = (steps / 200).max(1);
    for w in calls.windows(2) {
        assert!(w[1] - w[0] >= expected);
    }
    assert_eq!(*calls.last().unwrap(), steps);
}

#[test]
fn should_abort_at_step_k_returns_arrays_of_length_k_and_aborted_flag() {
    let abort_at = 12;
    let count = Cell::new(0);
    let res = solve_transient(
        &cfg(hooks()),
        TransientOptions {
            should_abort: Some(Box::new(|| {
                count.set(count.get() + 1);
                count.get() == abort_at
            })),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.aborted, Some(true));
    assert_eq!(res.times.len(), abort_at);
    assert_eq!(res.nodes["tank"].pressure.len(), abort_at);
    assert_eq!(res.branches["orifice"].mdot.len(), abort_at);
}

#[test]
fn custom_progress_interval_respected() {
    let calls = RefCell::new(Vec::new());
    solve_transient(
        &cfg(hooks()),
        TransientOptions {
            progress_interval: Some(5),
            on_progress: Some(Box::new(|p| calls.borrow_mut().push(p.step))),
            ..Default::default()
        },
    )
    .unwrap();
    for w in calls.borrow().windows(2) {
        assert_eq!(w[1] - w[0], 5);
    }
}

#[test]
fn a_cancelled_token_returns_the_partial_trajectory_as_aborted() {
    let token = CancelToken::new();
    let t2 = token.clone();
    let steps = Cell::new(0);
    let res = solve_transient(
        &cfg(hooks()),
        TransientOptions {
            cancel: Some(token),
            on_progress: Some(Box::new(|p| {
                steps.set(p.step);
                if p.step >= 10 {
                    t2.cancel();
                }
            })),
            progress_interval: Some(1),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(res.aborted, Some(true));
    // Cancelled after the progress report of step 10: the step-11 solve
    // aborts at its first Newton iteration check.
    assert!(res.times.len() <= 12, "{}", res.times.len());
}
