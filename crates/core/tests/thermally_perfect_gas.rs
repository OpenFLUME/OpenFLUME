//! Thermally perfect gas (`thermallyPerfectGas`): the air mixture against
//! NASA CEA and JANAF, the exact partials, every compressible component on
//! the exact isentrope, and the `fuelAir` burner junction.  The nozzle
//! against CEA frozen expansions is in `nozzle.rs`.
//!
//! References:
//! * NASA CEA, Python package `cea` 3.3.2, `Mixture(["Air"])`
//!   `calc_property` (FROZEN_CP, ENTHALPY, ENTROPY at 1 bar), run for this
//!   test.  CEA's Air record (Gordon 1982) has the mole fractions the model
//!   uses.
//! * Chase, *NIST-JANAF Thermochemical Tables*, 4th ed., J. Phys. Chem. Ref.
//!   Data Monograph 9, 1998 (tables N-023, O-029, Ar-001, C-095 from
//!   janaf.nist.gov), mixed ideally at the same mole fractions
//!   (cp, H − H(298.15), S + mixing term, per kilogram).

mod support;

use openflume_core::components::{Nozzle, Orifice, orifice_kappa};
use openflume_core::fluids::{FluidModel, FluidModelExt, ThermallyPerfectGas, TpgFuel};
use openflume_core::math::DetMath;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady_json};

struct Ref {
    t: f64,
    cp: f64,
    dh: f64,
    s: f64,
}

/// CEA 3.3.2 `Air`: cp [J/(kg·K)], h − h(298.15 K) [J/kg], s(1 bar)
/// [J/(kg·K)].
const CEA_AIR: [Ref; 5] = [
    Ref {
        t: 300.0,
        cp: 1004.816519,
        dh: 1858.827194,
        s: 6870.417521,
    },
    Ref {
        t: 500.0,
        cp: 1029.537089,
        dh: 204801.114381,
        s: 7388.231207,
    },
    Ref {
        t: 1000.0,
        cp: 1141.018494,
        dh: 747882.290705,
        s: 8136.538359,
    },
    Ref {
        t: 1500.0,
        cp: 1210.980577,
        dh: 1337781.450825,
        s: 8613.950587,
    },
    Ref {
        t: 2000.0,
        cp: 1250.317114,
        dh: 1953904.472598,
        s: 8968.175240,
    },
];

/// JANAF species mixed at the CEA air composition (same units).
const JANAF_AIR: [Ref; 5] = [
    Ref {
        t: 300.0,
        cp: 1004.7932,
        dh: 1859.30,
        s: 6870.3773,
    },
    Ref {
        t: 500.0,
        cp: 1029.4784,
        dh: 204796.08,
        s: 7388.1741,
    },
    Ref {
        t: 1000.0,
        cp: 1140.9427,
        dh: 747871.41,
        s: 8136.4516,
    },
    Ref {
        t: 1500.0,
        cp: 1210.9457,
        dh: 1337688.99,
        s: 8613.8140,
    },
    Ref {
        t: 2000.0,
        cp: 1250.0327,
        dh: 1953736.81,
        s: 8967.9828,
    },
];

#[test]
fn air_matches_nasa_cea_to_the_digits_cea_prints() {
    // Same coefficients, same composition: agreement to 1e-7 relative (CEA
    // output printed to 10 significant figures; the model shifts its upper
    // piece by ~1e-9 for continuity at 1000 K).
    let air = ThermallyPerfectGas::air();
    for r in CEA_AIR {
        let cp = air.cp(r.t);
        let dh = air.enthalpy(r.t);
        let s = air.entropy(r.t, 1.0e5);
        assert!(
            (cp / r.cp - 1.0).abs() < 1e-7,
            "cp {} K: {cp} vs {}",
            r.t,
            r.cp
        );
        assert!(
            (dh / r.dh - 1.0).abs() < 1e-7,
            "h {} K: {dh} vs {}",
            r.t,
            r.dh
        );
        assert!((s / r.s - 1.0).abs() < 1e-7, "s {} K: {s} vs {}", r.t, r.s);
    }
}

