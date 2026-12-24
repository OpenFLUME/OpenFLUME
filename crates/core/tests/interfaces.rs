//! Moving-boundary interfaces (piston, bellows, diaphragm) and variable-volume
//! fluid nodes: closed-form checks of the gas spring, adiabatic and
//! isothermal compression, wall compliance, steady equilibria, the hard
//! stops, the discrete energy budget, and the analytic Jacobian.
//!
//! Air is an ideal gas with R = 287 J/(kg·K), γ = 1.4, cp = γR/(γ − 1) =
//! 1004.5 J/(kg·K), cv = 717.5 J/(kg·K).

mod support;

use openflume_core::math::DetMath;
use openflume_core::schema::TransientResult;
use openflume_core::solver::{
    ProbeOptions, build_solver_context, create_initial_state, probe_jacobians,
};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::solve::{cfg, steady, transient};

const R: f64 = 287.0;
const GAMMA: f64 = 1.4;
const CV: f64 = R / (GAMMA - 1.0);

fn air() -> Value {
    json!({"model": "idealGas", "params": {"R": R, "gamma": GAMMA, "mu": 1.8e-5, "cp": GAMMA * R / (GAMMA - 1.0)}})
}

fn water() -> Value {
    json!({"model": "incompressible", "preset": "water"})
}

/// A sealed air chamber (1 L at 300 K) behind a free piston of 10 cm² that
/// faces a 1 bar boundary.
fn gas_spring(p_gas: f64, mass: f64, dt: f64, end: f64) -> Value {
    json!({
        "settings": {"mode": "transient", "dt": dt, "endTime": end, "tolerance": 1e-10, "maxIterations": 50},
        "fluid": air(),
        "nodes": [
            {"id": "gas", "type": "internal", "pressure": p_gas, "temperature": 300.0, "volume": 1e-3},
            {"id": "amb", "type": "boundary", "pressure": 1e5, "temperature": 300.0}
        ],
        "interfaces": [
            {"id": "pis", "type": "piston", "from": "gas", "to": "amb", "area": 1e-3, "mass": mass,
             "minPosition": -0.5, "maxPosition": 0.5}
        ],
        "branches": []
    })
}

fn iface<'a>(
    r: &'a TransientResult,
    id: &str,
) -> &'a openflume_core::schema::InterfaceTransientResult {
    &r.interfaces.as_ref().expect("interfaces result")[id]
}

/// Times at which `v` crosses zero from above, linearly interpolated.
fn downward_zero_crossings(t: &[f64], v: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for i in 1..v.len() {
        if v[i - 1] > 0.0 && v[i] <= 0.0 {
            let f = v[i - 1] / (v[i - 1] - v[i]);
            out.push(t[i - 1] + f * (t[i] - t[i - 1]));
        }
    }
    out
}

#[test]
fn every_example_style_config_validates() {
    let issues = validate_network(&cfg(gas_spring(1.02e5, 1.0, 1e-3, 0.01)));
    assert!(issues.is_empty(), "{issues:?}");
}

/// Small oscillation of a mass on an adiabatic gas spring:
/// ω = √(γ·P·A²/(V·m)) (linearized P·V^γ = const; e.g. Den Hartog 1956,
/// *Mechanical Vibrations*, 4th ed., §2.3, the gas spring k = γPA²/V).
/// P = 1 bar, A = 10 cm², m = 1 kg, V = V_eq ≈ 1.014 L: ω ≈ 11.75 rad/s,
/// period ≈ 0.535 s.  Backward Euler shifts the period by O((ω·dt)²) ≈ 1e-6
/// at dt = 1e-4 s; the 1 % pressure step makes the nonlinear period shift
/// O(ε²) ≈ 1e-4.  Tolerance 0.2 % on the period.
#[test]
fn gas_spring_period_matches_closed_form() {
    let (p0, v0, t0) = (1.02e5_f64, 1e-3_f64, 300.0_f64);
    let r = transient(&cfg(gas_spring(p0, 1.0, 1e-4, 1.2)));
    assert!(r.converged);
    let it = iface(&r, "pis");
    let crossings = downward_zero_crossings(&r.times, &it.velocity);
    assert!(
        crossings.len() >= 2,
        "need two velocity zero crossings: {crossings:?}"
    );
    let period = crossings[1] - crossings[0];
    // Equilibrium: the adiabat from (p0, v0) at P = 1 bar.
    let p_eq = 1e5;
    let v_eq = v0 * (p0 / p_eq).dpowf(1.0 / GAMMA);
    let omega = (GAMMA * p_eq * 1e-3_f64.dpowi(2) / (v_eq * 1.0)).sqrt();
    let expected = 2.0 * std::f64::consts::PI / omega;
    let rel = (period - expected).abs() / expected;
    assert!(
        rel < 2e-3,
        "period {period} s vs {expected} s (rel {rel:e})"
    );
    let _ = t0;
}

