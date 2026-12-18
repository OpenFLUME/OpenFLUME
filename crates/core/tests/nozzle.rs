//! Converging–diverging nozzle: ideal-rocket relations, back-pressure
//! regimes, CEA cross-check, network steady/transient and the analytic
//! Jacobian.
//!
//! References:
//! * Sutton & Biblarz, *Rocket Propulsion Elements*, 9th ed., Wiley 2017,
//!   ch. 3 (ideal rocket).
//! * Ames Research Staff, "Equations, Tables, and Charts for Compressible
//!   Flow", NACA Report 1135, 1953 (isentropic table, γ = 1.4).
//! * NASA CEA, Python package `cea` 3.3.2 (`RocketSolver`, frozen at the
//!   chamber, `n_frz = 1`), run for this test with the inputs given below.

mod support;

use openflume_core::components::nozzle::{
    area_ratio_at_mach, mach_at_area_ratio, pressure_ratio_at_mach,
};
use openflume_core::components::{IdealChamber, Nozzle};
use openflume_core::math::DetMath;
use openflume_core::schema::NozzleRegime;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use serde_json::{Value, json};
use support::solve::{cfg, steady_json, transient_json};

const R_N2: f64 = 296.8;
const T0: f64 = 300.0;
const P0: f64 = 1.0e6;
const AT: f64 = 1.0e-6;

fn chamber() -> IdealChamber {
    IdealChamber {
        t0: T0,
        gamma: 1.4,
        r: R_N2,
    }
}

#[test]
fn isentropic_relations_match_naca_1135() {
    // NACA 1135, γ = 1.4, M = 3: A/A* = 4.2346, p/p₀ = 0.02722 (table
    // precision, 4–5 significant figures).
    assert!((area_ratio_at_mach(1.4, 3.0) - 4.2346).abs() < 1e-4);
    assert!((pressure_ratio_at_mach(1.4, 3.0) - 0.02722).abs() < 1e-5);
    assert!((mach_at_area_ratio(1.4, 4.2346, true) - 3.0).abs() < 1e-4);
    // Subsonic branch, NACA 1135: M = 0.5 → A/A* = 1.3398.
    assert!((mach_at_area_ratio(1.4, 1.3398, false) - 0.5).abs() < 1e-4);
}

#[test]
fn ideal_rocket_hand_calculation() {
    // γ = 1.4, ε = 25 has the exact root M_e = 5:
    // (1/5)[(2/2.4)(1 + 0.2·25)]³ = (1/5)·5³ = 25.
    // ṁ* = A_t p₀ Γ/√(R T₀), Γ = √1.4 (1/1.2)³ = 0.684731;
    // p_e/p₀ = 6^(−3.5); u_e = √(7 R T₀ (1 − 1/6)) = 720.694 m/s.
    let nozzle = Nozzle::new(AT, 25.0, 1.0, 1.0);
    let op = nozzle.ideal_operating_point(&chamber(), P0, 1.0);
    let gamma_fn = 1.4_f64.sqrt() * (1.0_f64 / 1.2).dpowi(3);
    let mdot = AT * P0 * gamma_fn / (R_N2 * T0).sqrt();
    let pe = P0 / 6.0_f64.dpowf(3.5);
    let ue = (7.0 * R_N2 * T0 * 5.0 / 6.0).sqrt();
    let thrust = mdot * ue + (pe - 1.0) * 25.0 * AT;
    assert!((op.mdot / mdot - 1.0).abs() < 1e-12, "mdot {}", op.mdot);
    assert!((op.exit_mach.unwrap() - 5.0).abs() < 1e-10);
    assert!((op.exit_pressure / pe - 1.0).abs() < 1e-9);
    assert!((op.exit_velocity / ue - 1.0).abs() < 1e-9);
    assert!((op.thrust / thrust - 1.0).abs() < 1e-9, "F {}", op.thrust);
    assert_eq!(op.regime, NozzleRegime::UnderExpanded);
    // Isp = F/(ṁ g₀) = 75.589 s.
    assert!((op.specific_impulse() - 75.589).abs() < 1e-3);
}