#[test]
fn air_matches_janaf_within_the_fit_accuracy() {
    // The NASA fits reproduce the JANAF-based functions to the precision of
    // the tables: cp within 0.03 %, h − h(298.15) within 0.03 % (or 2 J/kg
    // at 300 K, where JANAF prints 0.054 kJ/mol for N2), s within 0.003 %.
    let air = ThermallyPerfectGas::air();
    for r in JANAF_AIR {
        let cp = air.cp(r.t);
        let dh = air.enthalpy(r.t);
        let s = air.entropy(r.t, 1.0e5);
        assert!(
            (cp / r.cp - 1.0).abs() < 3e-4,
            "cp {} K: {cp} vs {}",
            r.t,
            r.cp
        );
        assert!(
            (dh - r.dh).abs() < (3e-4 * r.dh).max(2.0),
            "h {} K: {dh} vs {}",
            r.t,
            r.dh
        );
        assert!((s / r.s - 1.0).abs() < 3e-5, "s {} K: {s} vs {}", r.t, r.s);
    }
}

#[test]
fn air_gamma_and_sound_speed_at_room_temperature() {
    // γ = cp/(cp − R) with cp = 1004.8165 J/(kg·K) (CEA, 300 K) and
    // R = 8.31451/0.02896512 = 287.0525 J/(kg·K): γ = 1.399926;
    // a = √(γ R T) = 347.211 m/s at 300 K (hand calculation).
    let air = ThermallyPerfectGas::air();
    assert!((air.gas_constant() - 287.0525).abs() < 1e-4);
    assert!(
        (air.gamma(300.0) - 1.399926).abs() < 1e-6,
        "{}",
        air.gamma(300.0)
    );
    assert!((air.speed_of_sound(300.0) - 347.211).abs() < 1e-3);
    // Hot air: γ falls (cp = 1250.3171 at 2000 K, CEA): 1.298000.
    assert!(
        (air.gamma(2000.0) - 1.298000).abs() < 1e-6,
        "{}",
        air.gamma(2000.0)
    );
}

#[test]
fn derivatives_ph_match_finite_differences() {
    // Central differences of state_ph, steps 1 Pa and 1 J/kg (truncation
    // O(1e-10) relative on these smooth closed forms).
    let g = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, 0.03);
    for (p, t) in [(1.0e5, 400.0), (2.0e6, 1700.0), (5.0e5, 999.9)] {
        let h = g.enthalpy(t);
        let d = g.derivatives_ph(p, h).unwrap();
        let st = |p: f64, h: f64| g.state_ph(p, h).unwrap();
        let (dp, dh) = (1.0, 1.0);
        let fd_rho_p = (st(p + dp, h).rho - st(p - dp, h).rho) / (2.0 * dp);
        let fd_rho_h = (st(p, h + dh).rho - st(p, h - dh).rho) / (2.0 * dh);
        let fd_t_h = (st(p, h + dh).t - st(p, h - dh).t) / (2.0 * dh);
        let fd_cp_h = (st(p, h + dh).cp.unwrap() - st(p, h - dh).cp.unwrap()) / (2.0 * dh);
        let rel = |a: f64, b: f64| (a / b - 1.0).abs();
        assert!(rel(d.drho_dp_h, fd_rho_p) < 1e-6);
        assert!(rel(d.drho_dh_p, fd_rho_h) < 1e-6);
        assert!(rel(d.dt_dh_p, fd_t_h) < 1e-6);
        assert!(rel(d.dcp_dh_p.unwrap(), fd_cp_h) < 1e-4, "{t} K");
    }
}

#[test]
fn the_isentrope_is_exact() {
    // s(T₂, p₂) = s(T₁, p₁) along state_ps, and the generic isentropic Δh
    // equals h(T₂) − h(T₁) of that state (closed form, to rounding).
    let g = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, 0.03);
    let (t1, p1, p2) = (1700.0, 1.9e6, 6.2e5);
    let s1 = g.entropy(t1, p1);
    let end = g.state_ps(p2, s1).unwrap();
    assert!((g.entropy(end.t, p2) / s1 - 1.0).abs() < 1e-14);
    let dh = g.isentropic_dh(t1, p1, p2).unwrap();
    assert!((dh / (end.h - g.enthalpy(t1)) - 1.0).abs() < 1e-12);
    // The constant-γ isentrope at the inlet γ overestimates the drop: γ
    // falls along a hot expansion.  Model-form check only.
    let gam = g.gamma(t1);
    let dh_const = g.cp(t1) * t1 * ((p2 / p1).dpowf((gam - 1.0) / gam) - 1.0);
    assert!(dh_const < dh);
}

