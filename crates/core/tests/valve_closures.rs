//! Closed and blocking states of the regulator, the check valve and the valve.
//!
//! * `regulator` locks up (ṁ = 0) when its outlet is above the set point,
//!   reopens on the set point, and conserves mass across both states
//!   (OpenFLUME issue #86).
//! * `checkValve` passes the incompressible orifice flow CdA·√(2ρΔP) at any
//!   forward flow and blocks reverse flow with ΔP/R₀ (issue #87).
//! * `valve` and `dynamicCheckValve` with `leakage` λ leak at most the
//!   fraction λ of the open flow when closed, and a node isolated behind
//!   closed valves keeps a defined steady pressure (issue #88).
//!
//! The repro networks are the ones attached to the issues.

mod support;

use openflume_core::components::{
    BranchComponent, CheckValve, DropContext, DynamicCheckValve, Regulator, Valve, expansibility_y,
};
use openflume_core::dual::{Dual, derivative, variable};
use openflume_core::js_compat::js_min;
use openflume_core::math::DetMath;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady_json, transient_json};

/// Solver zero-flow threshold ṁ_0 \[kg/s\] (`solver::pressure_drop`).
const MDOT0: f64 = 1e-7;
/// Check-valve reverse-blocking resistance R₀ \[Pa/(kg/s)\].
const R_BLOCK: f64 = 1e11;

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

fn helium() -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": "Helium" } })
}

/// Hydrazine as an incompressible liquid (issue #88, ρ = 1003.7 kg/m³).
const RHO_N2H4: f64 = 1003.7;
fn hydrazine() -> Value {
    json!({ "model": "incompressible", "params": { "rho": RHO_N2H4, "mu": 0.000913, "cp": 3078.0 } })
}

mod regulator {
    use super::*;

    const P_SET: f64 = 2.0e6;
    const MAX_CDA: f64 = 3e-8;
    const RHO: f64 = 15.0;

    fn reg() -> Regulator {
        Regulator::new(P_SET, MAX_CDA)
    }

    /// The 0.5.2 residual, `P_down − softmin(P_set, P_up − ΔP_orifice)`, with
    /// the same operation order, for the regulating and wide-open states.
    fn residual_052(mdot: f64, rho: f64, p_up: f64, p_down: f64) -> f64 {
        let alpha = 100.0;
        let dp = (mdot * mdot.abs()) / (2.0 * rho * MAX_CDA * MAX_CDA);
        let (a, b) = (P_SET, p_up - dp);
        let m = js_min(a, b);
        let soft = m - ((-alpha * (a - m)).dexp() + (-alpha * (b - m)).dexp()).dln() / alpha;
        p_down - soft
    }

    #[test]
    fn regulating_and_wide_open_rows_are_bit_identical_to_0_5_2() {
        // Regulating: outlet at and below the set point, ample supply.
        for (mdot, p_up, p_down) in [
            (1e-4, 1e7, P_SET),
            (2e-4, 1e7, P_SET - 3.0),
            (5e-5, 3e6, P_SET + 0.01),
            // Wide open: the supply minus the orifice drop is below P_set.
            (1e-4, 2.05e6, 1.9e6),
            (3e-4, 1.5e6, 1.2e6),
        ] {
            assert_eq!(
                reg().residual(mdot, RHO, p_up, p_down).to_bits(),
                residual_052(mdot, RHO, p_up, p_down).to_bits(),
                "ṁ {mdot} p_up {p_up} p_down {p_down}"
            );
        }
    }

    #[test]
    fn locked_up_row_is_the_flow_with_the_open_valve_secant_slope() {
        // Outlet 0.1 MPa above the set point: the row reduces to P_set·ṁ/ṁ*,
        // ṁ* = maxCdA·√(2ρ P_set), on both sides of zero flow.
        let (p_in, p_out) = (1e7, 2.1e6);
        let mdot_star = MAX_CDA * (2.0 * RHO * P_SET).sqrt();
        let slope = P_SET / mdot_star;
        assert_eq!(reg().residual(0.0, RHO, p_in, p_out), 0.0);
        for mdot in [1e-9, 1e-7, 1e-6, -1e-9, -1e-6] {
            // The solver passes (upstream, downstream) in flow order.
            let (p_up, p_down) = if mdot >= 0.0 {
                (p_in, p_out)
            } else {
                (p_out, p_in)
            };
            let r = reg().residual(mdot, RHO, p_up, p_down);
            assert!(
                rel(r, slope * mdot) < 1e-9,
                "ṁ {mdot}: r {r} vs {}",
                slope * mdot
            );
        }
    }

