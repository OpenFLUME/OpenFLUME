//! Networks on an `incompCoolant` fluid, checked against hand calculations
//! made in the test from `openflume_heos::IncompFluid` directly (never from
//! solver output properties):
//!
//! * `examples/glycol-coolant-loop.fn` — mass, energy and momentum balances
//!   of a pumped MPG-40 % loop;
//! * a straight pipe between two boundaries — ṁ from Darcy–Weisbach with the
//!   code's friction law (64/Re laminar, Swamee–Jain turbulent, smoothstep
//!   blend between), solved independently by bisection.

mod support;

use openflume_core::math::{log10, pow};
use openflume_core::schema::SteadyResult;
use openflume_core::validate::validate_network;
use openflume_heos::IncompFluid;
use serde_json::json;
use std::f64::consts::PI;
use support::models::example;
use support::solve::{steady, steady_json};

const D: f64 = 0.019;
const ROUGH: f64 = 1.5e-6;

/// Darcy friction factor exactly as documented in user-manual §4.3.1
/// (re-implemented here from the published formulas, not imported).
fn darcy_f(re: f64, eps_over_d: f64) -> f64 {
    let lam = |re: f64| 64.0 / re;
    let sj = |re: f64| 0.25 / pow(log10(eps_over_d / 3.7 + 5.74 / pow(re, 0.9)), 2.0);
    if re < 2300.0 {
        lam(re)
    } else if re >= 4000.0 {
        sj(re)
    } else {
        let t = (re - 2300.0) / (4000.0 - 2300.0);
        let s = t * t * (3.0 - 2.0 * t);
        (1.0 - s) * lam(re) + s * sj(re)
    }
}

/// Darcy–Weisbach ΔP \[Pa\] of a horizontal pipe at the upstream ρ, μ.
fn dw_dp(mdot: f64, rho: f64, mu: f64, l: f64, d: f64, rough: f64) -> f64 {
    let a = PI / 4.0 * d * d;
    let v = mdot / (rho * a);
    let re = rho * v.abs() * d / mu;
    darcy_f(re, rough / d) * l / d * rho * v * v.abs() / 2.0
}

fn mpg40() -> IncompFluid {
    IncompFluid::new("MPG", Some(0.4)).unwrap()
}

fn node_h(f: &IncompFluid, res: &SteadyResult, id: &str) -> f64 {
    let n = &res.nodes[id];
    f.enthalpy(n.pressure, n.temperature).unwrap()
}