#[test]
fn the_model_reports_no_constant_gamma() {
    // The constant-γ closures key on metadata().ideal_gas; a thermally
    // perfect gas must stay out of them.
    let g = ThermallyPerfectGas::air();
    assert!(FluidModelExt::gamma(&g).is_none());
    assert!(FluidModelExt::gas_constant(&g).is_none());
    let a = FluidModelExt::speed_of_sound(&g, 1.0e5, 300.0).unwrap();
    assert!((a - g.speed_of_sound(300.0)).abs() < 1e-12);
}

// ── networks ────────────────────────────────────────────────────────────────

fn rel(a: f64, b: f64) -> f64 {
    (a / b - 1.0).abs()
}

fn air_json() -> Value {
    json!({ "model": "thermallyPerfectGas" })
}

fn products_json(far: f64) -> Value {
    json!({ "model": "thermallyPerfectGas", "params": { "fuelAirRatio": far } })
}

/// `in` → `a` → `mid` → `b` → `out`, the two components given, hot air.
fn line(a: Value, b: Value, (p_in, t_in): (f64, f64), p_out: f64, mdot: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-10, "maxIterations": 300 },
        "fluid": air_json(),
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": p_in, "temperature": t_in },
            { "id": "mid", "type": "internal", "pressure": 0.5 * (p_in + p_out),
              "temperature": t_in, "volume": 1e-3 },
            { "id": "out", "type": "boundary", "pressure": p_out, "temperature": t_in }
        ],
        "branches": [
            { "id": "a", "from": "in", "to": "mid", "initialMdot": mdot, "component": a },
            { "id": "b", "from": "mid", "to": "out", "initialMdot": mdot, "component": b }
        ]
    })
}

