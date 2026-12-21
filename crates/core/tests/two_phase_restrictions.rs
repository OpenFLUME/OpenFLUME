//! Orifice and valve fed by a two-phase mixture: the homogeneous-equilibrium
//! (HEM) flow law on the real-fluid isentrope, choked at the critical flux,
//! and the upstream density of a restriction in every solve mode.
//!
//! References:
//! * Dyer, Zilliac, Sadhwani, Karabeyoglu & Cantwell, "Modeling Feed System
//!   Flow Physics for Self-Pressurizing Propellants", AIAA 2007-5702, eq. 29
//!   (the HEM mass flux G(p) = ρ(p, s₀)·√(2 (h₀ − h(p, s₀)))).
//! * Simoneau, "Maximum Two-Phase Flow Rates of Subcooled Nitrogen Through a
//!   Sharp-Edged Orifice", NASA TM X-71760, 1975: the discharge coefficient
//!   G/√(2ρ₀(P₀ − P_b)) at the upstream density ρ₀.

mod support;

use openflume_core::components::isentrope::{hem_mass_flux, hem_mass_flux_with_partials};
use openflume_core::components::{Orifice, orifice_kappa};
use openflume_core::fluids::{FluidModel, FluidModelExt, RealFluid};
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::{
    ProbeOptions, SolverContext, StepState, build_solver_context, create_initial_state,
    probe_jacobians,
};
use openflume_heos::{HeosState, InputPair};
use serde_json::{Value, json};
use support::solve::{cfg, steady_json, transient_json};

const P0: f64 = 5.0e5;
const X0: f64 = 0.2;
const CD: f64 = 0.61;
const AREA: f64 = 1.0e-5;

fn nitrogen() -> RealFluid {
    RealFluid::new("Nitrogen").unwrap()
}

/// Enthalpy \[J/kg\] of nitrogen at `p` and quality `x`.
fn h_at_quality(f: &dyn FluidModel, p: f64, x: f64) -> f64 {
    let s = f.saturation(p).unwrap();
    s.hf + x * (s.hg - s.hf)
}

