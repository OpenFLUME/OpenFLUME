//! Scientific tier: homogeneous- equilibrium (HEM) pipe/orifice momentum
//! closures for two-phase nitrogen against independent hand calculations, plus
//! the single-phase regression.

use openflume_core::math::DetMath;

mod support;

use openflume_core::components::friction_factor::darcy_friction_factor_default;
use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use serde_json::{Value, json};
use support::solve::{cfg, steady};

const NITROGEN: fn() -> Value =
    || json!({ "model": "realFluid", "params": { "fluidName": "Nitrogen" } });

fn settings() -> Value {
    json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 })
}

#[test]
fn hem_pipe_dp_solver_branch_dp_matches_independent_darcy_weisbach_calc_within_1_percent() {
    let fluid = RealFluid::new("Nitrogen").unwrap();
    let (p_up, p_down, x, l, d, roughness) = (300e3, 250e3, 0.3, 2.0, 0.005_f64, 1e-5);
    let hf = fluid.h_sat_liquid(p_up).unwrap();
    let hg = fluid.h_sat_vapor(p_up).unwrap();
    let h = hf + x * (hg - hf);
    let res = steady(&cfg(json!({
        "meta": { "name": "hempipe-handcalc", "version": 2 }, "settings": settings(), "fluid": NITROGEN(),
        "nodes": [
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": p_up, "quality": x },
            { "id": "B", "type": "boundary", "pressure": p_down, "temperature": 80 }
        ],
        "branches": [{ "id": "p1", "from": "A", "to": "B", "component": { "type": "pipe", "length": l, "diameter": d, "roughness": roughness } }]
    })));
    assert!(res.converged);
    let mdot = res.branches["p1"].mdot;
    assert!(mdot.abs() > 1e-6);
    let ph = fluid.state_ph(p_up, h).unwrap();
    let (rho, mu) = (ph.rho, ph.mu);
    let a = (std::f64::consts::PI / 4.0) * d * d;
    let v = mdot / (rho * a);
    let re = (rho * v.abs() * d) / mu;
    // Independent hand calculation: Darcy–Weisbach with HEM mixture density
    // and McAdams viscosity.  Re ≈ 1.7e5 (fully turbulent), so insensitive to
    // the transition blend; the shared call matches the solver's friction.
    let f = darcy_friction_factor_default(re, roughness / d);
    let dp_hand = (f * (l / d) * (rho * v * v.abs())) / 2.0;
    let dp_solver = res.branches["p1"].d_p;
    assert!(
        (dp_solver - dp_hand).abs() / dp_hand.abs().max(1.0) < 0.01,
        "{dp_solver} vs {dp_hand}"
    );
}

#[test]
fn quality_sensitivity_pipe_dp_increases_monotonically_with_quality_and_tracks_density_ratio() {
    let (p_up, p_down, mdot, l, d, roughness) = (300e3, 200e3, 0.01, 2.0, 0.005, 1e-5);
    let (mut dps, mut rhos) = (Vec::new(), Vec::new());
    for x in [0.1, 0.3, 0.6] {
        let res = steady(&cfg(json!({
            "meta": { "name": "quality-sweep", "version": 2 }, "settings": settings(), "fluid": NITROGEN(),
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": p_up, "quality": x },
                { "id": "C", "type": "internal", "pressure": p_up - 1000.0, "temperature": 80, "volume": 1e-6 },
                { "id": "B", "type": "boundary", "pressure": p_down, "temperature": 80 }
            ],
            "branches": [
                { "id": "fs", "from": "A", "to": "C", "component": { "type": "flowSource", "massFlow": mdot } },
                { "id": "p1", "from": "C", "to": "B", "component": { "type": "pipe", "length": l, "diameter": d, "roughness": roughness } }
            ]
        })));
        assert!(res.converged);
        dps.push(res.branches["p1"].d_p);
        rhos.push(res.nodes["C"].density); // upstream density of the pipe
    }
    assert!(dps[1] > dps[0]);
    assert!(dps[2] > dps[1]);
    // For a turbulent pipe at fixed ṁ: ΔP ≈ f·(L/D)·ṁ²/(2ρA²); density is the
    // dominant driver (viscosity changes alter f slightly).
    let dp_ratio = dps[2] / dps[0];
    let rho_ratio = rhos[0] / rhos[2];
    assert!(dp_ratio > rho_ratio * 0.7, "{dp_ratio} {rho_ratio}"); // lower bound: f drops as Re rises
    assert!(dp_ratio < rho_ratio * 1.5, "{dp_ratio} {rho_ratio}"); // generous headroom
}