#[test]
fn an_orifice_and_a_pipe_in_series_conserve_enthalpy() {
    // Adiabatic, no kinetic energy: h(mid) = h(in), so T(mid) = T(in) for an
    // ideal gas of any cp(T).  The orifice flow is ṁ = Cd A Y √(2ρΔP) with
    // κ = γ(T) of the thermally perfect gas.
    let v = line(
        json!({ "type": "orifice", "area": 2.0e-4, "cd": 0.8 }),
        json!({ "type": "pipe", "length": 2.0, "diameter": 0.02, "roughness": 1e-5 }),
        (5.0e5, 900.0),
        1.0e5,
        0.1,
    );
    let r = steady_json(v);
    assert!(r.converged, "{:?}", r.warnings);
    let air = ThermallyPerfectGas::air();
    let mid = &r.nodes["mid"];
    assert!(
        (mid.temperature - 900.0).abs() < 1e-6,
        "{}",
        mid.temperature
    );
    let rho = 5.0e5 / (air.gas_constant() * 900.0);
    let kappa = orifice_kappa(&air, 5.0e5, 900.0, rho).unwrap();
    assert!(rel(kappa, air.gamma(900.0)) < 1e-12);
    let m = Orifice::new(2.0e-4, 0.8).mass_flow_from_state(5.0e5, mid.pressure, rho, Some(kappa));
    assert!(
        rel(r.branches["a"].mdot, m) < 1e-8,
        "{} vs {m}",
        r.branches["a"].mdot
    );
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn a_nozzle_passes_the_flow_of_its_exact_isentrope() {
    // Boundary chamber at 1700 K, 10 bar, choked convergent-divergent nozzle
    // through an orifice-fed plenum: the nozzle flow equals the thermally
    // perfect gas's own choked flow from the plenum state.
    let r = steady_json(nozzle_line());
    assert!(r.converged, "{:?}", r.warnings);
    let air = ThermallyPerfectGas::air();
    let mid = &r.nodes["mid"];
    let h0 = air.enthalpy(mid.temperature);
    let nozzle = Nozzle::new(1.0e-3, 3.0, 1.0, 1.0);
    let m = nozzle
        .real_mass_flow(&air, mid.pressure, h0, 1.0e5)
        .unwrap();
    assert!(
        rel(r.branches["b"].mdot, m) < 1e-8,
        "{} vs {m}",
        r.branches["b"].mdot
    );
    assert!(r.branches["b"].nozzle.unwrap().thrust.unwrap() > 0.0);
}

fn turbine_line() -> Value {
    line(
        json!({ "type": "turbine", "speed": 30000, "flowModel": "ellipse",
            "designMassFlow": 0.5, "designInletPressure": 6.0e5,
            "designInletTemperature": 1400.0, "designPressureRatio": 3.0, "efficiency": 0.85 }),
        json!({ "type": "orifice", "area": 1.5e-3, "cd": 0.8 }),
        (6.0e5, 1400.0),
        1.0e5,
        0.5,
    )
}

#[test]
fn a_turbine_expands_along_the_exact_isentrope() {
    // h₂ = h₁ + η Δh_s with Δh_s = h(T_s) − h(T₁), s(T_s, p₂) = s(T₁, p₁);
    // W = ṁ (h₁ − h₂).
    let r = steady_json(turbine_line());
    assert!(r.converged, "{:?}", r.warnings);
    let air = ThermallyPerfectGas::air();
    let b = &r.branches["a"];
    let perf = b.turbomachine.unwrap();
    let p2 = r.nodes["mid"].pressure;
    let h1 = air.enthalpy(1400.0);
    let dh_s = air.isentropic_dh(1400.0, 6.0e5, p2).unwrap();
    // Reported as the magnitude of the drop.
    assert!(rel(perf.isentropic_enthalpy_change, -dh_s) < 1e-9);
    let h2 = h1 + 0.85 * dh_s;
    let t2 = air.temperature_from_h(h2).unwrap();
    assert!(
        rel(r.nodes["mid"].temperature, t2) < 1e-9,
        "{}",
        r.nodes["mid"].temperature
    );
    assert!(rel(perf.power, b.mdot * (h1 - h2)) < 1e-9);
    let c = r.energy_closure.as_ref().unwrap();
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn a_compressor_compresses_along_the_exact_isentrope() {
    // h₂ = h₁ + Δh_s/η at the map efficiency of the operating point.
    let speeds = [30000.0, 40000.0, 50000.0];
    let flow: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| [0.20, 0.26, 0.30, 0.31].map(|w| w * n / 50000.0).to_vec())
        .collect();
    let pr: Vec<Vec<f64>> = speeds
        .iter()
        .map(|n| {
            let k = (n / 50000.0) * (n / 50000.0);
            [1.6, 1.4, 1.0, 0.5].map(|r| 1.0 + r * k).to_vec()
        })
        .collect();
    let map = json!({
        "speeds": speeds, "betas": [0.0, 0.4, 0.8, 1.0], "flow": flow, "pressureRatio": pr,
        "efficiency": [[0.70, 0.78, 0.76, 0.68], [0.72, 0.80, 0.78, 0.70], [0.71, 0.79, 0.77, 0.69]],
        "source": "parametric test map"
    });
    let v = line(
        json!({ "type": "compressor", "speed": 45000, "map": map }),
        json!({ "type": "orifice", "area": 6.0e-4, "cd": 0.8 }),
        (101325.0, 288.15),
        101325.0,
        0.25,
    );
    let r = steady_json(v);
    assert!(r.converged, "{:?}", r.warnings);
    let air = ThermallyPerfectGas::air();
    let perf = r.branches["a"].turbomachine.unwrap();
    let p2 = r.nodes["mid"].pressure;
    let dh_s = air.isentropic_dh(288.15, 101325.0, p2).unwrap();
    let h2 = air.enthalpy(288.15) + dh_s / perf.efficiency;
    let t2 = air.temperature_from_h(h2).unwrap();
    assert!(rel(r.nodes["mid"].temperature, t2) < 1e-9);
    assert!(
        rel(
            perf.power,
            r.branches["a"].mdot * (h2 - air.enthalpy(288.15))
        ) < 1e-9
    );
    assert!(!perf.surge && !perf.choke && !perf.outside_map);
}

#[test]
fn a_heat_exchanger_between_hot_products_and_air_closes_its_duty() {
    // Products at 1200 K heat air at 300 K: the hot stream's enthalpy drop
    // is the cold stream's rise, both on the thermally perfect enthalpies.
    let node = |id: &str, ty: &str, t: f64, p: f64, fluid: Option<&str>| {
        let mut n =
            json!({ "id": id, "type": ty, "pressure": p, "temperature": t, "volume": 1e-3 });
        if let Some(f) = fluid {
            n["fluid"] = json!(f);
        }
        n
    };
    let fs = |id: &str, a: &str, b: &str, m: f64| json!({ "id": id, "from": a, "to": b, "component": { "type": "flowSource", "massFlow": m } });
    let res = |id: &str, a: &str, b: &str| json!({ "id": id, "from": a, "to": b, "component": { "type": "resistance", "k": 1.0, "area": 3e-3 } });
    let hot = Some("products");
    let v = json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": air_json(),
        "fluids": { "products": products_json(0.02) },
        "nodes": [
            node("h_in", "boundary", 1200.0, 3e5, hot), node("h1", "internal", 1200.0, 2.99e5, hot),
            node("h2", "internal", 1200.0, 2.98e5, hot), node("h_out", "boundary", 1200.0, 2e5, hot),
            node("c_in", "boundary", 300.0, 3e5, None), node("c1", "internal", 300.0, 2.99e5, None),
            node("c2", "internal", 300.0, 2.98e5, None), node("c_out", "boundary", 300.0, 2e5, None),
        ],
        "branches": [
            fs("hs", "h_in", "h1", 0.2),
            { "id": "hx", "from": "h1", "to": "h2", "component": { "type": "heatExchanger",
              "otherBranch": "cx", "k": 1.0, "area": 3e-3, "arrangement": "counterflow", "ua": 300.0 } },
            res("hr", "h2", "h_out"),
            fs("cs", "c_in", "c1", 0.3),
            res("cx", "c1", "c2"),
            res("cr", "c2", "c_out"),
        ]
    });
    let r = steady_json(v);
    assert!(r.converged, "{:?}", r.warnings);
    let prod = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, 0.02);
    let air = ThermallyPerfectGas::air();
    let hx = &r.heat_exchangers.as_ref().unwrap()["hx"];
    let q_hot = 0.2 * (prod.enthalpy(1200.0) - prod.enthalpy(r.nodes["h2"].temperature));
    let q_cold = 0.3 * (air.enthalpy(r.nodes["c2"].temperature) - air.enthalpy(300.0));
    assert!(hx.duty > 0.0 && hx.effectiveness > 0.0 && hx.effectiveness < 1.0);
    assert!(rel(q_hot, hx.duty) < 1e-8, "{q_hot} vs {}", hx.duty);
    assert!(rel(q_cold, hx.duty) < 1e-8, "{q_cold} vs {}", hx.duty);
}