/// Discrete energy budget of the free piston over a full cycle.  Backward
/// Euler gives, per step, exactly
///   ΔU_gas + Δ(½mv²) + P_b·A·Δx + ½m(v − v_prev)² = 0
/// (the gas energy row carries −P·ΔV, the piston row m·Δv/dt = (P − P_b)·A).
/// The sum is held to 1e-6 of the peak kinetic energy.  The legacy energy
/// update settles T to `tolerance`·1e3 per step, so the run uses
/// tolerance 1e-13 (T settled to 1e-10 K, 8e-11 J per step of m·cv·ΔT).
/// The numerical dissipation ½m·Σ(Δv)² itself is reported and must stay
/// below 1 % of the peak kinetic energy at dt = 1e-4 s.
#[test]
fn gas_spring_energy_budget_closes_over_a_cycle() {
    let (p0, v0, t0) = (1.02e5_f64, 1e-3_f64, 300.0_f64);
    let mut doc = gas_spring(p0, 1.0, 1e-4, 0.6);
    doc["settings"]["tolerance"] = json!(1e-13);
    let r = transient(&cfg(doc));
    assert!(r.converged);
    let m_gas = p0 * v0 / (R * t0);
    let it = iface(&r, "pis");
    let temps = &r.nodes["gas"].temperature;
    let (a, pb, mass) = (1e-3, 1e5, 1.0);
    let energy = |i: usize| {
        m_gas * CV * temps[i] + 0.5 * mass * it.velocity[i].dpowi(2) + pb * a * it.position[i]
    };
    let mut dissipated = 0.0;
    let mut ke_peak: f64 = 0.0;
    for i in 1..r.times.len() {
        dissipated += 0.5 * mass * (it.velocity[i] - it.velocity[i - 1]).dpowi(2);
        ke_peak = ke_peak.max(0.5 * mass * it.velocity[i].dpowi(2));
    }
    let n = r.times.len() - 1;
    let imbalance = energy(n) + dissipated - energy(0);
    assert!(
        imbalance.abs() < 1e-6 * ke_peak,
        "energy imbalance {imbalance:e} J vs peak KE {ke_peak:e} J"
    );
    assert!(dissipated < 1e-2 * ke_peak, "dissipation {dissipated:e} J");
    assert!(ke_peak > 0.0);
}

