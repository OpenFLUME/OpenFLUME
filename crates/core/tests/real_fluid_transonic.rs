//! Port of `realFluidTransonic.test.ts`: real nitrogen through a choked
//! converging–diverging nozzle (steady coupled h-system, default
//! limited-upwind momentum faces).
//!
//! The steady kineticEnergy formulation carries the full Mach coupling for
//! EVERY EOS (static h is a Newton unknown, energy rows flux h + v²/2, and
//! momentum density is ρ(P, h) from `state_ph`), so a real fluid chokes
//! emergently exactly like an ideal gas — and shares the ideal gas's
//! expansion-shock twin-root hazard, which is why upwind eligibility includes
//! real-fluid branches whenever kineticEnergy is on.  Three checks:
//!
//!  1. TWIN CROSS-CHECK — the same network with real N₂ and an analytic ideal
//!     gas carrying N₂'s (R, γ); measured mass-flow agreement 0.17 %.
//!  2. CHOKING — the mass flow lands the documented upwind-scheme margin above
//!     the analytic ideal choked value (first-order sonic-cell bias), with a
//!     monotone pressure profile and a supersonic exit.
//!  3. SEED ROBUSTNESS — a flat adversarial warm start reaches the same
//!     choked root as the authored isentropic-ramp start.

use openflume_core::math::DetMath;

mod support;

use openflume_core::fluids::{FluidModelExt, RealFluid};
use openflume_core::schema::SteadyResult;
use serde_json::{Value, json};
use std::sync::LazyLock;

const GAMMA: f64 = 1.4; // N2 at 300 K, ideal-gas twin
const R_GAS: f64 = 8.314462618 / 0.0280134; // 296.80 J/(kg·K)
const P0: f64 = 5e5; // chamber stagnation pressure [Pa]
const T0: f64 = 300.0; // chamber stagnation temperature [K]
const FRICTION_FACTOR: f64 = 0.01; // imposed Darcy f (removes μ sensitivity)

const D_CH: f64 = 0.08;
const D_TH: f64 = 0.04;
const D_EX: f64 = 0.06;
const L_BARREL: f64 = 0.05;
const N_BARREL: usize = 1;
const N_CONV: usize = 8;
const N_DIV: usize = 10;

fn conv_ang() -> f64 {
    (30.0_f64).to_radians()
}
fn div_ang() -> f64 {
    (15.0_f64).to_radians()
}
fn z_th() -> f64 {
    L_BARREL + (D_CH - D_TH) / 2.0 / conv_ang().dtan()
}
fn z_end() -> f64 {
    z_th() + (D_EX - D_TH) / 2.0 / div_ang().dtan()
}
fn area_of(d: f64) -> f64 {
    (std::f64::consts::PI / 4.0) * d * d
}
fn contour_d(z: f64) -> f64 {
    if z <= L_BARREL {
        D_CH
    } else if z <= z_th() {
        D_CH - 2.0 * conv_ang().dtan() * (z - L_BARREL)
    } else {
        D_TH + 2.0 * div_ang().dtan() * (z - z_th())
    }
}

fn area_ratio_from_mach(m: f64) -> f64 {
    let t = 1.0 + ((GAMMA - 1.0) / 2.0) * m * m;
    (1.0 / m) * (t / ((GAMMA + 1.0) / 2.0)).dpowf((GAMMA + 1.0) / (2.0 * (GAMMA - 1.0)))
}