fn nozzle_line() -> Value {
    line(
        json!({ "type": "orifice", "area": 5.0e-3, "cd": 1.0 }),
        json!({ "type": "nozzle", "throatArea": 1.0e-3, "areaRatio": 3.0 }),
        (1.0e6, 1700.0),
        1.0e5,
        1.5,
    )
}

#[test]
fn turbine_and_nozzle_jacobians_match_finite_differences() {
    // The thermally perfect isentrope carries derivatives (the turbine's
    // closed form in the dual scalar, the nozzle's choked-flow partials), so
    // those entries are analytic; they agree with the pure-FD Jacobian at the
    // initial state to FD accuracy.
    for (label, v) in [("turbine", turbine_line()), ("nozzle", nozzle_line())] {
        let c = cfg(v);
        let ctx = build_solver_context(&c).unwrap();
        let state = create_initial_state(&ctx, &c).unwrap();
        let p = probe_jacobians(
            &ctx,
            &state,
            ProbeOptions {
                dt: None,
                t: None,
                prev_state: None,
            },
            None,
        )
        .unwrap();
        let (a, b) = (p.hybrid.to_rows(), p.fd.to_rows());
        let n = p.x.len();
        for i in 0..n {
            let scale = (0..n)
                .map(|k| a[i][k].abs().max(b[i][k].abs()))
                .fold(0.0, f64::max);
            for k in 0..n {
                let tol = (1e-9 * scale).max(1e-4 * a[i][k].abs().max(b[i][k].abs()));
                assert!(
                    (a[i][k] - b[i][k]).abs() <= tol,
                    "{label} J[{i}][{k}]: {} vs {}",
                    a[i][k],
                    b[i][k]
                );
            }
        }
    }
}

