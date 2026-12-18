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
use openflume_core::fluids::ThermallyPerfectGas;
use openflume_core::fluids::nasa_species::{CO, CO2, H, H2, H2O, N2, O, O2, OH};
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

/// The two cases above re-run with the thermally perfect gas of the CEA
/// chamber composition (frozen, as CEA's frozen expansion is).  With cp(T)
/// along the expansion the constant-γ gaps close: exit pressure +6.6 % (N₂)
/// and +6.3 % (LOX/RP-1) become 0.0000 % and +0.0014 %, exit Mach −1.7 % and
/// −1.2 % become 0.0000 % and −0.0002 %.  Every quantity agrees with CEA to
/// the 6 significant figures CEA prints for N₂, and within 0.002 % for the
/// LOX/RP-1 products, whose composition omits CEA species below 1e-5 mole
/// fraction.
#[test]
fn thermally_perfect_nozzle_against_cea_frozen() {
    struct Case {
        gas: ThermallyPerfectGas,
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
            gas: ThermallyPerfectGas::from_mole_fractions(&[(N2, 1.0)]),
            t0: 800.0,
            eps: 4.0,
            cstar: 717.497,
            mach: 2.92208,
            pe_bar: 0.301332,
            isp_matched: 1033.45,
            isp_vac: 1119.93,
        },
        // O₂(L) 90.17 K / RP-1 298.15 K, O/F 2.3, Pc = 10 bar, supar = 10;
        // CEA chamber mole fractions (T0 = 3337.0 K; species above 1e-5).
        Case {
            gas: ThermallyPerfectGas::from_mole_fractions(&[
                (CO, 0.36446122),
                (CO2, 0.10913501),
                (H, 0.04437557),
                (H2, 0.12212833),
                (H2O, 0.29344452),
                (O, 0.00954607),
                (O2, 0.00889456),
                (OH, 0.04797736),
            ]),
            t0: 3336.9989622,
            eps: 10.0,
            cstar: 1724.32,
            mach: 3.39238,
            pe_bar: 0.110301,
            isp_matched: 2774.05,
            isp_vac: 2964.24,
        },
    ];
    for c in cases {
        let nozzle = Nozzle::new(1.0e-3, c.eps, 1.0, 1.0);
        let h0 = c.gas.enthalpy(c.t0);
        let vac = nozzle.real_operating_point(&c.gas, P0, h0, 1.0).unwrap();
        let cstar = P0 * 1.0e-3 / vac.mdot;
        let isp_vac =
            (vac.mdot * vac.exit_velocity + vac.exit_pressure * nozzle.exit_area()) / vac.mdot;
        let rel = |a: f64, b: f64| (a / b - 1.0).abs();
        assert!(rel(cstar, c.cstar) < 2e-5, "c* {cstar} vs {}", c.cstar);
        assert!(rel(vac.exit_velocity, c.isp_matched) < 2e-5);
        assert!(rel(isp_vac, c.isp_vac) < 2e-5, "Ivac {isp_vac}");
        assert!(rel(vac.exit_mach.unwrap(), c.mach) < 2e-5);
        assert!(
            rel(vac.exit_pressure, c.pe_bar * 1e5) < 2e-5,
            "pe {}",
            vac.exit_pressure
        );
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
    // The t = 0 sample has no solved flow (`initialMdot` is a guess), so
    // it reports the regime and no thrust.
    assert_eq!(hist.regime[0], NozzleRegime::UnderExpanded);
    assert!(f[0].is_nan() && hist.specific_impulse[0].is_nan());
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

fn plenum_network(kinetic_energy: bool) -> Value {
    let mut v = cold_gas("transient", 1.0);
    v["settings"]["kineticEnergy"] = json!(kinetic_energy);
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
    v
}

fn probe_nozzle_row(v: Value) -> (Vec<Vec<f64>>, Vec<Vec<f64>>, usize) {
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
    (p.hybrid.to_rows(), p.fd.to_rows(), ctx.n_int + 1)
}

#[test]
fn nozzle_jacobian_is_analytic_and_matches_finite_differences() {
    let (hybrid, fd, row) = probe_nozzle_row(plenum_network(false));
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

#[test]
fn nozzle_jacobian_on_the_coupled_enthalpy_path() {
    // `kineticEnergy` solves [P, ṁ, h]: the chamber T₀ = h/c_p follows the
    // iterate, and ṁ* ∝ 1/√T₀ gives the nozzle row ∂r/∂h = ṁ*/(2 T₀ c_p)
    // (r = ṁ − ṁ*), checked to 1e-9 relative.  The P and ṁ columns match
    // forward FD to 1e-5.  The production FD step on h is 1 % of h, and the
    // curvature of T₀^(−1/2) puts a 0.75 % truncation error on the FD h
    // column, held to 1 %.
    let (hybrid, fd, row) = probe_nozzle_row(plenum_network(true));
    let n = hybrid[row].len();
    for k in 0..n - 1 {
        let (a, b) = (hybrid[row][k], fd[row][k]);
        let tol = 1e-5 * a.abs().max(b.abs()).max(1e-12);
        assert!((a - b).abs() <= tol, "col {k}: analytic {a} vs fd {b}");
    }
    let mdot = Nozzle::new(AT, 25.0, 1.0, 1.0).ideal_mass_flow(&chamber(), 1.0e6, 1.0);
    let dh = mdot / (2.0 * T0 * 1038.8);
    let a = hybrid[row][n - 1];
    assert!((a / dh - 1.0).abs() < 1e-9, "∂r/∂h {a} vs {dh}");
    assert!((fd[row][n - 1] / a - 1.0).abs() < 1e-2);
}

#[test]
fn real_fluid_nitrogen_matches_the_ideal_gas_at_low_pressure() {
    // N₂ at 10 bar, 300 K is nearly ideal (Z ≈ 0.998), with γ = 1.40 and
    // R = 296.8 J/(kg·K): the HEOS isentrope and the closed form agree to
    // the real-gas departure, 1 % on ṁ and thrust at ε = 2 (exit ≈ 150 K,
    // 94 kPa, far from the dome).
    use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let h0 = n2.enthalpy(P0, T0).unwrap();
    let nozzle = Nozzle::new(AT, 2.0, 1.0, 1.0);
    let real = nozzle
        .real_operating_point(&n2 as &dyn FluidModel, P0, h0, 1.0e4)
        .unwrap();
    let ideal = nozzle.ideal_operating_point(&chamber(), P0, 1.0e4);
    let rel = |a: f64, b: f64| (a / b - 1.0).abs();
    assert!(
        rel(real.mdot, ideal.mdot) < 1e-2,
        "{} vs {}",
        real.mdot,
        ideal.mdot
    );
    assert!(
        rel(real.thrust, ideal.thrust) < 1e-2,
        "{} vs {}",
        real.thrust,
        ideal.thrust
    );
    assert!(rel(real.exit_mach.unwrap(), ideal.exit_mach.unwrap()) < 1e-2);
    assert_eq!(real.regime, NozzleRegime::UnderExpanded);
    assert!(real.exit_quality.is_none());
}

#[test]
fn real_fluid_network_reports_thrust() {
    // Ambient above the N₂ triple-point pressure (12.5 kPa), where the
    // boundary (P, T) flash is defined.
    let mut v = cold_gas("steady", 2.0e4);
    v["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } });
    v["branches"][0]["component"]["areaRatio"] = json!(2.0);
    let r = steady_json(v);
    assert!(r.converged);
    let perf = r.branches["n"].nozzle.expect("performance");
    let ideal = Nozzle::new(AT, 2.0, 1.0, 1.0).ideal_operating_point(&chamber(), P0, 2.0e4);
    assert!((perf.thrust.unwrap() / ideal.thrust - 1.0).abs() < 1e-2);
}

#[test]
fn nozzle_downstream_of_a_cea_reacting_junction() {
    // LOX/RP-1 injectors into a CEA-table reacting junction (as in the
    // shipped lox-rp-1-thruster-combustor example), with the nozzle as the
    // only outlet.  At convergence the emergent c* = p₀ A_t/ṁ equals the
    // ideal-gas c* of the junction's own product gas, √(R T₀)/Γ(γ), to the
    // solver tolerance.
    let at = std::f64::consts::PI * 0.02 * 0.02;
    let v = json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 400, "relaxation": 0.9, "kineticEnergy": true },
        "fluid": { "model": "idealGas", "params": { "R": 363.633, "gamma": 1.126691, "mu": 0.00010611, "cp": 3235.32 } },
        "fluids": {
            "gas": { "model": "idealGas", "params": { "R": 363.633, "gamma": 1.126691, "mu": 0.00010611, "cp": 3235.32 } },
            "lox": { "model": "incompressible", "params": { "rho": 1141, "mu": 0.000195, "cp": 1700 } },
            "rp1": { "model": "incompressible", "params": { "rho": 810, "mu": 0.0017, "cp": 2000 } }
        },
        "junctions": [{ "id": "comb", "node": "chamber",
            "inlets": [{ "branch": "loxInjector", "role": "oxidizer" }, { "branch": "fuelInjector", "role": "fuel" }],
            "model": { "type": "ceaTable", "propellants": "lox-rp1", "efficiency": 0.9409 }, "productFluid": "gas" }],
        "nodes": [
            { "id": "loxTank", "type": "boundary", "pressure": 1.3e6, "temperature": 90, "fluid": "lox" },
            { "id": "fuelTank", "type": "boundary", "pressure": 1.3e6, "temperature": 300, "fluid": "rp1" },
            { "id": "chamber", "type": "internal", "pressure": 9.9e5, "temperature": 3190, "fluid": "gas" },
            { "id": "ambient", "type": "boundary", "pressure": 101325, "temperature": 300, "fluid": "gas" }
        ],
        "branches": [
            { "id": "loxInjector", "from": "loxTank", "to": "chamber", "initialMdot": 0.55,
              "component": { "type": "orifice", "area": 3.21774e-5, "cd": 0.65 } },
            { "id": "fuelInjector", "from": "fuelTank", "to": "chamber", "initialMdot": 0.21,
              "component": { "type": "orifice", "area": 1.46885e-5, "cd": 0.65 } },
            { "id": "nozzle", "from": "chamber", "to": "ambient", "initialMdot": 0.77,
              "component": { "type": "nozzle", "throatArea": at, "areaRatio": 4.0 } }
        ]
    });
    let r = steady_json(v);
    assert!(r.converged);
    let j = &r.junctions.as_ref().unwrap()["comb"];
    let gas = &j.gas;
    let gamma = gas.gamma;
    let gamma_fn =
        gamma.sqrt() * (2.0 / (gamma + 1.0)).dpowf((gamma + 1.0) / (2.0 * (gamma - 1.0)));
    let t0 = r.nodes["chamber"].temperature;
    let cstar_ideal = (gas.r * t0).sqrt() / gamma_fn;
    let perf = r.branches["nozzle"].nozzle.expect("performance");
    let cstar = perf.characteristic_velocity.unwrap();
    assert!(
        (cstar / cstar_ideal - 1.0).abs() < 1e-6,
        "c* {cstar} vs {cstar_ideal}"
    );
    let mdot = r.branches["nozzle"].mdot;
    let inflow = r.branches["loxInjector"].mdot + r.branches["fuelInjector"].mdot;
    assert!((mdot / inflow - 1.0).abs() < 1e-6);
    assert!(perf.thrust.unwrap() > 0.0 && perf.specific_impulse.unwrap() > 150.0);
    eprintln!(
        "CEA junction: Pc {:.0} Pa, mdot {mdot:.4} kg/s, F {:.1} N, Isp {:.1} s, c* {cstar:.1} m/s, {:?}",
        r.nodes["chamber"].pressure,
        perf.thrust.unwrap(),
        perf.specific_impulse.unwrap(),
        perf.regime
    );
}

#[test]
fn reversed_nozzle_reports_the_reverse_regime() {
    // Back pressure 600 kPa above a 500 kPa chamber: the flow runs from the
    // exit into the chamber and the nozzle reports no performance.
    let r = steady_json(json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200, "relaxation": 1 },
        "fluid": { "model": "idealGas", "params": { "R": R_N2, "gamma": 1.4, "mu": 1.78e-5, "cp": 1038.8 } },
        "nodes": [
            { "id": "c", "type": "boundary", "pressure": 5.0e5, "temperature": T0 },
            { "id": "a", "type": "boundary", "pressure": 6.0e5, "temperature": T0 }
        ],
        "branches": [{ "id": "n", "from": "c", "to": "a", "initialMdot": 1e-4,
            "component": { "type": "nozzle", "throatArea": 7.0686e-8, "areaRatio": 4, "dischargeCoefficient": 0.95 } }]
    }));
    assert!(r.converged);
    assert!(r.branches["n"].mdot < 0.0);
    let n = r.branches["n"].nozzle.as_ref().unwrap();
    assert_eq!(n.regime, NozzleRegime::Reverse);
    assert!(n.thrust.is_none());
}