    /// Issue #86 repro: a helium bottle at 10 MPa, a 2.0 MPa regulator, a
    /// 0.1 L line and an orifice to an ullage at 2.1 MPa.
    fn lockup(volume: f64, ullage: f64, orifice: f64, end: f64) -> Value {
        json!({
            "settings": { "mode": "transient", "dt": 0.1, "endTime": end, "timeStepping": "fixed",
                          "tolerance": 1e-6, "maxIterations": 100, "relaxation": 1 },
            "fluid": helium(),
            "nodes": [
                { "id": "bottle", "type": "internal", "pressure": 1e7, "temperature": 298.15, "volume": 0.067 },
                { "id": "regOut", "type": "internal", "pressure": P_SET, "temperature": 298.15, "volume": volume },
                { "id": "ullage", "type": "boundary", "pressure": ullage, "temperature": 298.15 }
            ],
            "branches": [
                { "id": "REG", "from": "bottle", "to": "regOut", "initialMdot": 0,
                  "component": { "type": "regulator", "setPressure": P_SET, "maxCdA": MAX_CDA } },
                { "id": "CKV", "from": "regOut", "to": "ullage", "initialMdot": 0,
                  "component": { "type": "orifice", "area": orifice, "cd": 1 } }
            ]
        })
    }

    #[test]
    fn issue_86_a_line_above_the_set_point_locks_the_regulator_up() {
        // 0.5.2: not converged, every step failing, regOut 2.000486e6 Pa and
        // CKV −2.2e-6 kg/s. Expected: ṁ_REG = 0 and the line at the ullage
        // pressure with no flow through the orifice.
        let r = transient_json(lockup(1e-4, 2.1e6, 3e-7, 5.0));
        assert!(r.converged);
        let p = *r.nodes["regOut"].pressure.last().unwrap();
        assert!((p - 2.1e6).abs() < 1.0, "regOut {p} Pa");
        for b in ["REG", "CKV"] {
            let m = *r.branches[b].mdot.last().unwrap();
            assert!(m.abs() < 1e-12, "{b} ṁ {m} kg/s");
        }
    }

    #[test]
    fn a_locked_regulator_reopens_on_the_set_point_and_conserves_mass() {
        // 1 L line from 2.1 MPa into a 1.5 MPa ullage: locked while the line
        // drains, then regulating at P_set.
        let mut v = lockup(1e-3, 1.5e6, 3e-8, 20.0);
        v["nodes"][1]["pressure"] = json!(2.1e6);
        let r = transient_json(v);
        assert!(r.converged);
        let p = &r.nodes["regOut"].pressure;
        let m_reg = &r.branches["REG"].mdot;
        let locked = (1..r.times.len())
            .take_while(|&k| p[k] > P_SET + 1.0)
            .count();
        assert!(locked >= 5, "locked for {locked} steps");
        assert!(m_reg[1..=locked].iter().all(|m| m.abs() < 1e-12));
        let last = r.times.len() - 1;
        assert!((p[last] - P_SET).abs() < 1.0, "regOut {} Pa", p[last]);
        assert!(m_reg[last] > 4e-5, "REG ṁ {}", m_reg[last]);
        // Bottle mass balance (implicit Euler): V(ρ₀ − ρ_N) = Σ ṁ_REG,k dt.
        let rho = &r.nodes["bottle"].density;
        let lost = 0.067 * (rho[0] - rho[last]);
        let passed: f64 = m_reg[1..].iter().map(|m| m * 0.1).sum();
        assert!(
            rel(passed, lost) < 1e-5,
            "passed {passed} kg vs lost {lost} kg"
        );
    }
}

mod check_valve {
    use super::*;

    const CDA: f64 = 3.0738e-7;

