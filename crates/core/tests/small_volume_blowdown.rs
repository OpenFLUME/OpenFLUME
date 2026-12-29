//! A small gas volume drained through an orifice in a network whose flows
//! are milligrams per second (issue #91).
//!
//! The repro: a 0.1 L helium line at 2.1 MPa and 298.15 K drains through a
//! 3e-9 m² orifice (C_d = 1) into a 1.5 MPa boundary, subcritical (pressure
//! ratio 0.71 against helium's critical 0.487), fixed dt = 0.1 s,
//! tolerance 1e-6.  Before the fix every step from the second on returned
//! its warm start: the line held 2094590.5 Pa while the orifice passed
//! 5.150474e-6 kg/s, the mass error of the step was 1.000 of ṁ·dt, and the
//! step was certified on a scaled residual of 8.04e-4 against the 1e-3 bar.
//!
//! The reference is the adiabatic blowdown of a uniform volume: the gas left
//! in the volume expands isentropically, and the orifice passes the
//! Saint-Venant–Wantzel isentropic mass flux
//! ṁ = C_d·A·√(2ρP·γ/(γ−1)·[(P_b/P)^(2/γ) − (P_b/P)^((γ+1)/γ)])
//! (B. de Saint-Venant and L. Wantzel, "Mémoire et expériences sur
//! l'écoulement de l'air", J. École Polytechnique 16, 1839, 85–122).
//! With ρ = ρ₀(P/P₀)^(1/γ) and m = ρV the pressure obeys
//! dP/dt = −γ·P·ṁ/(ρV), integrated here with RK4 onto the solver's times.
//! The ideal-gas isentrope is the reference for a real-fluid helium line: at
//! 2.1 MPa and 298 K helium has Z − 1 ≈ 0.010 (second virial coefficient
//! B ≈ 11.8 cm³/mol), which bounds how closely the two can agree.

mod support;

use openflume_core::math::DetMath;
use openflume_core::schema::TransientResult;
use openflume_core::text::parse_text;
use support::solve::transient;

const P0: f64 = 2.1e6; // Pa
const T0: f64 = 298.15; // K
const P_SINK: f64 = 1.5e6; // Pa
const VOLUME: f64 = 1e-4; // m³
const AREA: f64 = 3e-9; // m²
const DT: f64 = 0.1; // s
const GAMMA: f64 = 5.0 / 3.0;

fn drain(volume: f64, area: f64) -> TransientResult {
    let text = format!(
        r#"// Fluid Network config v2
network "orifice drain" {{
settings: {{"mode":"transient","dt":{DT},"endTime":5,"timeStepping":"fixed","tolerance":1e-6,"maxIterations":100,"relaxation":1}}
fluid: {{"model":"realFluid","params":{{"fluidName":"Helium"}}}}
node "line" internal @ (0, 0) data: {{"pressure":{P0},"temperature":{T0},"volume":{volume}}}
node "sink" boundary @ (200, 0) data: {{"pressure":{P_SINK},"temperature":{T0}}}
branch "ORF": "line" -> "sink" orifice data: {{"area":{area},"cd":1,"initialMdot":0}}
}}
"#
    );
    let parsed = parse_text(&text);
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    transient(&parsed.config.expect("valid model"))
}

/// Mass error of each step, (V·Δρ + ṁ·dt)/(ṁ·dt): 0 when the line loses
/// what the orifice passes, 1 when it loses nothing.
fn step_mass_errors(r: &TransientResult, volume: f64) -> Vec<f64> {
    let rho = &r.nodes["line"].density;
    let mdot = &r.branches["ORF"].mdot;
    (1..r.times.len())
        .map(|k| {
            let out = mdot[k] * DT;
            (volume * (rho[k] - rho[k - 1]) + out) / out
        })
        .collect()
}

/// dP/dt of the adiabatic ideal-gas blowdown \[Pa/s\] (module docs).
fn dp_dt(p: f64, rho0: f64) -> f64 {
    let rho = rho0 * (p / P0).dpowf(1.0 / GAMMA);
    let r = P_SINK / p;
    let flux = 2.0 * rho * p * GAMMA / (GAMMA - 1.0)
        * (r.dpowf(2.0 / GAMMA) - r.dpowf((GAMMA + 1.0) / GAMMA));
    let mdot = AREA * flux.sqrt();
    -GAMMA * p * mdot / (rho * VOLUME)
}