fn mach_from_area_ratio_supersonic(ar: f64) -> f64 {
    let (mut lo, mut hi) = (1.0, 60.0);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if area_ratio_from_mach(mid) > ar {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    0.5 * (lo + hi)
}

fn mdot_choked() -> f64 {
    area_of(D_TH)
        * P0
        * (GAMMA / (R_GAS * T0)).sqrt()
        * (2.0 / (GAMMA + 1.0)).dpowf((GAMMA + 1.0) / (2.0 * (GAMMA - 1.0)))
}

fn exit_state() -> (f64, f64) {
    let m_exit = mach_from_area_ratio_supersonic(area_of(D_EX) / area_of(D_TH));
    let stag = 1.0 + ((GAMMA - 1.0) / 2.0) * m_exit * m_exit;
    (P0 * stag.dpowf(-GAMMA / (GAMMA - 1.0)), T0 / stag)
}

/// Throat-clustered mesh (the sonic crossing lives inside one cell).
static ZS: LazyLock<Vec<f64>> = LazyLock::new(|| {
    let mut xs = Vec::new();
    for i in 0..=N_BARREL {
        xs.push((L_BARREL * i as f64) / N_BARREL as f64);
    }
    for i in 1..=N_CONV {
        let s = i as f64 / N_CONV as f64;
        xs.push(L_BARREL + (z_th() - L_BARREL) * (1.0 - (1.0 - s).dpowi(2)));
    }
    for i in 1..=N_DIV {
        let s = i as f64 / N_DIV as f64;
        xs.push(z_th() + (z_end() - z_th()) * s * s);
    }
    xs
});
const THROAT_INDEX: usize = N_BARREL + N_CONV;

fn station_id(i: usize) -> String {
    if i == 0 {
        "inlet".into()
    } else if i == ZS.len() - 1 {
        "exhaust".into()
    } else {
        format!("st{i}")
    }
}

fn build_nozzle(fluid: Value, flat_seed: bool) -> openflume_core::schema::NetworkConfig {
    let n = ZS.len();
    let (p_exit, t_exit) = exit_state();
    let nodes: Vec<Value> = (0..n)
        .map(|i| {
            let (is_in, is_out) = (i == 0, i == n - 1);
            let s = i as f64 / (n - 1) as f64;
            let ramp = |a: f64, b: f64| if flat_seed { a } else { a + s * (b - a) };
            json!({
                "id": station_id(i), "type": if is_in || is_out { "boundary" } else { "internal" }, "x": i, "y": 0,
                "pressure": if is_in { P0 } else if is_out { p_exit } else { ramp(P0, p_exit) },
                "temperature": if is_in { T0 } else if is_out { t_exit } else { ramp(T0, t_exit) },
            })
        })
        .collect();
    let branches: Vec<Value> = (1..n)
        .map(|i| {
            let (d_in, d_out) = (contour_d(ZS[i - 1]), contour_d(ZS[i]));
            let mut comp = json!({ "type": "pipe", "length": (ZS[i] - ZS[i - 1]).max(1e-4), "diameter": d_in,
                "roughness": 1e-6, "frictionFactor": FRICTION_FACTOR });
            if (d_out - d_in).abs() > 1e-12 {
                comp["diameterOut"] = json!(d_out);
            }
            json!({ "id": format!("seg{i}"), "from": station_id(i - 1), "to": station_id(i),
                "initialMdot": if flat_seed { 0.1 } else { mdot_choked() }, "component": comp })
        })
        .collect();
    support::solve::cfg(json!({
        "meta": { "name": "n2 transonic nozzle", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 400, "kineticEnergy": true, "momentumFlux": true },
        "fluid": fluid, "nodes": nodes, "branches": branches
    }))
}

fn rf_spec() -> Value {
    json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } })
}

fn ig_spec() -> Value {
    json!({ "model": "idealGas", "params": { "R": R_GAS, "gamma": GAMMA, "mu": 1.78e-5, "cp": (GAMMA * R_GAS) / (GAMMA - 1.0) } })
}

fn solve(fluid: Value, flat: bool) -> SteadyResult {
    support::solve::steady(&build_nozzle(fluid, flat))
}