/// Independent HEM critical flux \[kg/(m²·s)\] and its pressure from
/// (p0, x0): a 2000-point scan of ρ(p, s₀)·√(2 (h₀ − h(p, s₀))) on
/// [0.05 p0, p0) refined by 80 golden-section steps, on the HEOS state
/// directly (the algorithm of the validation crate's `hem_critical_flux`
/// reference, from a quality inlet).  0.05 p0 = 25 kPa lies above the N₂
/// triple point (12.5 kPa) and well below p*.
fn reference_critical_flux(p0: f64, x0: f64) -> (f64, f64) {
    let mut st = HeosState::by_name("Nitrogen").unwrap();
    st.update(InputPair::PQ, p0, x0).unwrap();
    let (s0, h0) = (st.smass().unwrap(), st.hmass().unwrap());
    let mut g = |p: f64| -> f64 {
        st.update(InputPair::PSmass, p, s0).unwrap();
        let dh = h0 - st.hmass().unwrap();
        if dh > 0.0 {
            st.rhomass() * (2.0 * dh).sqrt()
        } else {
            0.0
        }
    };
    let (lo0, n) = (0.05 * p0, 2000.0);
    let at = |i: f64| lo0 + (p0 - lo0) * i / n;
    let (mut best, mut i_best) = (0.0, 1.0);
    for i in 0..2000 {
        let i = f64::from(i);
        let v = g(at(i));
        if v > best {
            best = v;
            i_best = i;
        }
    }
    let (mut lo, mut hi) = (at((i_best - 1.0).max(0.0)), at(i_best + 1.0));
    let phi = (5.0_f64.sqrt() - 1.0) / 2.0;
    for _ in 0..80 {
        let a = hi - phi * (hi - lo);
        let b = lo + phi * (hi - lo);
        if g(a) > g(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let p_star = 0.5 * (lo + hi);
    (g(p_star), p_star)
}

#[test]
fn hem_critical_flux_equals_an_independent_scan_of_the_isentrope() {
    // N₂ at 5 bar, x = 0.2 and 0.02.  Same EOS (HEOS), independent search:
    // G* agrees to 1e-6 relative (both searches resolve the flat maximum far
    // below that).
    let n2 = nitrogen();
    for x0 in [0.2, 0.02] {
        let h0 = h_at_quality(&n2, P0, x0);
        let (g_ref, p_star) = reference_critical_flux(P0, x0);
        let g = hem_mass_flux(&n2, P0, h0, 0.1 * P0).unwrap();
        assert!((g / g_ref - 1.0).abs() < 1e-6, "x0 {x0}: G* {g} vs {g_ref}");
        // Back pressure just below the reference p*: the same G*.
        let g_at = hem_mass_flux(&n2, P0, h0, 0.999 * p_star).unwrap();
        assert!((g_at / g_ref - 1.0).abs() < 1e-6, "x0 {x0}");
        // Choked: a lower back pressure does not change the flux (the
        // search interval changes, so to the search's 1e-9 resolution).
        let g_low = hem_mass_flux(&n2, P0, h0, 0.05 * P0).unwrap();
        assert!((g_low / g - 1.0).abs() < 1e-9, "x0 {x0}: {g_low} vs {g}");
    }
}

#[test]
fn hem_flux_reduces_to_bernoulli_at_a_small_pressure_drop() {
    // As ΔP → 0, ρ(p, s₀) → ρ₀ and h₀ − h → ΔP/ρ₀ (Gibbs, dh = dp/ρ at
    // constant s), so G → √(2 ρ₀ ΔP).  The first correction is of relative
    // order ΔP/(ρ₀ a²) with a the HEM sound speed (about 2e-4 at ΔP = 10 Pa
    // for N₂ at 5 bar, x = 0.2); held to 1e-3.
    let n2 = nitrogen();
    let h0 = h_at_quality(&n2, P0, X0);
    let rho0 = n2.state_ph(P0, h0).unwrap().rho;
    let dp = 10.0;
    let g = hem_mass_flux(&n2, P0, h0, P0 - dp).unwrap();
    let bernoulli = (2.0 * rho0 * dp).sqrt();
    assert!(
        (g / bernoulli - 1.0).abs() < 1e-3,
        "{g} vs {bernoulli} kg/(m²·s)"
    );
    // No flow without a drop.
    assert_eq!(hem_mass_flux(&n2, P0, h0, P0).unwrap(), 0.0);
}

#[test]
fn hem_flux_partials_match_central_differences_either_side_of_the_choke() {
    // Unchoked (back pressure 0.9 P0, above p*) all three partials are those
    // of G(p2); choked (0.2 P0) ∂G/∂p2 = 0 and the (p0, h0) partials follow
    // the maximum (envelope theorem).  Central differences with steps of
    // 1e-5 relative in p and 1 J/kg in h, compared to 1e-4 relative.
    let n2 = nitrogen();
    let h0 = h_at_quality(&n2, P0, X0);
    let (_, p_star) = reference_critical_flux(P0, X0);
    for p2 in [0.9 * P0, 0.2 * P0] {
        let (g, d) = hem_mass_flux_with_partials(&n2, P0, h0, p2).unwrap();
        assert_eq!(g, hem_mass_flux(&n2, P0, h0, p2).unwrap());
        let f = |p0: f64, h: f64, pb: f64| hem_mass_flux(&n2, p0, h, pb).unwrap();
        let (dp, dh) = (1e-5 * P0, 1.0);
        let fd = [
            (f(P0 + dp, h0, p2) - f(P0 - dp, h0, p2)) / (2.0 * dp),
            (f(P0, h0 + dh, p2) - f(P0, h0 - dh, p2)) / (2.0 * dh),
            (f(P0, h0, p2 + dp) - f(P0, h0, p2 - dp)) / (2.0 * dp),
        ];
        let scale = [g / P0, g / h0.abs(), g / P0];
        for k in 0..3 {
            assert!(
                (d[k] - fd[k]).abs() <= 1e-4 * d[k].abs().max(fd[k].abs()) + 1e-6 * scale[k],
                "p2 {p2} (p* {p_star}) partial {k}: analytic {} vs fd {}",
                d[k],
                fd[k]
            );
        }
        if p2 < p_star {
            assert_eq!(d[2], 0.0);
        } else {
            assert!(d[2] < 0.0);
        }
    }
}

/// Boundary (5 bar, x = 0.2) → `component` → boundary at `pb`.
fn quality_fed(component: Value, pb: f64) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "heos" } },
        "nodes": [
            { "id": "up", "type": "boundary", "pressure": P0, "quality": X0 },
            { "id": "dn", "type": "boundary", "pressure": pb, "temperature": 80.0 }
        ],
        "branches": [{ "id": "r", "from": "up", "to": "dn", "component": component, "initialMdot": 0.01 }]
    })
}