    /// Issue #87 repro: a check valve and an orifice of the same CdA side by
    /// side across the MESSENGER fuel check-valve drop, 1956732 → 1901574 Pa.
    #[test]
    fn issue_87_forward_flow_is_the_orifice_flow_of_the_same_cda() {
        let (p_up, p_dn) = (1956732.0, 1901574.0);
        let r = steady_json(json!({
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 1 },
            "fluid": helium(),
            "nodes": [
                { "id": "up", "type": "boundary", "pressure": p_up, "temperature": 298.15 },
                { "id": "dnCkv", "type": "boundary", "pressure": p_dn, "temperature": 298.15 },
                { "id": "dnOrf", "type": "boundary", "pressure": p_dn, "temperature": 298.15 },
                { "id": "up2", "type": "boundary", "pressure": p_up, "temperature": 298.15 }
            ],
            "branches": [
                { "id": "CKV", "from": "up", "to": "dnCkv", "initialMdot": 0.00018,
                  "component": { "type": "checkValve", "area": CDA, "cd": 1 } },
                { "id": "ORF", "from": "up2", "to": "dnOrf", "initialMdot": 0.00018,
                  "component": { "type": "orifice", "area": CDA, "cd": 1 } }
            ]
        }));
        assert!(r.converged);
        let ckv = r.branches["CKV"].mdot;
        let orf = r.branches["ORF"].mdot;
        // 0.5.2: 1.1043e-6 kg/s, 0.62 % of the orifice.
        // Incompressible orifice equation at the upstream density.
        let rho = r.nodes["up"].density;
        let expected = CDA * (2.0 * rho * (p_up - p_dn)).sqrt();
        assert!(rel(ckv, expected) < 1e-9, "{ckv} vs {expected} kg/s");
        // The orifice applies the expansibility factor Y(r, κ) of an ideal
        // gas (`expansibility_y`), the check valve does not. Helium has
        // κ = 5/3 to within 0.1 % at 2 MPa and 298 K, so the two agree to
        // 1e-3 once the check valve flow carries Y.
        let y = expansibility_y(p_dn / p_up, Some(5.0 / 3.0));
        assert!(
            rel(ckv * y, orf) < 1e-3,
            "CKV·Y {} vs ORF {orf} kg/s",
            ckv * y
        );
    }

    #[test]
    fn reverse_flow_leaks_the_drop_over_the_blocking_resistance() {
        // ΔP = Cṁ|ṁ| + R₀ṁ, with Cṁ² ≪ R₀|ṁ| at these flows: ṁ = −ΔP/R₀.
        let dp = 55158.0;
        let r = steady_json(json!({
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
            "fluid": hydrazine(),
            "nodes": [
                { "id": "a", "type": "boundary", "pressure": 1.9e6, "temperature": 298.15 },
                { "id": "b", "type": "boundary", "pressure": 1.9e6 + dp, "temperature": 298.15 }
            ],
            "branches": [{ "id": "c", "from": "a", "to": "b", "initialMdot": 1e-4,
                           "component": { "type": "checkValve", "area": CDA, "cd": 1 } }]
        }));
        assert!(r.converged);
        let m = r.branches["c"].mdot;
        let c = 1.0 / (2.0 * RHO_N2H4 * CDA * CDA);
        let expected = -dp / R_BLOCK;
        assert!(rel(m, expected) < 1e-4, "{m} vs {expected} kg/s");
        assert!(rel(c * m * m.abs() + R_BLOCK * m, -dp) < 1e-9);
    }

    #[test]
    fn the_drop_is_continuous_and_increasing_through_zero_flow() {
        let cv = CheckValve::new(CDA, 1.0);
        let ctx = DropContext::default();
        let dp = |m: f64| cv.pressure_drop(m, 3.0, 2e-5, &ctx).unwrap();
        assert_eq!(dp(0.0), 0.0);
        // Continuous at ±ṁ_0, where the forward secant meets the square law.
        let below = dp(MDOT0 * (1.0 - 1e-12));
        assert!(rel(below, dp(MDOT0)) < 1e-11);
        let mut prev = f64::NEG_INFINITY;
        for k in -400..=400 {
            let m = f64::from(k) * 2.5e-9;
            let v = dp(m);
            assert!(v > prev, "ΔP not increasing at ṁ = {m}");
            prev = v;
        }
    }

    #[test]
    fn the_dual_derivative_matches_finite_differences_on_every_branch() {
        let cv = CheckValve::new(CDA, 1.0);
        let ctx = DropContext::default();
        for m in [5e-8, 2e-7, 1.8e-4, -5e-8, -1.8e-4] {
            let d = derivative(
                cv.pressure_drop_dual(variable(m), Dual::from(3.0), Dual::from(2e-5), &ctx)
                    .unwrap(),
            );
            let h = m.abs() * 1e-6;
            let fd = (cv.pressure_drop(m + h, 3.0, 2e-5, &ctx).unwrap()
                - cv.pressure_drop(m - h, 3.0, 2e-5, &ctx).unwrap())
                / (2.0 * h);
            assert!(rel(d, fd) < 1e-6, "ṁ {m}: AD {d} vs FD {fd}");
        }
    }
}