#[test]
fn back_pressure_regimes() {
    let nozzle = Nozzle::new(AT, 25.0, 1.0, 1.0);
    let c = chamber();
    // p_c1 = 999.62 kPa (M_sub = 0.02316), p_c2 = 54.81 kPa (normal shock at
    // M = 5 on p_e = 1.890 kPa), from the module-doc relations.
    let op = nozzle.ideal_operating_point(&c, P0, 2.0e5);
    assert_eq!(op.regime, NozzleRegime::ShockInNozzle);
    assert!((op.p_c1 - 999_624.76).abs() < 0.1, "{}", op.p_c1);
    assert!((op.p_c2.unwrap() - 54_811.11).abs() < 0.1);
    assert_eq!(
        nozzle.ideal_operating_point(&c, P0, 3.0e4).regime,
        NozzleRegime::OverExpanded
    );
    // Above p_c1: subsonic, exit-limited flow below the choked value.
    let sub = nozzle.ideal_operating_point(&c, P0, 999_800.0);
    assert_eq!(sub.regime, NozzleRegime::Subsonic);
    let choked = nozzle.ideal_operating_point(&c, P0, 1.0).mdot;
    assert!(sub.mdot < choked && sub.mdot > 0.5 * choked);
    // Between p* and p_c1 the throat is choked.
    let mid = nozzle.ideal_operating_point(&c, P0, 9.0e5);
    assert_eq!(mid.mdot, choked);
}

/// CEA 3.3.2 frozen-at-chamber rocket results (m/s, bar) for two cases, and
/// the constant-γ ideal gas run with CEA's chamber γ_s and molar mass.  The
/// gaps are the model-form difference of a constant γ against CEA's
/// temperature-dependent frozen cp: c* and u_e within 0.3 %, vacuum I_sp
/// within 1 %, exit Mach within 2 %, exit pressure within 7 % (CEA's γ rises
/// along the expansion, so its exit is colder and at lower pressure).
#[test]
fn ideal_gas_nozzle_against_cea_frozen() {
    struct Case {
        gamma: f64,
        mw: f64,
        t0: f64,
        eps: f64,
        cstar: f64,
        mach: f64,
        pe_bar: f64,
        isp_matched: f64,
        isp_vac: f64,
    }
    let cases = [
        // N₂ only, 800 K, Pc = 10 bar, supar = 4.
        Case {
            gamma: 1.35963,
            mw: 28.0134,
            t0: 800.0,
            eps: 4.0,
            cstar: 717.497,
            mach: 2.92208,
            pe_bar: 0.301332,
            isp_matched: 1033.45,
            isp_vac: 1119.93,
        },
        // O₂(L) 90.17 K / RP-1 298.15 K, O/F 2.3, Pc = 10 bar, supar = 10.
        Case {
            gamma: 1.2246,
            mw: 21.8435,
            t0: 3337.0,
            eps: 10.0,
            cstar: 1724.32,
            mach: 3.39238,
            pe_bar: 0.110301,
            isp_matched: 2774.05,
            isp_vac: 2964.24,
        },
    ];
    for c in cases {
        let ch = IdealChamber {
            t0: c.t0,
            gamma: c.gamma,
            r: 8314.462618 / c.mw,
        };
        let nozzle = Nozzle::new(1.0e-3, c.eps, 1.0, 1.0);
        let vac = nozzle.ideal_operating_point(&ch, P0, 1e-3);
        let cstar = P0 * 1.0e-3 / vac.mdot;
        let rel = |a: f64, b: f64| (a / b - 1.0).abs();
        assert!(rel(cstar, c.cstar) < 3e-3, "c* {cstar} vs {}", c.cstar);
        assert!(rel(vac.exit_velocity, c.isp_matched) < 3e-3);
        let isp_vac = vac.thrust / vac.mdot;
        assert!(rel(isp_vac, c.isp_vac) < 1e-2, "Ivac {isp_vac}");
        assert!(rel(vac.exit_mach.unwrap(), c.mach) < 2e-2);
        assert!(rel(vac.exit_pressure, c.pe_bar * 1e5) < 7e-2);
    }
}

fn cold_gas(mode: &str, pb: f64) -> Value {
    json!({
        "settings": { "mode": mode, "dt": 0.5, "endTime": 20.0, "tolerance": 1e-9, "maxIterations": 200, "timeStepping": "fixed" },
        "fluid": { "model": "idealGas", "params": { "R": R_N2, "gamma": 1.4, "mu": 1.8e-5, "cp": 1038.8 } },
        "nodes": [
            { "id": "tank", "type": if mode == "steady" { "boundary" } else { "internal" },
              "pressure": P0, "temperature": T0, "volume": 1.0e-3 },
            { "id": "space", "type": "boundary", "pressure": pb, "temperature": T0 }
        ],
        "branches": [
            { "id": "n", "from": "tank", "to": "space", "initialMdot": 2e-3,
              "component": { "type": "nozzle", "throatArea": AT, "areaRatio": 25.0 } }
        ]
    })
}

