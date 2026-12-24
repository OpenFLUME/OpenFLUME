//! Closed and blocking states of the regulator, the check valve and the valve.
//!
//! * `regulator` locks up (ṁ = 0) when its outlet is above the set point,
//!   reopens on the set point, and conserves mass across both states
//!   (OpenFLUME issue #86).
//! * `checkValve` passes the incompressible orifice flow CdA·√(2ρΔP) at any
//!   forward flow and blocks reverse flow with ΔP/R₀ (issue #87).
//! * `valve` and `dynamicCheckValve` pass no flow closed (position 0, a
//!   seated poppet), with `leakage` λ at most the fraction λ of the open
//!   flow, and a steady model whose closed valves cut nodes off from every
//!   boundary is refused (issue #88).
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
    fn issue_88_without_leakage_a_closed_valve_passes_no_flow() {
        // 0.5.2: 6.0493e-5 kg/s through both, the 1e-9 m² floor, 10 % of the
        // open flow of the small valve.  The row of a closed valve is ṁ = 0
        // and its column touches no internal node, so ṁ is 0 exactly.
        let (big, small) = closed(None);
        assert_eq!((big, small), (0.0, 0.0));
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
    fn a_seated_dynamic_check_valve_closes_like_a_closed_valve() {
        let dcv = |l: Option<f64>| {
            DynamicCheckValve::new(1e-6, 1.0, 0.05, 5000.0, 50.0, 5.0, 0.005, None, 0.0)
                .with_leakage(l)
        };
        let ctx = DropContext::default();
        for l in [None, Some(1e-6)] {
            let valve = Valve::new(1e-6, 1.0, 0.0, None).with_leakage(l);
            assert_eq!(dcv(l).closed(None), l.is_none(), "leakage {l:?}");
            assert_eq!(valve.closed(None), l.is_none(), "leakage {l:?}");
            let a = dcv(l).pressure_drop(1e-5, RHO_N2H4, 1e-3, &ctx).unwrap();
            let b = valve.pressure_drop(1e-5, RHO_N2H4, 1e-3, &ctx).unwrap();
            assert_eq!(a.to_bits(), b.to_bits(), "leakage {l:?}");
        }
        // Off the seat the poppet is open, however little.
        let mut open = dcv(None);
        open.x = 1e-12;
        assert!(!open.closed(None));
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
}

/// A `valve` at position 0 and a seated `dynamicCheckValve`, both without
/// `leakage`, close their momentum row with ṁ = 0 (issue #88).
mod valve_closed {
    use super::*;
    use openflume_core::solver::SolverError;
    use support::solve::{steady, try_steady, try_transient};

    const P_MANIFOLD: f64 = 1822974.0;

    fn closed_valve(id: &str, from: &str, to: &str) -> Value {
        json!({ "id": id, "from": from, "to": to,
                "component": { "type": "valve", "area": 1e-6, "cd": 1, "position": 0 } })
    }

    fn boundary(id: &str, p: f64) -> Value {
        json!({ "id": id, "type": "boundary", "pressure": p, "temperature": 298.15 })
    }

    fn transient_settings(end: f64) -> Value {
        json!({ "mode": "transient", "dt": 0.01, "endTime": end, "timeStepping": "fixed",
                "tolerance": 1e-8, "maxIterations": 100 })
    }

    #[test]
    fn a_closed_valve_between_two_boundaries_passes_no_flow_in_a_transient() {
        // A guess of 0.1 kg/s goes to 0 in the first Newton step: the row is
        // ṁ and the column touches no other row.  Without a guess a valve
        // shut at t = 0 starts from 0.
        let mut v = closed_valve("v", "a", "b");
        v["initialMdot"] = json!(0.1);
        let r = transient_json(json!({
            "settings": transient_settings(0.05),
            "fluid": hydrazine(),
            "nodes": [boundary("a", P_MANIFOLD), boundary("b", 0.0)],
            "branches": [v, closed_valve("w", "a", "b")]
        }));
        assert!(r.converged);
        let m = &r.branches["v"].mdot;
        assert_eq!(m.len(), 6);
        assert_eq!(m[0], 0.1);
        assert!(m[1..].iter().all(|m| *m == 0.0), "{m:?}");
        assert!(r.branches["w"].mdot.iter().all(|m| *m == 0.0));
        // ΔP of a closed valve is the endpoint difference.
        let dp = r.branches["v"].flow.d_p.as_ref().unwrap();
        assert!(dp[1..].iter().all(|d| *d == P_MANIFOLD), "{dp:?}");
    }

    fn isolated(mode: &str) -> Value {
        json!({
            "settings": { "mode": mode, "dt": 0.01, "endTime": 0.05, "timeStepping": "fixed",
                          "tolerance": 1e-8, "maxIterations": 100 },
            "fluid": hydrazine(),
            "nodes": [
                boundary("a", 2e6),
                { "id": "m", "type": "internal", "pressure": 5e5, "temperature": 298.15, "volume": 1e-3 },
                { "id": "n", "type": "internal", "pressure": 5e5, "temperature": 298.15, "volume": 1e-3 },
                boundary("b", 1e5)
            ],
            "branches": [
                closed_valve("v1", "a", "m"),
                { "id": "line", "from": "m", "to": "n",
                  "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 } },
                closed_valve("v2", "n", "b")
            ]
        })
    }

    const ISOLATED: &str = "Closed valves v1 and v2 cut nodes m and n off from every boundary, so a steady solve has no pressure for them. Open a valve, set its leakage, or solve a transient";

    #[test]
    fn a_steady_model_whose_closed_valves_cut_nodes_off_is_refused() {
        let config = cfg(isolated("steady"));
        assert_eq!(validate_network(&config), [ISOLATED]);
        match try_steady(&config) {
            Err(SolverError::InvalidModel { issues }) => {
                assert_eq!(issues.len(), 1);
                assert_eq!(issues[0].to_string(), ISOLATED);
            }
            other => panic!("{other:?}"),
        }
        // A transient model solved steady is validated in its own mode;
        // the steady solver refuses it on the built components.
        let transient = cfg(isolated("transient"));
        assert!(validate_network(&transient).is_empty());
        assert!(matches!(
            try_steady(&transient),
            Err(SolverError::InvalidModel { .. })
        ));
        // One closed valve leaves the line on the other boundary: ṁ = 0 and
        // the line at that boundary's pressure.
        let mut one = isolated("steady");
        one["branches"][0]["component"]["position"] = json!(1);
        let r = steady(&cfg(one));
        assert!(r.converged);
        assert_eq!(r.branches["v2"].mdot, 0.0);
        for node in ["m", "n"] {
            let p = r.nodes[node].pressure;
            assert!((p - 2e6).abs() < 1e-6, "{node} at {p} Pa");
        }
    }

    #[test]
    fn a_seated_dynamic_check_valve_cuts_nodes_off_in_a_steady_model() {
        let mut v = isolated("steady");
        v["branches"][2]["component"] = json!({ "type": "dynamicCheckValve", "area": 1e-6, "cd": 1,
            "mass": 0.05, "springRate": 5000, "preload": 50, "damping": 5, "stroke": 0.005 });
        v["branches"][0]["component"]["position"] = json!(1);
        v["branches"][0]["component"]["leakage"] = json!(1e-3);
        let config = cfg(v.clone());
        assert!(validate_network(&config).is_empty());
        // v1 open, the seated poppet closed: m and n sit at a.
        let r = steady(&config);
        assert_eq!(r.branches["v2"].mdot, 0.0);
        v["branches"][0]["component"]["position"] = json!(0);
        v["branches"][0]["component"]
            .as_object_mut()
            .unwrap()
            .remove("leakage");
        assert_eq!(
            validate_network(&cfg(v)),
            [
                "Closed valves v1 and v2 cut nodes m and n off from every boundary, so a steady solve has no pressure for them. Open a valve, set its leakage, or solve a transient"
            ]
        );
    }

    /// A tank sealed by two closed valves keeps its mass, and its internal
    /// energy rises by the heat input: m c_v (T − T₀) = Q t, ideal gas
    /// (R = 287, c_p = 1005 J/(kg·K)), at constant volume.  Backward Euler
    /// integrates the linear energy balance exactly, so both hold to
    /// rounding (bound 1e-12 relative).
    #[test]
    fn a_tank_sealed_by_closed_valves_conserves_its_mass_and_energy() {
        let (v, p0, t0, q) = (0.1, 1e6, 300.0, 100.0);
        let r = transient_json(json!({
            "settings": { "mode": "transient", "dt": 1.0, "endTime": 20.0, "timeStepping": "fixed",
                          "tolerance": 1e-8, "maxIterations": 100 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "nodes": [
                { "id": "hi", "type": "boundary", "pressure": 2e6, "temperature": 300 },
                { "id": "tank", "type": "internal", "pressure": p0, "temperature": t0, "volume": v, "heatInput": q },
                { "id": "lo", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [closed_valve("in", "hi", "tank"), closed_valve("out", "tank", "lo")]
        }));
        assert!(r.converged);
        let rho0 = p0 / (287.0 * t0);
        let m = rho0 * v;
        let tank = &r.nodes["tank"];
        for k in 0..r.times.len() {
            assert!(
                rel(tank.density[k], rho0) < 1e-12,
                "step {k}: ρ {}",
                tank.density[k]
            );
            let t = t0 + q * r.times[k] / (m * (1005.0 - 287.0));
            assert!(
                rel(tank.temperature[k], t) < 1e-12,
                "step {k}: T {} vs {t}",
                tank.temperature[k]
            );
            assert!(rel(tank.pressure[k], rho0 * 287.0 * t) < 1e-12, "step {k}");
            for b in ["in", "out"] {
                assert_eq!(r.branches[b].mdot[k], 0.0, "{b} step {k}");
            }
        }
    }

    /// A valve that closes on a schedule, stays shut and reopens: every step
    /// converges, the shut steps pass nothing, and the tank behind the
    /// valve drains through its orifice meanwhile.
    #[test]
    fn a_scheduled_valve_closes_through_position_0_and_reopens() {
        let r = transient_json(json!({
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.6, "timeStepping": "fixed",
                          "tolerance": 1e-8, "maxIterations": 100 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "nodes": [
                { "id": "supply", "type": "boundary", "pressure": 1e6, "temperature": 300 },
                { "id": "tank", "type": "internal", "pressure": 5e5, "temperature": 300, "volume": 1e-3 },
                { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [
                { "id": "v", "from": "supply", "to": "tank", "initialMdot": 0.01,
                  "component": { "type": "valve", "area": 1e-5, "cd": 0.6, "position": 1,
                                 "positionSchedule": [[0, 1], [0.1, 1], [0.2, 0], [0.4, 0], [0.5, 1]] } },
                { "id": "o", "from": "tank", "to": "out", "initialMdot": 0.01,
                  "component": { "type": "orifice", "area": 5e-6, "cd": 0.6 } }
            ]
        }));
        assert!(r.converged);
        let (t, m, p) = (&r.times, &r.branches["v"].mdot, &r.nodes["tank"].pressure);
        let shut: Vec<usize> = (1..t.len())
            .filter(|&k| t[k] >= 0.2 - 1e-9 && t[k] <= 0.4 + 1e-9)
            .collect();
        assert_eq!(shut.len(), 21);
        let open = m[10];
        assert!(open > 1e-3, "open flow {open}");
        for &k in &shut {
            // The column of ṁ touches the tank's mass row: zero to rounding.
            assert!(m[k].abs() <= 1e-15 * open, "t {}: ṁ {}", t[k], m[k]);
            assert!(p[k] < p[k - 1], "t {}: the tank drains", t[k]);
        }
        // Partly open on the ramps (t = 0.15 s, 0.45 s) and open again at
        // the end.
        assert!(m[15] > 0.0 && m[45] > 0.0);
        assert!(m[t.len() - 1] > 0.5 * open);
    }

    /// The analytic Jacobian of the closed row (∂/∂ṁ = 1, nothing else) and
    /// of a barely open valve against finite differences, same bound and
    /// FD step as the leaky case above.
    #[test]
    fn the_closed_and_barely_open_valve_jacobians_match_finite_differences() {
        for pos in [0.0, 1e-3] {
            let v = json!({
                "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-8,
                              "maxIterations": 100 },
                "fluid": hydrazine(),
                "nodes": [
                    boundary("a", 2e6),
                    { "id": "m", "type": "internal", "pressure": 1e6, "temperature": 298.15, "volume": 1e-3 },
                    boundary("b", 1e5)
                ],
                "branches": [
                    { "id": "v", "from": "a", "to": "m", "initialMdot": 1.0,
                      "component": { "type": "valve", "area": 1e-3, "cd": 1, "position": pos } },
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
                        "position {pos} row {i} col {k}: analytic {} vs fd {}",
                        h[k],
                        f[k]
                    );
                }
            }
            if pos == 0.0 {
                // Unknowns [P_m, ṁ_v, ṁ_c]; the valve row is the second.
                assert_eq!(hybrid[1], [0.0, 1.0, 0.0]);
            }
        }
    }

    /// A poppet held on its seat (cracking pressure 50 N / 1e-6 m² = 50 MPa
    /// above the 1.9 MPa available) passes nothing; a light spring
    /// (1e-3 N) cracks, opens and passes flow.
    #[test]
    fn a_seated_dynamic_check_valve_passes_no_flow_until_it_cracks() {
        let run = |preload: f64| {
            try_transient(&cfg(json!({
                "settings": transient_settings(0.2),
                "fluid": hydrazine(),
                "nodes": [
                    boundary("a", 2e6),
                    { "id": "m", "type": "internal", "pressure": 1e5, "temperature": 298.15, "volume": 1e-3 },
                    boundary("b", 1e5)
                ],
                "branches": [
                    { "id": "dcv", "from": "a", "to": "m",
                      "component": { "type": "dynamicCheckValve", "area": 1e-6, "cd": 1, "mass": 0.01,
                                     "springRate": 100, "preload": preload, "damping": 1, "stroke": 0.002 } },
                    { "id": "o", "from": "m", "to": "b",
                      "component": { "type": "orifice", "area": 1e-6, "cd": 1 } }
                ]
            })))
            .unwrap()
        };
        let held = run(50.0);
        assert!(held.converged);
        assert!(
            held.branches["dcv"].mdot[1..]
                .iter()
                .all(|m| *m == 0.0 || m.abs() < 1e-18)
        );
        let cracked = run(1e-3);
        assert!(cracked.converged);
        assert!(*cracked.branches["dcv"].mdot.last().unwrap() > 1e-3);
    }
}