mod valve_leakage {
    use super::*;

    const P_MANIFOLD: f64 = 1822974.0;

    /// Issue #88 repro: closed valves of CdA 1e-6 and 1e-8 m² from the
    /// MESSENGER fuel manifold pressure to vacuum, with an optional leakage.
    fn closed(leakage: Option<f64>) -> (f64, f64) {
        let comp = |area: f64| {
            let mut c = json!({ "type": "valve", "area": area, "cd": 1, "position": 0 });
            if let Some(l) = leakage {
                c["leakage"] = json!(l);
            }
            c
        };
        let r = steady_json(json!({
            "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 1 },
            "fluid": hydrazine(),
            "nodes": [
                { "id": "manifold", "type": "boundary", "pressure": P_MANIFOLD, "temperature": 298.15 },
                { "id": "exit", "type": "boundary", "pressure": 0, "temperature": 298.15 },
                { "id": "manifold2", "type": "boundary", "pressure": P_MANIFOLD, "temperature": 298.15 },
                { "id": "exit2", "type": "boundary", "pressure": 0, "temperature": 298.15 }
            ],
            "branches": [
                { "id": "closedBig", "from": "manifold", "to": "exit", "initialMdot": 0, "component": comp(1e-6) },
                { "id": "closedSmall", "from": "manifold2", "to": "exit2", "initialMdot": 0, "component": comp(1e-8) }
            ]
        }));
        assert!(r.converged);
        (r.branches["closedBig"].mdot, r.branches["closedSmall"].mdot)
    }

    fn open_flow(cda: f64) -> f64 {
        cda * (2.0 * RHO_N2H4 * P_MANIFOLD).sqrt()
    }

    #[test]
    fn issue_88_without_leakage_the_absolute_floor_is_kept() {
        // The documented default: 1e-9 m² for every valve size,
        // 6.0493e-5 kg/s for both.
        let (big, small) = closed(None);
        assert!(rel(big, open_flow(1e-9)) < 1e-9);
        assert!(rel(small, open_flow(1e-9)) < 1e-9);
    }

    #[test]
    fn issue_88_with_leakage_a_closed_valve_leaks_its_own_fraction() {
        let l = 1e-4;
        let (big, small) = closed(Some(l));
        // Above ṁ_0 the leak is λ × the open flow: 6.0493e-6 kg/s.
        assert!(rel(big, l * open_flow(1e-6)) < 1e-9, "big {big}");
        // Below ṁ_0 the solver's secant, ṁ = 2ρ(λCdA)²ΔP/ṁ_0, leaks less
        // than λ × the open flow (6.05e-8 kg/s): 3.659e-8 kg/s.
        let secant = 2.0 * RHO_N2H4 * (l * 1e-8).dpowi(2) * P_MANIFOLD / MDOT0;
        assert!(rel(small, secant) < 1e-9, "small {small} vs {secant}");
        assert!(small < l * open_flow(1e-8));
    }

    #[test]
    fn a_small_open_position_passes_a_proportional_flow() {
        let run = |pos: f64| {
            let c = Valve::new(1e-6, 1.0, pos, None).with_leakage(Some(1e-6));
            let ctx = DropContext::default();
            // Root of ΔP(ṁ) = P_manifold by the closed form of the square law.
            let dp1 = c.pressure_drop(1.0, RHO_N2H4, 1e-3, &ctx).unwrap();
            (P_MANIFOLD / dp1).sqrt()
        };
        for pos in [1e-3, 1e-2, 0.5] {
            assert!(rel(run(pos), pos * run(1.0)) < 1e-12, "position {pos}");
        }
        assert!(rel(run(0.0), 1e-6 * run(1.0)) < 1e-12);
    }