#[test]
fn steady_network_reports_thrust() {
    let r = steady_json(cold_gas("steady", 1.0));
    assert!(r.converged);
    let b = &r.branches["n"];
    let op = Nozzle::new(AT, 25.0, 1.0, 1.0).ideal_operating_point(&chamber(), P0, 1.0);
    assert!((b.mdot / op.mdot - 1.0).abs() < 1e-9, "mdot {}", b.mdot);
    let perf = b.nozzle.expect("nozzle performance");
    assert_eq!(perf.regime, NozzleRegime::UnderExpanded);
    assert!((perf.thrust.unwrap() / op.thrust - 1.0).abs() < 1e-8);
    assert!((perf.specific_impulse.unwrap() - 75.589).abs() < 1e-3);
    // c* = √(R T₀)/Γ = 435.78 m/s.
    let cstar = (R_N2 * T0).sqrt() / (1.4_f64.sqrt() * (1.0_f64 / 1.2).dpowi(3));
    assert!((perf.characteristic_velocity.unwrap() / cstar - 1.0).abs() < 1e-9);
    assert!((perf.exit_mach.unwrap() - 5.0).abs() < 1e-9);
}

#[test]
fn a_shock_inside_the_nozzle_reports_no_thrust() {
    let r = steady_json(cold_gas("steady", 2.0e5));
    assert!(r.converged);
    let perf = r.branches["n"].nozzle.expect("nozzle performance");
    assert_eq!(perf.regime, NozzleRegime::ShockInNozzle);
    assert!(perf.thrust.is_none() && perf.specific_impulse.is_none());
    let warnings = r.warnings.unwrap_or_default();
    assert!(
        warnings.iter().any(|w| w.contains("normal shock")),
        "{warnings:?}"
    );
}

#[test]
fn blowdown_thrust_decays_with_tank_pressure() {
    // Adiabatic ideal-gas blowdown of a 1 L tank: choked flow, so the
    // thrust follows the tank pressure, F/p₀ = C_F A_t (constant C_F while
    // the exit stays supersonic and T₀ is the tank temperature).
    let r = transient_json(cold_gas("transient", 1.0));
    assert!(r.converged);
    let hist = r.branches["n"].flow.nozzle.as_ref().expect("history");
    let p = &r.nodes["tank"].pressure;
    let f = &hist.thrust;
    assert_eq!(f.len(), r.times.len());
    // The t = 0 sample carries the warm-start flow (`initialMdot`), not a
    // solved one; the comparison starts at the first solved step.
    for k in 2..f.len() {
        assert!(f[k] < f[k - 1], "thrust rises at sample {k}");
    }
    assert!(f[f.len() - 1] < 0.5 * f[1]);
    // C_F = F/(p₀ A_t) at the vacuum back pressure, closed form γ = 1.4,
    // ε = 25: C_F = (ṁ u_e + p_e A_e)/(p₀ A_t), independent of p₀ and T₀
    // up to the 1 Pa ambient.
    let cf = |k: usize| f[k] / (p[k] * AT);
    assert!((cf(1) - cf(f.len() - 1)).abs() < 1e-3 * cf(1));
}

#[test]
fn nozzle_jacobian_is_analytic_and_matches_finite_differences() {
    let mut v = cold_gas("transient", 1.0);
    v["nodes"] = json!([
        { "id": "tank", "type": "boundary", "pressure": 2.0e6, "temperature": T0 },
        { "id": "plenum", "type": "internal", "pressure": 1.0e6, "temperature": T0, "volume": 1.0e-4 },
        { "id": "space", "type": "boundary", "pressure": 1.0, "temperature": T0 }
    ]);
    v["branches"] = json!([
        { "id": "feed", "from": "tank", "to": "plenum", "initialMdot": 2e-3,
          "component": { "type": "orifice", "area": 4e-6, "cd": 0.8 } },
        { "id": "n", "from": "plenum", "to": "space", "initialMdot": 2e-3,
          "component": { "type": "nozzle", "throatArea": AT, "areaRatio": 25.0 } }
    ]);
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
    let hybrid = p.hybrid.to_rows();
    let fd = p.fd.to_rows();
    let row = ctx.n_int + 1;
    // ∂/∂P_plenum and ∂/∂ṁ of the nozzle row: analytic vs forward FD, 1e-5
    // relative (FD truncation at the production step).
    for k in 0..hybrid[row].len() {
        let (a, b) = (hybrid[row][k], fd[row][k]);
        let tol = 1e-5 * a.abs().max(b.abs()).max(1e-12);
        assert!((a - b).abs() <= tol, "col {k}: analytic {a} vs fd {b}");
    }
    // d ṁ*/d p₀ = ṁ*/p₀ (choked): the analytic entry is −ṁ*/p₀ exactly.
    let mdot_per_p = Nozzle::new(AT, 25.0, 1.0, 1.0).ideal_mass_flow(&chamber(), 1.0, 1e-6);
    assert!((hybrid[row][0] + mdot_per_p).abs() < 1e-12 * mdot_per_p.abs().max(1e-30) + 1e-20);
}