// ── the fuelAir burner ──────────────────────────────────────────────────────

const LHV: f64 = 43.0e6;

/// Air at 800 K and 20 bar through an orifice into a burner node `comb`,
/// out through an orifice to 15 bar.  Fuel flow `wf`, efficiency `eta`.
///
/// The tolerance applies to the raw residual, whose orifice rows are in
/// pascals at ~1.6 MPa: 1e-10 is at the rounding of the pressures, so the
/// networks here solve to 1e-8 (the T-MATS example's tolerance).
fn burner(wf: Value, eta: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 300 },
        "fluid": air_json(),
        "fluids": { "products": products_json(0.0) },
        "junctions": [{ "id": "burner", "node": "comb", "productFluid": "products",
            "inlets": [{ "branch": "feed", "role": "air" }],
            "model": { "type": "fuelAir", "fuelFlow": wf, "lowerHeatingValue": LHV, "efficiency": eta } }],
        "nodes": [
            { "id": "in", "type": "boundary", "pressure": 2.0e6, "temperature": 800.0 },
            { "id": "comb", "type": "internal", "pressure": 1.9e6, "temperature": 1500.0,
              "volume": 1e-2, "fluid": "products" },
            { "id": "out", "type": "boundary", "pressure": 1.5e6, "temperature": 1500.0,
              "fluid": "products" }
        ],
        "branches": [
            { "id": "feed", "from": "in", "to": "comb", "initialMdot": 10.0,
              "component": { "type": "orifice", "area": 4.0e-3, "cd": 1.0 } },
            { "id": "exit", "from": "comb", "to": "out", "initialMdot": 10.0,
              "component": { "type": "orifice", "area": 1.2e-2, "cd": 1.0 } }
        ]
    })
}

#[test]
fn the_burner_adds_the_fuel_mass_and_its_heating_value_exactly() {
    // Mass: ṁ_out = ṁ_air + ṁ_f.  Energy (sensible datum 298.15 K, fuel at
    // 298.15 K): (ṁ_air + ṁ_f) h_p(T₄) = ṁ_air h_a(T_in) + ṁ_f η LHV.
    // The products are complete combustion at f = ṁ_f/ṁ_air.
    let (wf, eta) = (0.2, 0.98);
    let r = steady_json(burner(json!(wf), eta));
    assert!(r.converged, "{:?}", r.warnings);
    let m_air = r.branches["feed"].mdot;
    let m_out = r.branches["exit"].mdot;
    assert!(
        (m_out - m_air - wf).abs() < 1e-10 * m_out,
        "{m_out} vs {m_air} + {wf}"
    );
    let far = wf / m_air;
    let j = &r.junctions.as_ref().unwrap()["burner"];
    assert!(
        rel(j.fuel_air_ratio.unwrap(), far) < 1e-6,
        "{:?}",
        j.fuel_air_ratio
    );
    assert_eq!(j.mdot_by_role["fuel"], wf);
    assert!(rel(j.mdot_total, m_out) < 1e-10);
    assert!(!j.clamped_of);
    let prod = ThermallyPerfectGas::combustion_products(TpgFuel::JetA, j.fuel_air_ratio.unwrap());
    let air = ThermallyPerfectGas::air();
    let h4 = (m_air * air.enthalpy(800.0) + wf * eta * LHV) / m_out;
    let t4 = prod.temperature_from_h(h4).unwrap();
    assert!(
        (r.nodes["comb"].temperature - t4).abs() < 1e-6,
        "{} vs {t4}",
        r.nodes["comb"].temperature
    );
    let c = r.energy_closure.as_ref().unwrap();
    assert_eq!(c.nodes_excluded, 0);
    assert!(c.worst_node_relative < 1e-9, "{c:?}");
}