    #[test]
    fn a_node_isolated_behind_closed_valves_keeps_a_steady_pressure() {
        // Two equal closed valves in series: the same leak area and density
        // on both, so the node sits at the mean of the boundary pressures.
        for l in [1e-4, 1e-9, 1e-12] {
            let v = |from: &str, to: &str| {
                json!({ "id": format!("{from}{to}"), "from": from, "to": to, "initialMdot": 0,
                        "component": { "type": "valve", "area": 1e-6, "cd": 1, "position": 0, "leakage": l } })
            };
            let r = steady_json(json!({
                "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200 },
                "fluid": hydrazine(),
                "nodes": [
                    { "id": "a", "type": "boundary", "pressure": 2e6, "temperature": 298.15 },
                    { "id": "m", "type": "internal", "pressure": 5e5, "temperature": 298.15, "volume": 1e-3 },
                    { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 298.15 }
                ],
                "branches": [v("a", "m"), v("m", "b")]
            }));
            assert!(r.converged, "λ {l}");
            let p = r.nodes["m"].pressure;
            assert!(rel(p, 1.05e6) < 1e-9, "λ {l}: node at {p} Pa");
        }
    }

    #[test]
    fn a_seated_dynamic_check_valve_uses_the_same_floor() {
        let dcv = |l: Option<f64>| {
            DynamicCheckValve::new(1e-6, 1.0, 0.05, 5000.0, 50.0, 5.0, 0.005, None, 0.0)
                .with_leakage(l)
        };
        let ctx = DropContext::default();
        for l in [None, Some(1e-6)] {
            let valve = Valve::new(1e-6, 1.0, 0.0, None).with_leakage(l);
            let a = dcv(l).pressure_drop(1e-5, RHO_N2H4, 1e-3, &ctx).unwrap();
            let b = valve.pressure_drop(1e-5, RHO_N2H4, 1e-3, &ctx).unwrap();
            assert_eq!(a.to_bits(), b.to_bits(), "leakage {l:?}");
        }
    }