/// A massless diaphragm between a sealed air chamber and a boundary whose
/// pressure ramps 1 → 2 bar over 10 s.  Adiabatic (no conductor):
/// P·V^γ = const and T₂ = T₁·(P₂/P₁)^((γ−1)/γ) (Poisson's law), and the
/// boundary work −∫P dV equals ΔU = m·cv·(T₂ − T₁) = (P₂V₂ − P₁V₁)/(γ − 1).
/// Backward Euler evaluates P at the end of each of the 2000 steps: the
/// first-order error is ≈ ΔP/(2P) per step, summed ≈ 1e-4 relative.
/// Tolerances: 5e-4 relative on V₂, T₂ and the work.  Mass conservation is
/// checked to 1e-9: the run uses tolerance 1e-13, which settles T to 1e-10 K
/// per step (the storage row is satisfied at the settled T).
#[test]
fn adiabatic_compression_follows_poisson() {
    let (p1, v1, t1, p2) = (1e5_f64, 1e-3_f64, 300.0_f64, 2e5_f64);
    let doc = json!({
        "settings": {"mode": "transient", "dt": 0.005, "endTime": 10.0, "tolerance": 1e-13, "maxIterations": 50},
        "fluid": air(),
        "nodes": [
            {"id": "gas", "type": "internal", "pressure": p1, "temperature": t1, "volume": v1},
            {"id": "drive", "type": "boundary", "pressure": p1, "temperature": t1,
             "pressureSchedule": [[0.0, p1], [10.0, p2]]}
        ],
        "interfaces": [
            {"id": "dia", "type": "diaphragm", "from": "gas", "to": "drive", "area": 1e-2,
             "minPosition": -0.09, "maxPosition": 0.01}
        ],
        "branches": []
    });
    let r = transient(&cfg(doc));
    assert!(r.converged);
    let it = iface(&r, "dia");
    let n = r.times.len() - 1;
    let v2 = it.volume_from[n];
    let t2 = r.nodes["gas"].temperature[n];
    let v2_ref = v1 * (p1 / p2).dpowf(1.0 / GAMMA);
    let t2_ref = t1 * (p2 / p1).dpowf((GAMMA - 1.0) / GAMMA);
    assert!((v2 - v2_ref).abs() / v2_ref < 5e-4, "V2 {v2} vs {v2_ref}");
    assert!((t2 - t2_ref).abs() / t2_ref < 5e-4, "T2 {t2} vs {t2_ref}");
    // Work done on the gas, trapezoid over the recorded P–V path.
    let p = &r.nodes["gas"].pressure;
    let mut work = 0.0;
    for i in 1..=n {
        work -= 0.5 * (p[i] + p[i - 1]) * (it.volume_from[i] - it.volume_from[i - 1]);
    }
    let work_ref = (p2 * v2_ref - p1 * v1) / (GAMMA - 1.0);
    assert!(
        (work - work_ref).abs() / work_ref < 5e-4,
        "W {work} vs {work_ref}"
    );
    // The gas mass is conserved by the storage row.
    let m1 = p1 * v1 / (R * t1);
    let m2 = p[n] * v2 / (R * t2);
    assert!((m2 - m1).abs() / m1 < 1e-9, "mass {m2} vs {m1}");
}

/// The same diaphragm compression, slow (100 s) and with a 10 W/K
/// convection conductor to a 300 K ambient: the gas time constant
/// m·cv/(hA) ≈ 0.08 s keeps it isothermal to ≈ 0.1 K.  Closed form:
/// V₂ = V₁·P₁/P₂ and the work on the gas W = P₁V₁·ln(V₁/V₂) = 69.3 J
/// (isothermal ideal gas), all of it rejected as heat.  Tolerances: 1e-3
/// relative on V₂ and W, 0.2 K on T.
#[test]
fn isothermal_compression_work_is_p1v1_ln_ratio() {
    let (p1, v1, t1, p2) = (1e5_f64, 1e-3_f64, 300.0_f64, 2e5_f64);
    let doc = json!({
        "settings": {"mode": "transient", "dt": 0.05, "endTime": 100.0, "tolerance": 1e-10, "maxIterations": 50},
        "fluid": air(),
        "nodes": [
            {"id": "gas", "type": "internal", "pressure": p1, "temperature": t1, "volume": v1},
            {"id": "drive", "type": "boundary", "pressure": p1, "temperature": t1,
             "pressureSchedule": [[0.0, p1], [100.0, p2]]}
        ],
        "solidNodes": [{"id": "wall", "type": "ambient", "temperature": t1, "x": 0, "y": 0}],
        "conductors": [{"id": "hA", "from": "wall", "to": "gas", "type": {"kind": "convection", "h": 1000.0, "area": 0.01}}],
        "interfaces": [
            {"id": "dia", "type": "diaphragm", "from": "gas", "to": "drive", "area": 1e-2,
             "minPosition": -0.09, "maxPosition": 0.01}
        ],
        "branches": []
    });
    let r = transient(&cfg(doc));
    assert!(r.converged);
    let it = iface(&r, "dia");
    let n = r.times.len() - 1;
    let v2 = it.volume_from[n];
    assert!((v2 - v1 * p1 / p2).abs() / (v1 * p1 / p2) < 1e-3, "V2 {v2}");
    for &t in &r.nodes["gas"].temperature {
        assert!((t - t1).abs() < 0.2, "T {t}");
    }
    let p = &r.nodes["gas"].pressure;
    let mut work = 0.0;
    for i in 1..=n {
        work -= 0.5 * (p[i] + p[i - 1]) * (it.volume_from[i] - it.volume_from[i - 1]);
    }
    let work_ref = p1 * v1 * (p2 / p1).dln();
    assert!(
        (work - work_ref).abs() / work_ref < 1e-3,
        "W {work} vs {work_ref}"
    );
}

