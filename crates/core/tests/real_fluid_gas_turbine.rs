//! Real-fluid turbomachinery: the analytic partials of the real-fluid
//! isentrope laws, and the cost of a real-fluid gas turbine.
//!
//! The network is the single-spool gas turbine of the NASA T-MATS maps
//! (compressor, burner heat input, turbine and convergent nozzle on one
//! shaft) with Air on the real-fluid EOS in place of the constant-γ gas,
//! `tests/fixtures/real-air-single-spool-gas-turbine.fn`.  Its residual holds
//! a choked real-fluid nozzle, whose mass flow is the maximum of the
//! isentropic mass flux, and the isentropes of both machines.

use std::time::Instant;

use openflume_core::components::Nozzle;
use openflume_core::components::turbomachinery::{
    real_isentropic_dh, real_isentropic_dh_with_partials,
};
use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
use openflume_core::fluid_assignment::set_real_fluid_backend;
use openflume_core::fluids::{
    FluidModel, FluidModelExt, PropertyBackend, RealFluid, TabularRealFluid,
};
use openflume_core::perf::{get_perf_snapshot, set_perf_enabled};
use openflume_core::schema::{NetworkConfig, SteadyResult};
use openflume_core::solver::{SteadyOptions, solve_steady};
use openflume_core::text::parse_text;

fn model() -> NetworkConfig {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/real-air-single-spool-gas-turbine.fn"
    );
    let parsed = parse_text(&std::fs::read_to_string(path).unwrap());
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    parsed.config.unwrap()
}