    #[test]
    fn the_leaky_closed_valve_jacobian_matches_finite_differences() {
        // Flows of 1 kg/s keep the truncation error of the solver's one-sided
        // FD step (max(1e-6·|ṁ|, 1e-6) kg/s) on a square law, h/(2ṁ), below
        // the 1e-5 bar.
        let v = json!({
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-8,
                          "maxIterations": 100 },
            "fluid": hydrazine(),
            "nodes": [
                { "id": "a", "type": "boundary", "pressure": 2e6, "temperature": 298.15 },
                { "id": "m", "type": "internal", "pressure": 1e6, "temperature": 298.15, "volume": 1e-3 },
                { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 298.15 }
            ],
            "branches": [
                { "id": "v", "from": "a", "to": "m", "initialMdot": 1.0,
                  "component": { "type": "valve", "area": 1e-3, "cd": 1, "position": 0, "leakage": 1e-2 } },
                { "id": "c", "from": "m", "to": "b", "initialMdot": 1.0,
                  "component": { "type": "checkValve", "area": 1e-3, "cd": 1 } }
            ]
        });
        let config = cfg(v);
        let ctx = build_solver_context(&config).unwrap();
        let state = create_initial_state(&ctx, &config).unwrap();
        let p = probe_jacobians(
            &ctx,
            &state,
            ProbeOptions {
                dt: Some(0.01),
                t: Some(0.01),
                prev_state: Some(&state),
            },
            None,
        )
        .unwrap();
        let (hybrid, fd) = (p.hybrid.to_rows(), p.fd.to_rows());
        for (i, (h, f)) in hybrid.iter().zip(&fd).enumerate() {
            let scale = h.iter().chain(f).fold(0.0_f64, |m, x| m.max(x.abs()));
            for k in 0..h.len() {
                assert!(
                    (h[k] - f[k]).abs() <= 1e-5 * scale.max(1e-12),
                    "row {i} col {k}: analytic {} vs fd {}",
                    h[k],
                    f[k]
                );
            }
        }
    }

    #[test]
    fn validation_keeps_leakage_inside_the_open_unit_interval() {
        let model = |l: f64| {
            json!({
                "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 100 },
                "fluid": hydrazine(),
                "nodes": [
                    { "id": "a", "type": "boundary", "pressure": 2e6, "temperature": 298.15 },
                    { "id": "b", "type": "boundary", "pressure": 1e5, "temperature": 298.15 }
                ],
                "branches": [{ "id": "v", "from": "a", "to": "b",
                    "component": { "type": "valve", "area": 1e-6, "cd": 1, "position": 0, "leakage": l } }]
            })
        };
        for bad in [0.0, 1.0, -1e-6] {
            let errors = validate_network(&cfg(model(bad)));
            assert!(
                errors.iter().any(|e| e.contains("leakage")),
                "leakage {bad}: {errors:?}"
            );
        }
        assert!(validate_network(&cfg(model(1e-6))).is_empty());
    }

    /// The readiness and CLI warning for a valve without `leakage` whose
    /// 1e-9 m² floor passes more than 1e-4 of its open flow (ANSI/FCI 70-2
    /// Class IV).  On the issue #88 repro the two closed valves leak 0.1 %
    /// and 10 % of their open flow (6.0493e-5 kg/s against 6.0493e-2 and
    /// 6.0493e-4 kg/s).
    mod floor_warning {
        use super::*;
        use openflume_core::model_advisor::{
            ReadinessStatus, ReadinessTargetKind, assess_model_readiness,
        };
        use openflume_core::validate::ValidationIssue;
        use openflume_core::validate::valves::{LEAKAGE_WARNING_FRACTION, valve_leakage_warnings};

        fn network(branches: Value) -> openflume_core::schema::NetworkConfig {
            cfg(json!({
                "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 200, "relaxation": 1 },
                "fluid": hydrazine(),
                "nodes": [
                    { "id": "manifold", "type": "boundary", "pressure": P_MANIFOLD, "temperature": 298.15 },
                    { "id": "exit", "type": "boundary", "pressure": 0, "temperature": 298.15 }
                ],
                "branches": branches
            }))
        }

        fn valve(id: &str, area: Value, extra: Value) -> Value {
            let mut c = json!({ "type": "valve", "area": area, "cd": 1, "position": 0 });
            for (k, v) in extra.as_object().unwrap() {
                c[k] = v.clone();
            }
            json!({ "id": id, "from": "manifold", "to": "exit", "initialMdot": 0, "component": c })
        }

        fn warned(config: &openflume_core::schema::NetworkConfig) -> Vec<(String, String)> {
            valve_leakage_warnings(config)
                .into_iter()
                .map(|w| match w {
                    ValidationIssue::ValveFloorLeaks { branch, leak, .. } => {
                        (branch.to_string(), leak)
                    }
                    other => panic!("unexpected {other}"),
                })
                .collect()
        }

        #[test]
        fn issue_88_fires_on_the_small_valves_with_the_leak_the_solver_gives() {
            let config = network(json!([
                valve("closedBig", json!(1e-6), json!({})),
                valve("closedSmall", json!(1e-8), json!({}))
            ]));
            assert_eq!(
                warned(&config),
                [
                    ("closedBig".into(), "0.1 %".into()),
                    ("closedSmall".into(), "10 %".into())
                ]
            );
            // The stated fraction is the solved closed flow over the
            // orifice open flow CdA·√(2ρΔP) of the same valve.
            let (big, small) = closed(None);
            assert!(rel(big / open_flow(1e-6), 1e-3) < 1e-9, "big {big}");
            assert!(rel(small / open_flow(1e-8), 1e-1) < 1e-9, "small {small}");
            assert_eq!(
                valve_leakage_warnings(&config)[0].to_string(),
                "Valve closedBig has no leakage, so closed it keeps a flow-area floor of 1e-9 m² and passes 0.1 % of its open flow. Set leakage to the closed-valve leak as a fraction of the open flow, from the seat leakage class or vendor data"
            );
        }

        #[test]
        fn does_not_fire_on_a_large_valve_or_at_the_class_iv_limit() {
            // CdA 1e-4 m²: the floor is 1e-5 of the open flow.  CdA 1e-5 m²:
            // exactly the 1e-4 limit, which is not above it.
            assert_eq!(1e-9 / 1e-5, LEAKAGE_WARNING_FRACTION);
            let config = network(json!([
                valve("large", json!(1e-4), json!({})),
                valve("limit", json!(1e-5), json!({}))
            ]));
            assert!(warned(&config).is_empty());
        }

        #[test]
        fn does_not_fire_when_leakage_is_set() {
            let config = network(json!([valve("v", json!(1e-8), json!({ "leakage": 1e-2 }))]));
            assert!(warned(&config).is_empty());
        }

        #[test]
        fn fires_on_a_seated_dynamic_check_valve_and_a_formula_bound_area() {
            let dcv = json!({ "id": "dcv", "from": "manifold", "to": "exit", "initialMdot": 0,
                "component": { "type": "dynamicCheckValve", "area": 2e-7, "cd": 0.5, "mass": 0.05,
                               "springRate": 5000, "preload": 50, "damping": 5, "stroke": 0.005 } });
            let config = network(json!([
                dcv,
                valve("bound", json!({ "expr": "branch('dcv').area" }), json!({}))
            ]));
            assert!(
                validate_network(&config).is_empty(),
                "{:?}",
                validate_network(&config)
            );
            // 1e-9 / (0.5 · 2e-7) = 1 %; 1e-9 / 2e-7 = 0.5 %.
            assert_eq!(
                warned(&config),
                [
                    ("dcv".into(), "1 %".into()),
                    ("bound".into(), "0.5 %".into())
                ]
            );
            assert!(
                valve_leakage_warnings(&config)[0]
                    .to_string()
                    .starts_with("Dynamic check valve dcv has no leakage")
            );
        }

        /// Only a valve that can reach position 0 sees its floor.  Every
        /// valve here has CdA 1e-6 m², a 0.1 % floor leak.
        #[test]
        fn fires_only_on_a_valve_that_can_close() {
            let small = json!(1e-6);
            let cases = [
                ("always open", json!({ "position": 1 }), false),
                ("partly open", json!({ "position": 0.3 }), false),
                ("closed", json!({ "position": 0 }), true),
                (
                    "formula closed",
                    json!({ "position": { "expr": "1 - 1" } }),
                    true,
                ),
                (
                    "formula open",
                    json!({ "position": { "expr": "0.5 + 0.5" } }),
                    false,
                ),
                (
                    "schedule closes",
                    json!({ "position": 1, "positionSchedule": [[0, 1], [0.1, 1], [0.12, 0]] }),
                    true,
                ),
                (
                    "schedule stays open",
                    json!({ "position": 1, "positionSchedule": [[0, 1], [1, 0.05]] }),
                    false,
                ),
            ];
            for (name, extra, fires) in cases {
                let config = network(json!([valve("v", small.clone(), extra)]));
                assert!(
                    validate_network(&config).is_empty(),
                    "{name}: {:?}",
                    validate_network(&config)
                );
                assert_eq!(!warned(&config).is_empty(), fires, "{name}");
            }
        }

        /// A `valvePosition` controller closes an open valve unless its
        /// `limits.min` is above 0 (the runtime clamps to [0, 1]), the rule
        /// of the pumpSpeed locked-rotor warning.
        #[test]
        fn fires_on_an_open_valve_a_controller_can_close() {
            let controlled = |limits: Value| {
                let mut c = json!({ "id": "act", "type": "register", "register": "cmd",
                                    "output": { "kind": "valvePosition", "id": "v" } });
                if !limits.is_null() {
                    c["limits"] = limits;
                }
                cfg(json!({
                    "settings": { "mode": "transient", "dt": 0.1, "endTime": 0.2, "tolerance": 1e-6, "maxIterations": 100 },
                    "fluid": hydrazine(),
                    "registers": { "cmd": 1 },
                    "controllers": [c],
                    "nodes": [
                        { "id": "manifold", "type": "boundary", "pressure": P_MANIFOLD, "temperature": 298.15 },
                        { "id": "exit", "type": "boundary", "pressure": 0, "temperature": 298.15 }
                    ],
                    "branches": [valve("v", json!(1e-6), json!({ "position": 1 }))]
                }))
            };
            for (limits, fires) in [
                (Value::Null, true),
                (json!({ "min": 0, "max": 1 }), true),
                (json!({ "min": 0.01, "max": 1 }), false),
            ] {
                let config = controlled(limits.clone());
                assert!(
                    validate_network(&config).is_empty(),
                    "{limits}: {:?}",
                    validate_network(&config)
                );
                assert_eq!(!warned(&config).is_empty(), fires, "limits {limits}");
            }
        }

        #[test]
        fn the_readiness_checklist_warns_and_targets_the_valves() {
            let config = network(json!([
                valve("closedBig", json!(1e-6), json!({})),
                valve("large", json!(1e-4), json!({}))
            ]));
            let check = assess_model_readiness(&config)
                .into_iter()
                .find(|c| c.id == "valve-leakage")
                .unwrap();
            assert_eq!(check.status, ReadinessStatus::Warning);
            let targets = check.targets.unwrap();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].kind, ReadinessTargetKind::Branch);
            assert_eq!(targets[0].id, "closedBig");
            assert!(check.detail.starts_with("Valve closedBig has no leakage"));
        }
    }
}