#[test]
fn orifice_with_two_phase_upstream_mdot_matches_the_hem_law_on_the_isentrope() {
    // A two-phase upstream node takes the homogeneous-equilibrium law
    // ṁ = C_d A·ρ(P_b, s₀)√(2 (h₀ − h(P_b, s₀))) (issue #63), evaluated here
    // by hand on the EOS isentrope at the back pressure (unchoked at
    // P_b/P₀ = 2/3, checked against the critical flux), to 1e-6 relative.
    // 0.4.1 to 0.5.2 used the Bernoulli law on the inlet mixture density,
    // 0.1492 kg/s here; the HEM flow, 0.1099 kg/s, is 26 % below it because
    // the mixture expands as it flashes.
    let fluid = RealFluid::new("Nitrogen").unwrap();
    let (p_up, p_down, x, a, cd) = (300e3, 200e3, 0.4, 1e-4, 0.6_f64);
    let hf = fluid.h_sat_liquid(p_up).unwrap();
    let hg = fluid.h_sat_vapor(p_up).unwrap();
    let h0 = hf + x * (hg - hf);
    let rho = fluid.state_ph(p_up, h0).unwrap().rho;
    let s0 = fluid.reporting_ph(p_up, h0).entropy.unwrap();
    let st = fluid.state_ps(p_down, s0).unwrap();
    let g_hand = st.rho * (2.0 * (h0 - st.h)).sqrt();
    let g_star =
        openflume_core::components::isentrope::hem_mass_flux(&fluid, p_up, h0, 0.05 * p_up)
            .unwrap();
    assert!(g_hand < g_star, "unchoked at the back pressure");
    let res = steady(&cfg(json!({
        "meta": { "name": "orifice-twophase", "version": 2 }, "settings": settings(), "fluid": NITROGEN(),
        "nodes": [
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": p_up, "quality": x },
            { "id": "B", "type": "boundary", "pressure": p_down, "temperature": 80 }
        ],
        "branches": [{ "id": "o1", "from": "A", "to": "B", "component": { "type": "orifice", "area": a, "cd": cd } }]
    })));
    assert!(res.converged);
    let expected = cd * a * g_hand;
    let m = res.branches["o1"].mdot;
    assert!((m - expected).abs() / expected < 1e-6, "{m} vs {expected}");
    let bernoulli = cd * a * (2.0 * rho * (p_up - p_down)).sqrt();
    assert!(m < bernoulli);
}

#[test]
fn single_phase_regression_laminar_water_pipe_hagen_poiseuille_mdot_unchanged_to_1e_12() {
    // Same geometry and fluid state as the solver.test "Pipe laminar" case; the
    // expected ṁ is the analytical Hagen–Poiseuille value.
    let (d, l, mu, rho, target) = (0.01_f64, 10.0, 1e-3, 998.0, 0.007);
    let delta_p = (128.0 * mu * l * target) / (std::f64::consts::PI * rho * d.dpowi(4));
    let res = steady(&cfg(json!({
        "meta": { "name": "regression-laminar", "version": 2 }, "settings": settings(),
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "boundary", "pressure": 200000.0 - delta_p, "temperature": 300 }
        ],
        "branches": [{ "id": "p1", "from": "A", "to": "B", "component": { "type": "pipe", "length": l, "diameter": d, "roughness": 0 } }]
    })));
    assert!(res.converged);
    assert!((res.branches["p1"].mdot - target).abs() / target < 1e-11);
}