#[test]
fn a_formula_bound_fuel_flow_resolves() {
    // 2.0e6 Pa / 1e7 = 0.2 kg/s.
    let r = steady_json(burner(json!({ "expr": "node('in').pressure / 1e7" }), 1.0));
    assert!(r.converged, "{:?}", r.warnings);
    assert_eq!(
        r.junctions.as_ref().unwrap()["burner"].mdot_by_role["fuel"],
        0.2
    );
}

#[test]
fn a_rich_burner_holds_the_products_at_stoichiometric_and_says_so() {
    // f_stoich = 0.0682: 1.2 kg/s of fuel in ~10 kg/s of air is rich.
    let r = steady_json(burner(json!(1.2), 1.0));
    let j = &r.junctions.as_ref().unwrap()["burner"];
    assert!(j.clamped_of);
    assert!(
        rel(
            j.fuel_air_ratio.unwrap(),
            TpgFuel::JetA.stoichiometric_far()
        ) < 1e-12
    );
}

#[test]
fn burner_validation_names_each_bad_input() {
    let errs = |v: Value| validate_network(&cfg(v)).join("\n");
    let mut v = burner(json!(-0.1), 1.0);
    v["junctions"][0]["model"]["lowerHeatingValue"] = json!(0.0);
    v["junctions"][0]["model"]["efficiency"] = json!(1.5);
    let e = errs(v);
    assert!(
        e.contains("model.fuelFlow must be a finite number ≥ 0"),
        "{e}"
    );
    assert!(
        e.contains("model.lowerHeatingValue must be a finite number > 0"),
        "{e}"
    );
    assert!(
        e.contains("model.efficiency must be a finite number in (0, 1]"),
        "{e}"
    );

    let mut v = burner(json!(0.1), 1.0);
    v["fluids"]["products"] = json!({ "model": "idealGas", "preset": "air" });
    let e = errs(v);
    assert!(
        e.contains("productFluid \"products\" model must be \"thermallyPerfectGas\""),
        "{e}"
    );

    let mut v = burner(json!(0.1), 1.0);
    v["fluid"] = json!({ "model": "idealGas", "preset": "air" });
    let e = errs(v);
    assert!(
        e.contains("upstream node \"in\" fluid model must be \"thermallyPerfectGas\""),
        "{e}"
    );

    let mut v = burner(json!(0.1), 1.0);
    v["fluids"]["products"] = products_json(0.1);
    let e = errs(v);
    assert!(
        e.contains("params.fuelAirRatio must be in [0, 0.068"),
        "{e}"
    );

    let mut v = burner(json!(0.1), 1.0);
    v["fluids"]["products"]["params"]["fuelAirRaito"] = json!(0.03);
    let e = errs(v);
    assert!(
        e.contains(
            "Named fluid \"products\": params.fuelAirRaito is not a thermallyPerfectGas parameter (expected fuelAirRatio, fuel)"
        ),
        "{e}"
    );

    // Valid as built, without kineticEnergy (unlike ceaTable).
    assert_eq!(errs(burner(json!(0.1), 1.0)), "");
}

#[test]
fn a_tolerance_below_rounding_on_the_real_fluid_path_is_a_warning() {
    use openflume_core::validate::solver_settings::solver_settings_warnings;
    let warn = |v: Value| {
        solver_settings_warnings(&cfg(v))
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    let mut v = burner(json!(0.1), 1.0);
    v["settings"]["tolerance"] = json!(1e-10);
    let w = warn(v.clone());
    assert_eq!(w.len(), 1);
    assert!(
        w[0].contains("settings.tolerance 1e-10 is below rounding"),
        "{w:?}"
    );
    assert!(w[0].contains("residuals are in Pa"), "{w:?}");
    // Not an error: the model still validates.
    assert!(validate_network(&cfg(v.clone())).is_empty());
    // 1e-9 is the floor and passes; a constant-γ gas never takes the path.
    v["settings"]["tolerance"] = json!(1e-9);
    assert!(warn(v).is_empty());
    let mut ideal = burner(json!(0.1), 1.0);
    ideal["fluid"] = json!({ "model": "idealGas", "preset": "air" });
    ideal["fluids"] = json!({ "products": { "model": "idealGas", "preset": "air" } });
    ideal["settings"]["tolerance"] = json!(1e-12);
    assert!(warn(ideal).is_empty());
}