#[test]
fn a_two_phase_fed_orifice_and_valve_choke_at_the_hem_critical_flux() {
    // ṁ = C_d A·G*: the closure's own law, so the converged flow equals it to
    // the 1e-9 Pa-unit residual tolerance (1e-9 relative here), for every
    // back pressure below p* (≈ 0.6 P0).  The valve passes the same flux
    // through its effective area C_d A·position.  Without the HEM law
    // (OpenFLUME 0.5.2) the orifice was the Bernoulli row on the mixture
    // density with no choke: 0.0525 kg/s at 1 bar, 0.0415 kg/s at 2.5 bar.
    let n2 = nitrogen();
    let h0 = h_at_quality(&n2, P0, X0);
    let g_star = hem_mass_flux(&n2, P0, h0, 0.1 * P0).unwrap();
    for pb in [1.0e5, 1.5e5, 2.5e5] {
        let orifice = steady_json(quality_fed(
            json!({ "type": "orifice", "area": AREA, "cd": CD }),
            pb,
        ));
        assert!(orifice.converged);
        let m = orifice.branches["r"].mdot;
        let expected = CD * AREA * g_star;
        assert!(
            (m / expected - 1.0).abs() < 1e-9,
            "pb {pb}: {m} vs {expected} kg/s"
        );
        assert!(
            (orifice.branches["r"].d_p - (P0 - pb)).abs() < 1e-6,
            "reported dP is the endpoint drop"
        );
        let valve = steady_json(quality_fed(
            json!({ "type": "valve", "area": AREA, "cd": CD, "position": 0.5 }),
            pb,
        ));
        assert!(valve.converged);
        let mv = valve.branches["r"].mdot;
        assert!(
            (mv / (0.5 * expected) - 1.0).abs() < 1e-9,
            "valve pb {pb}: {mv}"
        );
    }
    // Unchoked (4.5 bar): ṁ = C_d A·G(P_b), below the Bernoulli flow on the
    // inlet mixture density (0.0186 kg/s at this drop) by the mixture's
    // compressibility.
    let r = steady_json(quality_fed(
        json!({ "type": "orifice", "area": AREA, "cd": CD }),
        4.5e5,
    ));
    let g = hem_mass_flux(&n2, P0, h0, 4.5e5).unwrap();
    let m = r.branches["r"].mdot;
    assert!((m / (CD * AREA * g) - 1.0).abs() < 1e-9, "{m}");
    let rho0 = n2.state_ph(P0, h0).unwrap().rho;
    assert!(m < CD * AREA * (2.0 * rho0 * 0.5e5).sqrt());
}

