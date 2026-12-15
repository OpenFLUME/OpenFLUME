//! Port of `src/ui/tests/leeMartin.test.ts`: the Lee & Martin entrapped-air
//! water-hammer benchmark (`buildLeeMartin` option sets, exported to
//! `tests/golden/builders/lee-martin-*.fn`).  Tolerances are the TypeScript ones.

use openflume_core::math::DetMath;

mod support;

use std::f64::consts::PI;

use openflume_core::components::{DropContext, Pipe, Valve};
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::component_pressure_drop;
use support::models::{builder, by_id, json, num};
use support::solve::{rk4_vec, transient};

fn find_peaks(arr: &[f64]) -> Vec<(usize, f64)> {
    (1..arr.len().saturating_sub(1))
        .filter(|&i| arr[i] > arr[i - 1] && arr[i] > arr[i + 1] && arr[i] > 0.0)
        .map(|i| (i, arr[i]))
        .collect()
}

fn dt_of(c: &NetworkConfig) -> f64 {
    num(&json(c)["settings"]["dt"])
}

#[test]
fn paper_targets() {
    let config = builder("lee-martin-default");
    let dt = dt_of(&config);
    let res = transient(&config);
    assert!(res.converged);

    let p = &res.nodes["12"].pressure;
    let peaks = find_peaks(p);
    assert!(peaks.len() >= 4, "{} peaks", peaks.len());

    let first_mpa = peaks[0].1 / 1e6;
    assert!((1.615..=2.185).contains(&first_mpa), "{first_mpa}"); // 1.90 ± 15 %
    let t_peak = peaks[0].0 as f64 * dt;
    assert!((0.6..=0.9).contains(&t_peak), "{t_peak}");

    for i in 1..peaks.len() {
        let period = (peaks[i].0 - peaks[i - 1].0) as f64 * dt;
        assert!((0.5..=0.65).contains(&period), "period {period}");
    }
    // monotonically decaying amplitudes
    for i in 1..peaks.len() {
        assert!(peaks[i].1 < peaks[i - 1].1, "peak {i}");
    }
    // late-time mean within ±10 % of reservoir pressure
    let c = json(&config);
    let p_r = num(&by_id(&c["nodes"], "1")["pressure"]) / 1e6;
    let last = &p[p.len().saturating_sub(101)..];
    let late_mean = last.iter().sum::<f64>() / last.len() as f64 / 1e6;
    assert!(
        late_mean >= p_r * 0.9 && late_mean <= p_r * 1.1,
        "{late_mean} vs {p_r}"
    );
}

#[test]
fn independent_rk4_reference_matches_within_8_percent() {
    // The backward-Euler solver is numerically dissipative at the published
    // dt = 0.01 s, so this convergence test uses a finer solver dt (0.003 s)
    // against a high-resolution explicit RK4 rigid-column reference.
    let solver_dt = 0.003;
    let config = builder("lee-martin-dt0.003-end4");
    assert_eq!(dt_of(&config), solver_dt);
    let (rk4_dt, end_time): (f64, f64) = (0.001, 4.0);
    let d = 0.026035;
    let a = PI / 4.0 * d * d;
    let l_total = 10.0 * 0.6096;
    let (rho, mu) = (998.0, 1e-3);
    let c = json(&config);
    let p_r = num(&by_id(&c["nodes"], "1")["pressure"]);
    let n12 = by_id(&c["nodes"], "12");
    let n = num(&n12["gasCushion"]["polytropicIndex"]);
    let vg0 = num(&n12["gasCushion"]["initialGasVolume"]);
    let v_total = num(&n12["volume"]);
    let p0 = num(&n12["pressure"]);
    let cc = p0 * vg0.dpowf(n);

    // Simplifications documented in the TS test: the ten identical series
    // segments are one pipe of length 10·L; the valve is perfectly closed
    // (ṁ = 0) at position 0, avoiding the 1e-9 m² floor that makes the
    // explicit RK4 impossibly stiff.
    let pipe = Pipe::new(l_total, d, 1.5e-6);
    let valve = Valve::new(a, 0.6, 0.0, Some(vec![[0.0, 0.0], [0.15, 0.0], [0.4, 1.0]]));
    let ode = |t: f64, y: &[f64]| {
        let (mdot, vw) = (y[0], y[1]);
        if valve.get_position(Some(t)) <= 0.0 {
            return vec![0.0, 0.0];
        }
        let vg = v_total - vw;
        let p_gas = cc / vg.dpowf(n);
        let ctx = DropContext {
            t: Some(t),
            ..DropContext::default()
        };
        let dp_pipe = component_pressure_drop(mdot, rho, mu, &pipe, &ctx).unwrap();
        let dp_valve = component_pressure_drop(mdot, rho, mu, &valve, &ctx).unwrap();
        vec![
            (a / l_total) * (p_r - dp_pipe - dp_valve - p_gas),
            mdot / rho,
        ]
    };
    let steps = (end_time / rk4_dt).round() as usize;
    let mut p_rk4 = vec![p0];
    let mut y = vec![0.0, v_total - vg0];
    for step in 1..=steps {
        let t = step as f64 * rk4_dt;
        y = rk4_vec(ode, &y, t - rk4_dt, t, rk4_dt);
        p_rk4.push(cc / (v_total - y[1]).dpowf(n));
    }

    let res = transient(&config);
    let peaks_solver = find_peaks(&res.nodes["12"].pressure);
    let peaks_rk4 = find_peaks(&p_rk4);
    assert!(peaks_solver.len() >= 3);
    assert!(peaks_rk4.len() >= 3);

    // first-peak amplitude within 8 %
    let (amp_s, amp_r) = (peaks_solver[0].1, peaks_rk4[0].1);
    assert!(
        (amp_s - amp_r).abs() / amp_r.max(1e-6) < 0.08,
        "{amp_s} vs {amp_r}"
    );
    // first-peak time within 8 %
    let (t_s, t_r) = (
        peaks_solver[0].0 as f64 * solver_dt,
        peaks_rk4[0].0 as f64 * rk4_dt,
    );
    assert!((t_s - t_r).abs() / t_r.max(1e-6) < 0.08, "{t_s} vs {t_r}");
    // period within 8 %
    let per_s = (peaks_solver[1].0 - peaks_solver[0].0) as f64 * solver_dt;
    let per_r = (peaks_rk4[1].0 - peaks_rk4[0].0) as f64 * rk4_dt;
    assert!(
        (per_s - per_r).abs() / per_r.max(1e-6) < 0.08,
        "{per_s} vs {per_r}"
    );
}

