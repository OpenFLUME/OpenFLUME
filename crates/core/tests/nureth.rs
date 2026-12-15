//! Port of `src/ui/tests/nureth.test.ts`: Williams & McLean, "Using NASA's GFSSP
//! Code for Steady State and Transient Modeling of Gas Cooled Reactor Passive
//! Safety Systems", NURETH-16 (2015) paper 13066.  The geometry is
//! representative (the paper's tables are unavailable), so assertions target the
//! paper's PUBLISHED TRENDS.  Option sets of `buildGfrLoop` are the
//! `tests/golden/builders/gfr-*.fn` files; the `-segregated` ones carry the TS
//! `applySegregatedTemps` initial temperatures (they avoid the zero-flow fixed
//! point of the steady solve at very low pressure).

use openflume_core::math::DetMath;

mod support;

use openflume_core::schema::SteadyResult;
use support::models::builder;
use support::solve::{steady, transient};

const CP_CO2: f64 = 819.0;

fn core_heat(res: &SteadyResult, cp: f64) -> f64 {
    res.branches["core"].mdot
        * cp
        * (res.nodes["RISER_BOT"].temperature - res.nodes["CORE"].temperature)
}

fn hx_heat(res: &SteadyResult, cp: f64) -> f64 {
    res.branches["core"].mdot * cp * (res.nodes["HX_OUT"].temperature - res.nodes["HX"].temperature)
}

fn max_re(res: &SteadyResult) -> f64 {
    res.branches
        .values()
        .map(|b| b.reynolds)
        .fold(f64::NEG_INFINITY, f64::max)
}

fn exponent(q1: f64, q2: f64) -> f64 {
    (q2 / q1).dln() / 2f64.dln()
}

#[test]
fn nureth_1_natural_circulation_establishes_transient() {
    let res = transient(&builder("gfr-transient-default"));
    assert!(res.converged);
    let mdots = &res.branches["core"].mdot;
    let (first, last) = (mdots[0], *mdots.last().unwrap());

    // Initial guess is 1.0 — a near-stagnant start relative to the converged
    // ~6 kg/s steady value.
    assert!(first.abs() < 0.3 * last.abs(), "{first} vs {last}");
    assert!(last > 0.0);

    // Growth: the peak in the first half of the trace exceeds the initial guess
    let half = (mdots.len() as f64 * 0.5).floor() as usize;
    let first_half_peak = mdots[..half]
        .iter()
        .cloned()
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(first_half_peak > first);

    // Last 10 % vary < 1 %
    let tail = &mdots[(mdots.len() as f64 * 0.9).floor() as usize..];
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    for m in tail {
        assert!((m - mean).abs() / mean.abs() < 0.01);
    }
    // Direction is up the riser (positive ṁ from RISER_BOT → RISER_TOP)
    assert!(*res.branches["riser"].mdot.last().unwrap() > 0.0);
}

#[test]
fn nureth_2_steady_energy_balance() {
    let res = steady(&builder("gfr-steady-default"));
    assert!(res.converged);
    let q_core = core_heat(&res, CP_CO2);
    let q_hx = hx_heat(&res, CP_CO2);
    assert!(q_core > 0.0);
    assert!(q_hx < 0.0);
    assert!((q_core.abs() - q_hx.abs()).abs() / q_core.abs() < 0.02);
}

fn n_lam() -> f64 {
    // Low-pressure small-diameter variant to reach the laminar regime.
    let res1 = steady(&builder("gfr-steady-p1.05e4-d0.05-segregated"));
    let res2 = steady(&builder("gfr-steady-p2.1e4-d0.05-segregated"));
    assert!(res1.converged);
    assert!(res2.converged);
    assert!(max_re(&res1) < 2300.0, "{}", max_re(&res1));
    assert!(max_re(&res2) < 2300.0, "{}", max_re(&res2));
    exponent(core_heat(&res1, CP_CO2), core_heat(&res2, CP_CO2))
}

fn n_turb() -> f64 {
    // Default D = 0.3 gives Re > 1e6 but Q saturates because NTU becomes small;
    // D = 0.05 keeps the loop turbulent while preserving observable linear scaling.
    let res1 = steady(&builder("gfr-steady-p1.5e5-d0.05"));
    let res2 = steady(&builder("gfr-steady-p3e5-d0.05"));
    assert!(res1.converged);
    assert!(res2.converged);
    assert!(max_re(&res1) > 4000.0);
    assert!(max_re(&res2) > 4000.0);
    exponent(core_heat(&res1, CP_CO2), core_heat(&res2, CP_CO2))
}

#[test]
fn nureth_3_laminar_pressure_scaling() {
    let n = n_lam();
    assert!(n > 1.6 && n < 2.4, "n_lam = {n}");
}

#[test]
fn nureth_4_turbulent_pressure_scaling() {
    let nt = n_turb();
    assert!(nt > 0.8 && nt < 1.4, "n_turb = {nt}");
    // Paper's key qualitative result: laminar exponent exceeds turbulent exponent
    assert!(n_lam() > nt);
}

#[test]
fn nureth_5_co2_vs_helium() {
    let co2 = steady(&builder("gfr-steady-default"));
    let he = steady(&builder("gfr-steady-helium"));
    assert!(co2.converged);
    assert!(he.converged);
    assert!(core_heat(&co2, CP_CO2) > core_heat(&he, 5193.0));
}

#[test]
fn nureth_6_transient_stability() {
    let res = transient(&builder("gfr-transient-default"));
    assert!(res.converged);
    for node in res.nodes.values() {
        assert!(!node.pressure.iter().any(|x| x.is_nan()));
        assert!(!node.temperature.iter().any(|x| x.is_nan()));
        assert!(!node.density.iter().any(|x| x.is_nan()));
    }
    for b in res.branches.values() {
        assert!(!b.mdot.iter().any(|x| x.is_nan()));
    }
    // Last 20 % of the ṁ trace within a 1 % band or monotone
    let mdots = &res.branches["core"].mdot;
    let tail = &mdots[(mdots.len() as f64 * 0.8).floor() as usize..];
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    let within = tail.iter().all(|m| (m - mean).abs() / mean.abs() < 0.01);
    let dec = tail.windows(2).all(|w| w[1] <= w[0] + 1e-9);
    let inc = tail.windows(2).all(|w| w[1] >= w[0] - 1e-9);
    assert!(within || dec || inc);
}