#[test]
fn a_liquid_fed_orifice_keeps_the_single_phase_law_at_the_back_pressure() {
    // Subcooled LN₂ (5 bar, 80 K; P_sat = 1.37 bar) into 1 bar, below P_sat:
    // the liquid jet flashes downstream of a sharp-edged orifice and does not
    // choke there (Simoneau, NASA TM X-71760, 1975), so the row stays the
    // single-phase law ṁ = C_d A Y √(2 ρ₁ ΔP) at the real back pressure, with
    // the liquid's κ = a²ρ/P (Y = 0.9988 here), to 1e-9 relative.
    let n2 = nitrogen();
    let rho1 = n2.density(P0, 80.0).unwrap();
    let kappa = orifice_kappa(&n2, P0, 80.0, rho1);
    assert!(kappa.is_some_and(|k| k > 100.0));
    let mut v = quality_fed(json!({ "type": "orifice", "area": AREA, "cd": CD }), 1.0e5);
    v["nodes"][0] = json!({ "id": "up", "type": "boundary", "pressure": P0, "temperature": 80.0 });
    let r = steady_json(v);
    assert!(r.converged);
    let expected = Orifice::new(AREA, CD).mass_flow_from_state(P0, 1.0e5, rho1, kappa);
    let m = r.branches["r"].mdot;
    assert!((m / expected - 1.0).abs() < 1e-9, "{m} vs {expected}");
}

/// Water at 20 bar, 300 K through `component` into steam at 1 bar, 400 K,
/// on the steady coupled-enthalpy path (kineticEnergy).
fn liquid_into_vapor(component: Value) -> Value {
    json!({
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 300, "kineticEnergy": true },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Water", "backend": "heos" } },
        "nodes": [
            { "id": "up", "type": "boundary", "pressure": 2.0e6, "temperature": 300.0 },
            { "id": "dn", "type": "boundary", "pressure": 1.0e5, "temperature": 400.0 }
        ],
        "branches": [{ "id": "r", "from": "up", "to": "dn", "component": component, "initialMdot": 0.1 }]
    })
}

#[test]
fn a_liquid_fed_valve_discharging_into_vapor_uses_the_upstream_density() {
    // ṁ = C_d A·pos·√(2 ρ₁ ΔP) with ρ₁ = 997.41 kg/m³ of the 300 K liquid
    // (Simoneau, TM X-71760): 0.37554 kg/s, to 1e-8 relative.  The
    // water stays liquid through the seat (T < T_sat(1 bar) = 373 K).
    // OpenFLUME 0.5.2 took the harmonic mean of the endpoint densities on
    // this path, 1.095 kg/m³ with the 0.548 kg/m³ steam, and passed
    // 0.012441 kg/s.
    let r = steady_json(liquid_into_vapor(
        json!({ "type": "valve", "area": 2.0e-5, "cd": 0.61, "position": 0.5 }),
    ));
    assert!(r.converged);
    let rho1 = r.nodes["up"].density;
    let expected = 0.61 * 2.0e-5 * 0.5 * (2.0 * rho1 * 1.9e6).sqrt();
    let m = r.branches["r"].mdot;
    assert!((m / expected - 1.0).abs() < 1e-8, "{m} vs {expected} kg/s");
    assert!((expected - 0.37554).abs() < 1e-5);
}

/// Saturated LN₂ boundary → orifice → internal node (volume 1 L) → pipe →
/// boundary, transient, the internal node two-phase.
fn ln2_line(component: Value, x_mid: f64) -> NetworkConfig {
    cfg(json!({
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.01, "tolerance": 1e-8, "maxIterations": 200 },
        "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen", "backend": "heos" } },
        "nodes": [
            { "id": "up", "type": "boundary", "pressure": P0, "quality": X0 },
            { "id": "mid", "type": "internal", "pressure": 3.0e5, "quality": x_mid, "volume": 1.0e-3 },
            { "id": "dn", "type": "boundary", "pressure": 1.2e5, "temperature": 80.0 }
        ],
        "branches": [
            { "id": "r", "from": "up", "to": "mid", "component": component.clone(), "initialMdot": 0.01 },
            { "id": "r2", "from": "mid", "to": "dn", "component": component, "initialMdot": 0.01 }
        ]
    }))
}