/// Design inputs of `examples/glycol-coolant-loop.fn` (its note states them):
/// Q = 5 kW into the cold-plate node through h·A = 3000 W/(m²K) · 0.15 m²,
/// radiator UA = 400 W/K to a 290 K wall, 19 mm tubing, ε/D = 1.5 µm / 19 mm.
#[test]
fn glycol_coolant_loop_closes_mass_energy_and_momentum_balances() {
    let cfg = example("glycol-coolant-loop");
    assert_eq!(validate_network(&cfg), Vec::<String>::new());
    let res = steady(&cfg);
    assert!(res.converged);
    let f = mpg40();
    let m = |id: &str| res.branches[id].mdot;

    // Mass: one loop flow; the tank line is stagnant.  Relative 1e-12 is the
    // round-off of the node continuity rows at a 1e-9 solver tolerance.
    let mdot = m("pump");
    for id in ["supply", "jumper", "radiator", "return"] {
        assert!((m(id) / mdot - 1.0).abs() < 1e-12, "{id}: {}", m(id));
    }
    assert!(m("fill").abs() < 1e-12, "fill {}", m("fill"));
    // Operating point (pump curve ∩ loop resistance): about 0.54 kg/s.
    assert!((0.5..0.6).contains(&mdot), "{mdot}");

    // Energy, exact form: the solver balances ṁ Δh = Q on each node.
    // Reference h from IncompFluid at the solved (P, T); tolerance 1e-6 of
    // Q covers the 1e-9 solver tolerance on the energy rows.
    let q = 5000.0;
    let dh_plate = node_h(&f, &res, "plate") - node_h(&f, &res, "discharge");
    assert!(
        (mdot * dh_plate / q - 1.0).abs() < 1e-6,
        "ṁΔh {}",
        mdot * dh_plate
    );
    // Pump: INCOMP's h = u + P/ρ carries the flow work, so the shaft power
    // W = Q_v ΔP/η (η = 1, Q_v = ṁ/ρ at the suction state) raises h by
    // W/ṁ = ΔP/ρ ≈ 24 J/kg (W ≈ 13 W).  Reference ρ from IncompFluid at the
    // solved suction state; ΔP is the solved pressure rise, which equals
    // the curve's rise at the momentum row's 1e-9 tolerance.  The same
    // sweep bound as the radiator below (0.05 W) gives 4e-3 of W.
    let suc = &res.nodes["suction"];
    let rho_suc = f.density(suc.pressure, suc.temperature).unwrap();
    let w_pump = mdot / rho_suc * (res.nodes["discharge"].pressure - suc.pressure);
    let dh_pump = node_h(&f, &res, "discharge") - node_h(&f, &res, "suction");
    assert!((10.0..20.0).contains(&w_pump), "W_pump {w_pump}");
    assert!(
        (mdot * dh_pump / w_pump - 1.0).abs() < 4e-3,
        "ṁΔh_pump {} vs W {w_pump}",
        mdot * dh_pump
    );

    let dh_rad = node_h(&f, &res, "radOut") - node_h(&f, &res, "radIn");
    // Closed loop: the radiator rejects what the plate and the pump put in.
    // The segregated steady energy sweep stops once no node moves by more
    // than fluid_tol = tol·1e7 = 0.01 J/kg per outer iteration; at its
    // measured contraction (≈ 0.82 per outer) the remaining loop imbalance
    // is < 0.1 J/kg · ṁ ≈ 0.05 W, so 1e-5 of Q.
    assert!(
        (-mdot * dh_rad / (q + w_pump) - 1.0).abs() < 1e-5,
        "Q_rad {}",
        -mdot * dh_rad
    );

    // Energy, engineering form: Q = ṁ cp ΔT with cp at the mean temperature.
    // The residual 2e-3 of Q bounds (a) the mid-point quadrature of ∫cp dT
    // (cp' ≈ 3.2 J/(kg K²), ΔT ≈ 2.5 K: < 1e-5) and (b) the pressure term of
    // h, (∂h/∂P)_T·ΔP ≈ 0.9e-3 m³/kg · 8.4 kPa ≈ 8 J/kg against ṁcpΔT/ṁ ≈
    // 9.2 kJ/kg: ≈ 1e-3.
    let (t_in, t_out) = (
        res.nodes["discharge"].temperature,
        res.nodes["plate"].temperature,
    );
    let cp = f.cp(2e5, 0.5 * (t_in + t_out)).unwrap();
    let q_cp = mdot * cp * (t_out - t_in);
    assert!((q_cp / q - 1.0).abs() < 2e-3, "ṁcpΔT = {q_cp} W");
    // Radiator e-NTU (user-manual §4.3.15) with cp at the inlet temperature:
    // Q = ṁ cp ε (T_in − T_w), ε = 1 − exp(−UA/(ṁ cp)).  The same 2e-3 band
    // (the solver's cp is evaluated at its own inlet state); the radiator
    // rejects Q + W_pump.
    let t_rad_in = res.nodes["radIn"].temperature;
    let cp_in = f.cp(2e5, t_rad_in).unwrap();
    let eps = 1.0 - openflume_core::math::exp(-400.0 / (mdot * cp_in));
    let q_ntu = mdot * cp_in * eps * (t_rad_in - 290.0);
    assert!(
        (q_ntu / (q + w_pump) - 1.0).abs() < 2e-3,
        "e-NTU Q = {q_ntu} W"
    );

    // Momentum: supply-line ΔP against Darcy–Weisbach with the fit viscosity
    // at the upstream node.  Same friction law as the solver; the solver's
    // last hydraulic solve saw the node h of the previous energy sweep
    // (≤ 0.01 J/kg ≈ 3e-6 K away), which moves μ by ~1e-7 relative and ΔP by
    // ~3e-8 (turbulent ΔP ∝ μ^0.25), so 1e-7 relative.
    for (id, from, to, len) in [
        ("supply", "discharge", "plate", 3.0),
        ("return", "radOut", "suction", 3.0),
    ] {
        let up = &res.nodes[from];
        let rho = f.density(up.pressure, up.temperature).unwrap();
        let mu = f.viscosity(up.pressure, up.temperature).unwrap();
        let dp_hand = dw_dp(mdot, rho, mu, len, D, ROUGH);
        let dp = up.pressure - res.nodes[to].pressure;
        assert!((dp / dp_hand - 1.0).abs() < 1e-7, "{id}: {dp} vs {dp_hand}");
        let re = mdot / (PI / 4.0 * D * D) * D / mu;
        assert!(re > 4000.0, "{id} is turbulent: Re = {re}");
    }
    // Hydrostatics: the tank sits 0.5 m above the stagnant suction node; the
    // elevation term uses the mean of the endpoint densities.  1e-7 as for
    // the friction check (suction ρ from the previous energy sweep).
    let s = &res.nodes["suction"];
    let rho_mean =
        0.5 * (f.density(1.5e5, 300.0).unwrap() + f.density(s.pressure, s.temperature).unwrap());
    let dp_static = s.pressure - 1.5e5;
    assert!(
        (dp_static / (rho_mean * 9.80665 * 0.5) - 1.0).abs() < 1e-7,
        "{dp_static}"
    );
}