#[test]
fn validates_converges_and_matches_the_ideal_gas_twin_on_mass_flow() {
    let rf_cfg = build_nozzle(rf_spec(), false);
    assert_eq!(
        openflume_core::validate::validate_network(&rf_cfg),
        Vec::<String>::new()
    );
    let rf = support::solve::steady(&rf_cfg);
    let ig = solve(ig_spec(), false);
    assert!(rf.converged && ig.converged);
    // Same grid, scheme, near-ideal regime, imposed friction factor: only the
    // EOS differs.  TS measured 0.17 %.
    let (m_rf, m_ig) = (rf.branches["seg1"].mdot, ig.branches["seg1"].mdot);
    assert!((m_rf - m_ig).abs() / m_ig < 0.01, "{m_rf} vs {m_ig}");
}

#[test]
fn chokes_within_the_upwind_schemes_documented_margin_monotone_to_a_supersonic_exit() {
    let res = solve(rf_spec(), false);
    assert!(res.converged);
    // First-order sonic-cell bias runs the choked flow HIGH (TS 1.072 on this mesh).
    let ratio = res.branches["seg1"].mdot / mdot_choked();
    assert!(ratio > 1.0 && ratio < 1.1, "{ratio}");
    // Static pressure falls monotonically chamber → exit.
    for i in 1..ZS.len() {
        assert!(
            res.nodes[station_id(i).as_str()].pressure
                < res.nodes[station_id(i - 1).as_str()].pressure,
            "{i}"
        );
    }
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let mdot = res.branches["seg1"].mdot;
    let mach_at = |i: usize| {
        let nd = &res.nodes[station_id(i).as_str()];
        let v = mdot / (nd.density * area_of(contour_d(ZS[i])));
        v / n2.speed_of_sound(nd.pressure, nd.temperature).unwrap()
    };
    assert!(mach_at(1) < 0.3); // barrel
    assert!(mach_at(THROAT_INDEX - 2) < 1.0); // convergent
    assert!(mach_at(THROAT_INDEX + 2) > 1.0); // divergent
    let m_last = mach_at(ZS.len() - 2);
    assert!(m_last > 2.0 && m_last < 2.6, "{m_last}");
}

#[test]
fn reaches_the_same_choked_root_from_a_flat_adversarial_seed() {
    let ramp = solve(rf_spec(), false);
    let flat = solve(rf_spec(), true);
    assert!(flat.converged);
    // Same root, not merely "converged".
    let (mf, mr) = (flat.branches["seg1"].mdot, ramp.branches["seg1"].mdot);
    assert!((mf - mr).abs() / mr < 1e-3, "{mf} vs {mr}");
    for i in 1..ZS.len() {
        assert!(
            flat.nodes[station_id(i).as_str()].pressure
                < flat.nodes[station_id(i - 1).as_str()].pressure,
            "{i}"
        );
    }
}

#[test]
fn transports_stagnation_enthalpy_through_the_transonic_crossing() {
    // Adiabatic duct: h₀ = h + v²/2 telescopes station to station, including
    // across the sonic cell.  KE at the last interior station is ~160 kJ/kg,
    // so 2 kJ/kg of drift is a strict bar.
    let res = solve(rf_spec(), false);
    assert!(res.converged);
    let n2 = RealFluid::new("Nitrogen").unwrap();
    let mdot = res.branches["seg1"].mdot;
    let h_static = |i: usize| {
        let nd = &res.nodes[station_id(i).as_str()];
        n2.enthalpy_pt(nd.pressure, nd.temperature).unwrap()
    };
    let h0 = |i: usize| {
        let nd = &res.nodes[station_id(i).as_str()];
        let v = mdot / (nd.density * area_of(contour_d(ZS[i])));
        h_static(i) + 0.5 * v * v
    };
    let ke_scale = h0(ZS.len() - 2) - h_static(ZS.len() - 2);
    assert!(ke_scale > 1e5, "{ke_scale}"); // strongly compressible case
    for i in 2..ZS.len() - 1 {
        assert!((h0(i) - h0(i - 1)).abs() < 2e3, "{i}");
    }
}