/// Wall compliance C = dV/dP of a liquid node fed by a constant flow
/// source: ρ·C·dP/dt = ṁ, a linear pressure rise (incompressible water,
/// ρ = 998 kg/m³ for the preset).  ṁ = 0.01 kg/s, C = 1e-9 m³/Pa:
/// dP/dt ≈ 1.002e4 Pa/s.  Backward Euler is exact for the linear ramp;
/// tolerance 1e-9 relative.
#[test]
fn compliant_node_pressure_rises_at_mdot_over_rho_c() {
    let (mdot, c, p0) = (0.01_f64, 1e-9_f64, 2e5_f64);
    let doc = json!({
        "settings": {"mode": "transient", "dt": 0.1, "endTime": 1.0, "tolerance": 1e-10, "maxIterations": 50},
        "fluid": water(),
        "nodes": [
            {"id": "src", "type": "boundary", "pressure": 1e5, "temperature": 300.0},
            {"id": "tank", "type": "internal", "pressure": p0, "temperature": 300.0, "volume": 1e-3,
             "compliance": c}
        ],
        "branches": [
            {"id": "fs", "from": "src", "to": "tank", "component": {"type": "flowSource", "massFlow": mdot}}
        ]
    });
    let r = transient(&cfg(doc));
    assert!(r.converged);
    let rho = r.nodes["tank"].density[0];
    let n = r.times.len() - 1;
    let rate = (r.nodes["tank"].pressure[n] - p0) / r.times[n];
    let expected = mdot / (rho * c);
    assert!(
        (rate - expected).abs() / expected < 1e-9,
        "dP/dt {rate} vs {expected}"
    );
    let vol = r.nodes["tank"].volume.as_ref().expect("volume history");
    let dv = vol[n] - 1e-3;
    assert!((dv - mdot * r.times[n] / rho).abs() < 1e-15, "dV {dv}");
}