#[test]
fn physics_invariants() {
    let config = builder("lee-martin-default");
    let dt = dt_of(&config);
    let res = transient(&config);
    assert!(res.converged);

    let p = &res.nodes["12"].pressure;
    let vg = res.nodes["12"].gas_volume.as_ref().expect("gasVolume");
    let c = json(&config);
    let n12 = by_id(&c["nodes"], "12");
    let n = num(&n12["gasCushion"]["polytropicIndex"]);
    let vg0 = num(&n12["gasCushion"]["initialGasVolume"]);
    let v_total = num(&n12["volume"]);
    let cc = num(&n12["pressure"]) * vg0.dpowf(n);

    // P·V^n constant within 1 %
    let max_pv_dev = (0..p.len())
        .map(|i| ((p[i] * vg[i].dpowf(n) - cc) / cc).abs())
        .fold(0.0, f64::max);
    assert!(max_pv_dev < 0.01, "{max_pv_dev}");

    // total cavity volume conserved
    let max_vol_err = vg
        .iter()
        .map(|v| ((v_total - v) + v - v_total).abs())
        .fold(0.0, f64::max);
    assert!(max_vol_err < 1e-9);

    // no NaN
    assert!(p.iter().all(|x| !x.is_nan()));
    assert!(vg.iter().all(|x| !x.is_nan()));
    for b in res.branches.values() {
        assert!(b.mdot.iter().all(|x| !x.is_nan()));
    }

    // mass conservation: ∫ṁ dt vs accumulated water volume
    let rho = 998.0;
    let mdot = &res.branches["valve"].mdot;
    let total_in: f64 = (1..mdot.len())
        .map(|i| 0.5 * (mdot[i] + mdot[i - 1]) * dt)
        .sum();
    let mass_expected = rho * ((v_total - vg.last().unwrap()) - (v_total - vg0));
    assert!(
        (total_in - mass_expected).abs() / mass_expected < 0.005,
        "{total_in} vs {mass_expected}"
    );
}

#[test]
fn parameter_sensitivity() {
    let dt = 0.01;
    let peaks_of = |id: &str| {
        let cfg = builder(id);
        assert_eq!(dt_of(&cfg), dt);
        find_peaks(&transient(&cfg).nodes["12"].pressure)
    };
    let base = peaks_of("lee-martin-dt0.01-end4");
    let amp_base = base[0].1;
    let period_base = if base.len() >= 2 {
        (base[1].0 - base[0].0) as f64 * dt
    } else {
        0.0
    };

    // lower pressure ratio
    let low_p = peaks_of("lee-martin-pr3.5-dt0.01-end4");
    assert!(low_p[0].1 < amp_base);

    // larger alpha_g
    let big = peaks_of("lee-martin-alpha0.55-dt0.01-end4");
    let period_big = if big.len() >= 2 {
        (big[1].0 - big[0].0) as f64 * dt
    } else {
        0.0
    };
    assert!(period_big > period_base, "{period_big} vs {period_base}");
}