/// Air on both backends, with the bound on its partials.  HEOS: 1e-6.  The
/// tables answer (P, s) from HEOS but ∂ρ/∂h and ∂ρ/∂p from the interpolant,
/// whose partials differ from HEOS's by up to 1e-5 (p99,
/// docs/dev/tabular-backend.md): 5e-5.
fn fluids() -> [(&'static str, Box<dyn FluidModel>, f64); 2] {
    [
        ("heos", Box::new(RealFluid::new("Air").unwrap()), 1e-6),
        (
            "tabular",
            Box::new(TabularRealFluid::new("Air").unwrap()),
            5e-5,
        ),
    ]
}

/// Central difference of `f` in its `k`-th argument, relative step `rel`.
fn central(f: &dyn Fn([f64; 3]) -> f64, x: [f64; 3], k: usize, rel: f64) -> f64 {
    let h = x[k].abs() * rel;
    let (mut a, mut b) = (x, x);
    a[k] += h;
    b[k] -= h;
    (f(a) - f(b)) / (2.0 * h)
}

/// The partials agree with central differences of the value: relative to
/// the larger of the two, or to `scale` (the size of the derivative a unit
/// relative change of the argument gives) for a vanishing one.
fn assert_partials(label: &str, f: &dyn Fn([f64; 3]) -> f64, x: [f64; 3], d: [f64; 3], tol: f64) {
    let v = f(x);
    for k in 0..3 {
        let fd = central(f, x, k, 1e-5);
        let scale = v.abs() / x[k].abs();
        let err = (d[k] - fd).abs() / d[k].abs().max(fd.abs()).max(1e-6 * scale);
        assert!(
            err < tol,
            "{label} ∂/∂x{k}: analytic {} vs FD {fd} ({err:e})",
            d[k]
        );
    }
}

#[test]
fn real_nozzle_mass_flow_partials_match_central_differences() {
    // Air at the turbine exit of the fixture (5.4 bar, 1290 K).  Back
    // pressures 1 bar (choked, the flux maximum: envelope partials, no
    // back-pressure term) and 4.5 bar (unchoked).  Reference: central
    // differences of `real_mass_flow` with a 1e-5 relative step, truncation
    // ~1e-10 and rounding ~1e-9 relative; bounds at `fluids`.
    for (name, fluid, tol) in fluids() {
        let fluid = &*fluid;
        let p0 = 5.4e5;
        let h0 = fluid.enthalpy_pt(p0, 1290.0).unwrap();
        for (area_ratio, pb) in [(1.0, 1.0e5), (1.0, 4.5e5), (2.0, 1.0e5), (2.0, 5.2e5)] {
            let nz = Nozzle::new(0.0715, area_ratio, 0.98, 1.0);
            let x = [p0, h0, pb];
            let f = |x: [f64; 3]| nz.real_mass_flow(fluid, x[0], x[1], x[2]).unwrap();
            let (v, d) = nz.real_mass_flow_with_partials(fluid, p0, h0, pb).unwrap();
            assert_eq!(v.to_bits(), f(x).to_bits(), "{name}: value");
            assert_partials(&format!("{name} AR {area_ratio} pb {pb}"), &f, x, d, tol);
            if pb == 1.0e5 {
                assert_eq!(d[2], 0.0, "{name}: choked flow depends on pb");
            }
        }
    }
}

#[test]
fn real_isentropic_enthalpy_change_partials_match_central_differences() {
    // Air through the fixture's compressor (1 → 18 bar from 288 K) and
    // turbine (17 → 5.4 bar from 1650 K).  Reference and bounds as above.
    for (name, fluid, tol) in fluids() {
        let fluid = &*fluid;
        for (p_in, t_in, p_out) in [(0.993e5, 288.15, 1.8e6), (1.7e6, 1650.0, 5.4e5)] {
            let h_in = fluid.enthalpy_pt(p_in, t_in).unwrap();
            let x = [p_in, h_in, p_out];
            let f = |x: [f64; 3]| real_isentropic_dh(fluid, x[0], x[1], x[2]).unwrap();
            let (v, d) = real_isentropic_dh_with_partials(fluid, p_in, h_in, p_out).unwrap();
            assert_eq!(v.to_bits(), f(x).to_bits(), "{name}: value");
            assert_partials(&format!("{name} {p_in} → {p_out}"), &f, x, d, tol);
        }
    }
}

fn solve(backend: PropertyBackend) -> (SteadyResult, f64) {
    let mut cfg = model();
    set_real_fluid_backend(&mut cfg, backend);
    let t0 = Instant::now();
    let r = solve_steady(&cfg, SteadyOptions::default()).unwrap();
    (r, t0.elapsed().as_secs_f64())
}

#[test]
fn real_air_gas_turbine_balances_on_both_backends() {
    // The spool balances on the maps with real-fluid Air.  HEOS and the
    // tables agree to their interpolation error (≤ 1e-7 in T and ρ,
    // docs/dev/tabular-backend.md), passed through the network about 1:1:
    // bound 1e-6 relative on speed, flow and thrust.
    let (heos, _) = solve(PropertyBackend::Heos);
    let (tab, _) = solve(PropertyBackend::Tabular);
    for r in [&heos, &tab] {
        assert!(r.converged, "{:?}", r.warnings);
        let spool = &r.shafts.as_ref().unwrap()["spool"];
        assert!(spool.net_torque.abs() < 1e-8 * spool.member_torques["hpt"].abs());
    }
    let rel = |a: f64, b: f64| (a - b).abs() / a.abs().max(b.abs());
    let speed = |r: &SteadyResult| r.shafts.as_ref().unwrap()["spool"].speed;
    let thrust = |r: &SteadyResult| r.branches["nozzle"].nozzle.unwrap().thrust.unwrap();
    assert!(rel(speed(&heos), speed(&tab)) < 1e-6);
    assert!(rel(heos.branches["hpc"].mdot, tab.branches["hpc"].mdot) < 1e-6);
    assert!(rel(thrust(&heos), thrust(&tab)) < 1e-6);
}

#[test]
fn real_air_gas_turbine_solves_within_its_cost_budget() {
    // Measured on an Apple M-series release build, tabular backend: 78
    // Newton iterations over six network solves (the shaft secant takes
    // five speeds) and 4.8k (P, s) flashes, which the tables pass to HEOS;
    // 0.15 s with the tables built, 0.5 s cold.  Without the memo and the
    // analytic isentrope partials the solve took 70.9k flashes and 1.7 s:
    // each of the 17 finite-difference columns of every Jacobian re-ran the
    // nozzle's critical-flow search.  Flashes and Jacobians are
    // deterministic counts and are bounded with room; wall time is not and
    // is printed only.
    let _off = PerfOff;
    reset_solver_diagnostics();
    set_perf_enabled(true);
    let (r, wall) = solve(PropertyBackend::Tabular);
    let perf = get_perf_snapshot();
    set_perf_enabled(false);
    let d = get_solver_diagnostics().tabular;
    println!(
        "tabular: {wall:.3} s, residuals {} ({} in Jacobians), Jacobians {:?}, \
         table hits {}, HEOS fallbacks {:?}",
        perf.residual_calls,
        perf.residual_calls_in_jacobian,
        perf.jacobian_builds,
        d.table_hits,
        d.fallback_reasons(),
    );
    assert!(r.converged);
    assert!(
        perf.jacobian_builds.hybrid <= 100,
        "{:?}",
        perf.jacobian_builds
    );
    // The (P, s) flashes are the tables' `unsupportedInput` fallbacks.
    assert!(d.unsupported_input <= 7_000, "{}", d.unsupported_input);
}

struct PerfOff;
impl Drop for PerfOff {
    fn drop(&mut self) {
        set_perf_enabled(false);
    }
}