/// The reference pressure at each of `times` \[Pa\].
fn reference_pressure(times: &[f64], rho0: f64) -> Vec<f64> {
    let mut p = P0;
    let mut t = 0.0;
    let mut out = vec![p];
    for &ti in &times[1..] {
        let n = 20;
        let h = (ti - t) / f64::from(n);
        for _ in 0..n {
            let k1 = dp_dt(p, rho0);
            let k2 = dp_dt(p + 0.5 * h * k1, rho0);
            let k3 = dp_dt(p + 0.5 * h * k2, rho0);
            let k4 = dp_dt(p + h * k3, rho0);
            p += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
        }
        t = ti;
        out.push(p);
    }
    out
}

#[test]
fn the_drained_line_conserves_mass_on_every_step() {
    let r = drain(VOLUME, AREA);
    assert!(r.converged);
    assert_eq!(r.times.len(), 51);
    // Measured ≤ 1.2e-12 (tabular and HEOS); before the fix 1.000 on 49 of
    // the 50 steps.  The bar is round-off of a 5e-7 kg step against a
    // 3.4e-4 kg line.
    for (k, e) in step_mass_errors(&r, VOLUME).iter().enumerate() {
        assert!(e.abs() < 1e-9, "step {}: mass error {e:e}", k + 1);
    }
    // No step returns the state of the step before it.
    let p = &r.nodes["line"].pressure;
    for k in 1..p.len() {
        assert!(p[k] < p[k - 1], "step {k}: P = {} Pa is frozen", p[k]);
    }
}

#[test]
fn the_drained_line_follows_the_adiabatic_blowdown() {
    let r = drain(VOLUME, AREA);
    let line = &r.nodes["line"];
    // The reference starts from the solver's own initial density (the real
    // helium ρ(P₀, T₀) = 3.357 kg/m³, Z = 1.010), so the comparison isolates
    // the trajectory.
    let reference = reference_pressure(&r.times, line.density[0]);
    // Pressure drop P₀ − P against the reference: measured worst 0.71 % of
    // the drop (backward Euler at dt = 0.1 s, 1/650 of the 65 s mass time
    // constant, and the helium Z − 1 ≈ 1 %); bar 2 % of the drop.  Before
    // the fix the line froze after the first step: at t = 5 s it had dropped
    // 5.4 kPa against the reference 235 kPa.
    for k in 1..r.times.len() {
        let drop = P0 - line.pressure[k];
        let drop_ref = P0 - reference[k];
        assert!(
            (drop - drop_ref).abs() < 0.02 * drop_ref,
            "t = {} s: drop {drop} Pa, reference {drop_ref} Pa",
            r.times[k]
        );
    }
    // The isentrope T/T₀ = (P/P₀)^((γ−1)/γ): measured within 9e-5; bar 1e-3
    // (helium's departure from the ideal-gas isentrope at Z − 1 ≈ 1 %).
    for (t, p) in line.temperature.iter().zip(&line.pressure) {
        let t_ref = T0 * (p / P0).dpowf((GAMMA - 1.0) / GAMMA);
        assert!(
            (t / t_ref - 1.0).abs() < 1e-3,
            "T = {t} K at P = {p} Pa, isentrope {t_ref} K"
        );
    }
}

#[test]
fn the_freeze_threshold_volumes_conserve_mass() {
    // The issue's sweep: frozen or mass-losing steps at 0.1 L with 3e-10,
    // 1e-9 and 3e-8 m², and at 1 L and 2 L with 3e-9 m² (up to 49 of 50
    // steps with a mass error above 1e-3).  A step whose flow has fallen
    // below one ulp of the line's mass per step (the 3e-8 m² line reaches
    // the sink pressure at t ≈ 2.8 s) carries no resolvable mass and is
    // judged by its absolute error: below 1e-15 kg against a 3.6e-4 kg line.
    for (volume, area) in [
        (1e-4, 3e-10),
        (1e-4, 1e-9),
        (1e-4, 3e-8),
        (1e-3, 3e-9),
        (2e-3, 3e-9),
    ] {
        let r = drain(volume, area);
        assert!(r.converged, "V = {volume} m³, A = {area} m²");
        let rho = &r.nodes["line"].density;
        let mdot = &r.branches["ORF"].mdot;
        for k in 1..r.times.len() {
            let out = mdot[k] * DT;
            let err = volume * (rho[k] - rho[k - 1]) + out;
            assert!(
                err.abs() < 1e-9 * out || err.abs() < 1e-15,
                "V = {volume} m³, A = {area} m², step {k}: mass error {err:e} kg of {out:e} kg"
            );
        }
    }
}