fn probe(ctx: &SolverContext, state: &StepState) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let p = probe_jacobians(
        ctx,
        state,
        ProbeOptions {
            dt: Some(0.01),
            t: Some(0.01),
            prev_state: Some(state),
        },
        None,
    )
    .unwrap();
    (p.hybrid.to_rows(), p.fd.to_rows())
}

#[test]
fn the_hem_row_jacobian_is_analytic_and_matches_finite_differences_across_the_choke() {
    // Momentum rows of both restrictions: `r` (boundary x = 0.2 → mid) and
    // `r2` (two-phase mid → 1.2 bar).  The mid pressure is set above and
    // below p* of `r`, so its row is unchoked and choked; `r2` is choked
    // throughout.  P and ṁ columns agree with the production forward FD to
    // 1e-4 relative; the h column to 5e-2 (the production FD h step carries
    // up to 1.6e-2 truncation in the dome, see analytic_jacobian.rs).
    for component in [
        json!({ "type": "orifice", "area": AREA, "cd": CD }),
        json!({ "type": "valve", "area": AREA, "cd": CD, "position": 0.7 }),
    ] {
        for p_mid in [4.2e5, 2.0e5] {
            let config = ln2_line(component.clone(), 0.3);
            let ctx = build_solver_context(&config).unwrap();
            let mut state = create_initial_state(&ctx, &config).unwrap();
            let i = ctx.node_index["mid"];
            let n2 = nitrogen();
            let h = h_at_quality(&n2, p_mid, 0.3);
            let ph = n2.state_ph(p_mid, h).unwrap();
            state.node_p[i] = p_mid;
            state.node_h.as_mut().unwrap()[i] = h;
            state.node_t[i] = ph.t;
            state.node_rho[i] = ph.rho;
            state.node_quality.as_mut().unwrap()[i] = ph.quality;
            state.mdots.fill(0.01);
            let (hybrid, fd) = probe(&ctx, &state);
            let n_h0 = ctx.n_int + ctx.n_branch;
            for row in [ctx.n_int, ctx.n_int + 1] {
                let scale = hybrid[row]
                    .iter()
                    .chain(&fd[row])
                    .fold(0.0_f64, |a, v| a.max(v.abs()));
                for k in 0..hybrid[row].len() {
                    let (a, b) = (hybrid[row][k], fd[row][k]);
                    let rel = if k >= n_h0 { 5e-2 } else { 1e-4 };
                    let tol = (rel * a.abs().max(b.abs())).max(1e-9 * scale);
                    assert!(
                        (a - b).abs() <= tol,
                        "{component} p_mid {p_mid} row {row} col {k}: analytic {a} vs fd {b}"
                    );
                }
            }
            // Analytic, not FD-patched: a patched entry would equal the FD
            // one bit for bit.
            for row in [ctx.n_int, ctx.n_int + 1] {
                assert!(hybrid[row].iter().zip(&fd[row]).any(|(a, b)| a != b));
            }
            // The upstream enthalpy moves `r2`'s row (G* depends on h₀).
            assert!(hybrid[ctx.n_int + 1][n_h0].abs() > 0.0);
        }
    }
}

#[test]
fn a_two_phase_line_transient_converges_with_the_choked_orifice() {
    // Quality-fed LN₂ blowdown into a 1 L volume and out to 1.2 bar, 50 steps
    // of 10 ms: every step converges, and the inflow never exceeds the
    // critical flow C_d A·G* of the inlet state (the choke bounds it).
    let mut v = serde_json::to_value(ln2_line(
        json!({ "type": "orifice", "area": AREA, "cd": CD }),
        0.3,
    ))
    .unwrap();
    v["settings"]["endTime"] = json!(0.5);
    let r = transient_json(v);
    assert!(r.converged);
    let n2 = nitrogen();
    let h0 = h_at_quality(&n2, P0, X0);
    let m_star = CD * AREA * hem_mass_flux(&n2, P0, h0, 0.1 * P0).unwrap();
    for &m in &r.branches["r"].mdot[1..] {
        assert!(m <= m_star * (1.0 + 1e-9), "{m} > {m_star}");
    }
}