/// A 5 m, 10 mm pipe carrying 30 % MEG (freezes at 258.6 K), turbulent at
/// 280 K and 50 kPa, laminar at 265 K and 2 kPa:
/// ṁ from ΔP = f(Re) (L/D) ρ v²/2, solved by bisection on the hand
/// formula.  Agreement to 1e-8 relative (the solver tolerance is 1e-10 on
/// the momentum rows; bisection is run to 1e-14).
#[test]
fn straight_pipe_on_meg_matches_darcy_weisbach_with_the_fit_viscosity() {
    for (t, dp_set, label) in [(280.0, 5e4, "turbulent"), (265.0, 2000.0, "laminar")] {
        let cfg = json!({
            "meta": {"version": 2, "name": "INCOMP straight pipe"},
            "settings": {"mode": "steady", "tolerance": 1e-10, "maxIterations": 200},
            "fluid": {"model": "incompCoolant", "params": {"fluidName": "MEG", "concentration": 0.3}},
            "nodes": [
                {"id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 3e5, "temperature": t,
                 "position": {"x": 0, "y": 0, "z": 0}},
                {"id": "b", "type": "boundary", "x": 100, "y": 0, "pressure": 3e5 - dp_set, "temperature": t,
                 "position": {"x": 5, "y": 0, "z": 0}}
            ],
            "branches": [
                {"id": "p", "from": "a", "to": "b",
                 "component": {"type": "pipe", "length": 5, "diameter": 0.01, "roughness": 0}}
            ]
        });
        let res = steady_json(cfg);
        assert!(res.converged, "{label}");
        let f = IncompFluid::new("MEG", Some(0.3)).unwrap();
        let rho = f.density(3e5, t).unwrap();
        let mu = f.viscosity(3e5, t).unwrap();
        let (mut lo, mut hi) = (1e-9, 10.0);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if dw_dp(mid, rho, mu, 5.0, 0.01, 0.0) > dp_set {
                hi = mid;
            } else {
                lo = mid;
            }
            if hi - lo < 1e-14 * hi {
                break;
            }
        }
        let m_hand = 0.5 * (lo + hi);
        let m = res.branches["p"].mdot;
        let re = m / (PI / 4.0 * 0.01 * 0.01) * 0.01 / mu;
        assert!(
            (m / m_hand - 1.0).abs() < 1e-8,
            "{label}: {m} vs {m_hand} (Re {re})"
        );
        match label {
            "turbulent" => assert!(re > 4000.0, "{re}"),
            _ => assert!(re < 2300.0, "{re}"),
        }
    }
}