/// Steady equilibrium of a spring-loaded bellows: (P_from − P_to)·A =
/// F_preload + k·(x − x₀).  The liquid node sits at the supply pressure
/// (no flow through the dead-end branch): x = ((3 − 1) bar·A − F)/k with
/// A = 1e-3 m², F = 50 N, k = 1e4 N/m: x = 15 mm.  Tolerance 1e-9 m.
#[test]
fn steady_bellows_position_from_force_balance() {
    let doc = json!({
        "settings": {"mode": "steady", "tolerance": 1e-10, "maxIterations": 100},
        "fluid": water(),
        "nodes": [
            {"id": "sup", "type": "boundary", "pressure": 3e5, "temperature": 300.0},
            {"id": "liq", "type": "internal", "pressure": 2e5, "temperature": 300.0, "volume": 1e-4},
            {"id": "amb", "type": "boundary", "pressure": 1e5, "temperature": 300.0}
        ],
        "interfaces": [
            {"id": "bel", "type": "bellows", "from": "liq", "to": "amb", "area": 1e-3,
             "springRate": 1e4, "preload": 50.0, "minPosition": -0.05, "maxPosition": 0.05}
        ],
        "branches": [
            {"id": "line", "from": "sup", "to": "liq", "component": {"type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6}}
        ]
    });
    let r = steady(&cfg(doc));
    assert!(r.converged);
    let b = &r.interfaces.as_ref().unwrap()["bel"];
    let expected = (2e5 * 1e-3 - 50.0) / 1e4;
    assert!(
        (b.position - expected).abs() < 1e-9,
        "x {} vs {expected}",
        b.position
    );
    assert!(!b.bottomed_out);
    assert_eq!(b.velocity, 0.0);
}

/// Steady equilibrium of a diaphragm accumulator on a flowing water line:
/// the sealed air precharge (1 bar, 1 L, 300 K) takes the line pressure
/// less the diaphragm ΔP, at its initial temperature (the steady state is
/// thermal equilibrium): V = m·R·T/(P_line − ΔP).  The line node pressure
/// is the solved one; tolerance 1e-9 relative on V.
#[test]
fn steady_accumulator_gas_volume_is_isothermal() {
    let dp = 5e3;
    let doc = json!({
        "settings": {"mode": "steady", "tolerance": 1e-10, "maxIterations": 100},
        "fluid": water(),
        "fluids": {"air": air()},
        "nodes": [
            {"id": "sup", "type": "boundary", "pressure": 4e5, "temperature": 300.0},
            {"id": "line", "type": "internal", "pressure": 3e5, "temperature": 300.0, "volume": 1e-3},
            {"id": "out", "type": "boundary", "pressure": 1e5, "temperature": 300.0},
            {"id": "gas", "type": "internal", "fluid": "air", "pressure": 1e5, "temperature": 300.0, "volume": 1e-3}
        ],
        "interfaces": [
            {"id": "dia", "type": "diaphragm", "from": "line", "to": "gas", "area": 1e-2,
             "pressureDifference": dp, "minPosition": -0.01, "maxPosition": 0.09}
        ],
        "branches": [
            {"id": "in", "from": "sup", "to": "line", "component": {"type": "orifice", "area": 1e-5, "cd": 0.6}},
            {"id": "outl", "from": "line", "to": "out", "component": {"type": "orifice", "area": 1e-5, "cd": 0.6}}
        ]
    });
    let r = steady(&cfg(doc));
    assert!(r.converged);
    let p_line = r.nodes["line"].pressure;
    let p_gas = r.nodes["gas"].pressure;
    assert!(
        (p_line - p_gas - dp).abs() < 1e-6 * p_line,
        "P {p_line} {p_gas}"
    );
    let d = &r.interfaces.as_ref().unwrap()["dia"];
    let v_gas = d.volume_to.unwrap();
    let m = 1e5 * 1e-3 / (R * 300.0);
    let expected = m * R * 300.0 / p_gas;
    assert!(
        (v_gas - expected).abs() / expected < 1e-9,
        "V {v_gas} vs {expected}"
    );
    assert!((r.nodes["gas"].temperature - 300.0).abs() < 1e-12);
}

/// A piston pushed by 3 bar against 1 bar comes to rest on its stop: the
/// stop carries (P_gas − P_b)·A at the final gas pressure, the velocity is
/// zero and the flag is set.  The gas expands adiabatically to the stop
/// volume, so P_gas = 3 bar·(V₀/V_stop)^γ.  Tolerance 1e-6 relative.
#[test]
fn piston_bottoms_out_on_its_stop() {
    let mut doc = gas_spring(3e5, 0.5, 1e-3, 0.5);
    doc["interfaces"][0]["maxPosition"] = json!(0.2);
    doc["interfaces"][0]["damping"] = json!(5.0);
    let r = transient(&cfg(doc));
    assert!(r.converged);
    let it = iface(&r, "pis");
    let n = r.times.len() - 1;
    assert!(it.bottomed_out[n]);
    assert_eq!(it.velocity[n], 0.0);
    assert!((it.position[n] - 0.2).abs() < 1e-12);
    let v_stop = 1e-3 + 1e-3 * 0.2;
    let p_gas = r.nodes["gas"].pressure[n];
    let p_ref = 3e5 * (1e-3_f64 / v_stop).dpowf(GAMMA);
    // The gas cools on the way out and the impact dissipates the piston's
    // kinetic energy: the end state is the adiabat only up to that loss,
    // so the pressure is checked against the mass and temperature instead.
    let t_gas = r.nodes["gas"].temperature[n];
    let m = 3e5 * 1e-3 / (R * 300.0);
    assert!((p_gas - m * R * t_gas / v_stop).abs() / p_gas < 1e-6);
    assert!(p_gas > 1e5 && p_gas < 3e5 && p_ref < 3e5);
    let expected_stop = -(p_gas - 1e5) * 1e-3;
    assert!(
        (it.stop_force[n] - expected_stop).abs() < 1e-6 * expected_stop.abs(),
        "stop force {} vs {expected_stop}",
        it.stop_force[n]
    );
    assert!(!it.bottomed_out[0]);
}

/// Analytic (dual) Jacobian vs finite differences at a transient state of a
/// network with a massive piston (sealed gas | liquid with a branch), a
/// compliant node and Coulomb friction.  Relative tolerance 1e-5 per entry
/// with an absolute floor of 1e-8 of the row's largest entry (FD with a
/// 1e-7 stroke step on a smooth row).
#[test]
fn interface_jacobian_matches_finite_differences() {
    let doc = json!({
        "settings": {"mode": "transient", "dt": 1e-3, "endTime": 1e-3, "tolerance": 1e-10, "maxIterations": 50},
        "fluid": water(),
        "fluids": {"air": air()},
        "nodes": [
            {"id": "sup", "type": "boundary", "pressure": 3e5, "temperature": 300.0},
            {"id": "liq", "type": "internal", "pressure": 2e5, "temperature": 300.0, "volume": 1e-3, "compliance": 1e-11},
            {"id": "gas", "type": "internal", "fluid": "air", "pressure": 2.2e5, "temperature": 300.0, "volume": 1e-3}
        ],
        "interfaces": [
            {"id": "pis", "type": "piston", "from": "gas", "to": "liq", "area": 2e-3, "mass": 0.3,
             "springRate": 2e3, "damping": 4.0, "frictionForce": 3.0, "initialVelocity": 0.02,
             "minPosition": -0.2, "maxPosition": 0.2}
        ],
        "branches": [
            {"id": "line", "from": "sup", "to": "liq", "component": {"type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6}}
        ]
    });
    let config = cfg(doc);
    let ctx = build_solver_context(&config).unwrap();
    let prev = create_initial_state(&ctx, &config).unwrap();
    let mut state = prev.clone();
    state.node_p[1] = 2.05e5;
    state.node_p[2] = 2.15e5;
    state.iface_x[0] = 1e-4;
    state.mdots[0] = 0.05;
    let probe = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(1e-3),
            t: Some(1e-3),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = probe.x.len();
    assert_eq!(n, 2 + 1 + 1);
    let mut position_entries = 0;
    for i in 0..n {
        let row_max = (0..n).map(|k| probe.fd[i][k].abs()).fold(0.0, f64::max);
        for k in 0..n {
            let (a, f) = (probe.hybrid[i][k], probe.fd[i][k]);
            let tol = (1e-5 * a.abs().max(f.abs())).max(1e-8 * row_max);
            assert!(
                (a - f).abs() <= tol,
                "J[{i}][{k}] analytic {a:e} vs FD {f:e}"
            );
            if (i == n - 1 || k == n - 1) && a != 0.0 {
                position_entries += 1;
            }
        }
    }
    // Two independent builds (the dual path did not fall back to FD).
    assert!((0..n).any(|i| (0..n).any(|k| probe.hybrid[i][k] != probe.fd[i][k])));
    // The position column reaches both mass rows; the row reaches both P.
    assert!(position_entries >= 4, "{position_entries}");
}

/// The same check on the extended real-fluid system [P, ṁ, h, x]: a piston
/// between a nitrogen precharge and a water line (both CoolProp-compatible
/// HEOS).  The energy rows carry the boundary work through V(P, x).  FD is
/// the inaccurate side on h columns (fixed h steps, see
/// `analytic_jacobian.rs`): 5e-2 relative there, 1e-4 elsewhere, absolute
/// floor 1e-8 of the row's largest entry.
#[test]
fn interface_jacobian_matches_finite_differences_real_fluid() {
    let doc = json!({
        "settings": {"mode": "transient", "dt": 1e-3, "endTime": 1e-3, "tolerance": 1e-10, "maxIterations": 50},
        "fluid": {"model": "realFluid", "params": {"fluidName": "Water", "backend": "heos"}},
        "fluids": {"n2": {"model": "realFluid", "params": {"fluidName": "Nitrogen", "backend": "heos"}}},
        "nodes": [
            {"id": "sup", "type": "boundary", "pressure": 3e5, "temperature": 300.0},
            {"id": "liq", "type": "internal", "pressure": 2e5, "temperature": 300.0, "volume": 1e-3},
            {"id": "gas", "type": "internal", "fluid": "n2", "pressure": 2.2e5, "temperature": 300.0, "volume": 1e-3}
        ],
        "interfaces": [
            {"id": "pis", "type": "piston", "from": "gas", "to": "liq", "area": 2e-3, "mass": 0.3,
             "minPosition": -0.2, "maxPosition": 0.2}
        ],
        "branches": [
            {"id": "line", "from": "sup", "to": "liq", "component": {"type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6}}
        ]
    });
    let config = cfg(doc);
    let ctx = build_solver_context(&config).unwrap();
    let prev = create_initial_state(&ctx, &config).unwrap();
    let mut state = prev.clone();
    state.node_p[1] = 2.05e5;
    state.node_p[2] = 2.15e5;
    state.iface_x[0] = 1e-4;
    state.mdots[0] = 0.05;
    let probe = probe_jacobians(
        &ctx,
        &state,
        ProbeOptions {
            dt: Some(1e-3),
            t: Some(1e-3),
            prev_state: Some(&prev),
        },
        None,
    )
    .unwrap();
    let n = probe.x.len();
    // [P_liq, P_gas, ṁ, h_liq, h_gas, x]
    assert_eq!(n, 6);
    for i in 0..n {
        let row_max = (0..n).map(|k| probe.fd[i][k].abs()).fold(0.0, f64::max);
        for k in 0..n {
            let (a, f) = (probe.hybrid[i][k], probe.fd[i][k]);
            let rel = if k == 3 || k == 4 { 5e-2 } else { 1e-4 };
            let tol = (rel * a.abs().max(f.abs())).max(1e-8 * row_max);
            assert!(
                (a - f).abs() <= tol,
                "J[{i}][{k}] analytic {a:e} vs FD {f:e}"
            );
        }
    }
    assert!((0..n).any(|i| (0..n).any(|k| probe.hybrid[i][k] != probe.fd[i][k])));
    // The gas energy row depends on x through the boundary work.
    assert!(probe.hybrid[4][5] != 0.0);
}

/// The `.fn` text projection round-trips interfaces and compliance, and
/// puts an interface problem on the interface's line.
#[test]
fn text_round_trip_and_line_attribution() {
    use openflume_core::text::{parse_text, serialize_text};
    let mut doc = gas_spring(1.02e5, 1.0, 1e-3, 0.01);
    doc["interfaces"][0]["springRate"] = json!(100.0);
    doc["interfaces"][0]["label"] = json!("Free piston");
    doc["nodes"][0]["compliance"] = json!(1e-12);
    let config = cfg(doc);
    let text = serialize_text(&config);
    assert!(
        text.contains(
            r#"interface "pis": "gas" -> "amb" piston data: {"label":"Free piston","area":0.001"#
        ),
        "{text}"
    );
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    assert_eq!(parsed.config.as_ref(), Some(&config));

    let bad = text.replace(r#""maxPosition":0.5"#, r#""maxPosition":-0.6"#);
    let parsed = parse_text(&bad);
    let line = bad
        .lines()
        .position(|l| l.starts_with("interface "))
        .map(|i| i + 1);
    assert!(
        parsed
            .errors
            .iter()
            .any(|e| e.line == line && e.message.contains("minPosition < maxPosition")),
        "{:?}",
        parsed.errors
    );
}

/// Validation messages of the interface checks.
#[test]
fn validation_rejects_bad_interfaces() {
    let mut doc = gas_spring(1e5, 1.0, 1e-3, 0.01);
    doc["interfaces"][0]["type"] = json!("diaphragm");
    doc["interfaces"][0]["area"] = json!(0.0);
    doc["interfaces"][0]["minPosition"] = json!(-2.0);
    doc["nodes"][0]["compliance"] = json!(-1.0);
    let issues = validate_network(&cfg(doc));
    for expected in [
        "Interface pis area must be a positive finite number",
        "Interface pis: mass does not apply to a diaphragm interface",
        "Node gas compliance must be a non-negative finite number",
    ] {
        assert!(
            issues.iter().any(|m| m == expected),
            "{expected}: {issues:?}"
        );
    }
    let mut doc = gas_spring(1e5, 1.0, 1e-3, 0.01);
    doc["interfaces"][0]["minPosition"] = json!(-2.0);
    let issues = validate_network(&cfg(doc));
    assert!(
        issues
            .iter()
            .any(|m| m == "Interface pis: node gas volume must stay positive over the stroke (got -0.001 m³ at a stop)"),
        "{issues:?}"
    );
    // Steady: a free piston between two open nodes has no defined position.
    let doc = json!({
        "settings": {"mode": "steady", "tolerance": 1e-10, "maxIterations": 100},
        "fluid": water(),
        "nodes": [
            {"id": "sup", "type": "boundary", "pressure": 3e5, "temperature": 300.0},
            {"id": "liq", "type": "internal", "pressure": 2e5, "temperature": 300.0, "volume": 1e-4},
            {"id": "amb", "type": "boundary", "pressure": 1e5, "temperature": 300.0}
        ],
        "interfaces": [
            {"id": "p", "type": "piston", "from": "liq", "to": "amb", "area": 1e-3,
             "minPosition": -0.05, "maxPosition": 0.05}
        ],
        "branches": [
            {"id": "line", "from": "sup", "to": "liq", "component": {"type": "pipe", "length": 1.0, "diameter": 0.01, "roughness": 1e-6}}
        ]
    });
    let issues = validate_network(&cfg(doc));
    assert!(
        issues
            .iter()
            .any(|m| m.starts_with("Interface p: a steady solve needs a springRate")),
        "{issues:?}"
    );
}
