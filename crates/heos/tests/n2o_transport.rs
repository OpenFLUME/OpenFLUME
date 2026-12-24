//! Nitrous oxide viscosity and thermal conductivity: the REFPROP 10
//! extended corresponding-states model of M. L. Huber, NISTIR 8209 (2018),
//! doi:10.6028/NIST.IR.8209, §6.11.2, which CoolProp does not have.
//!
//! References:
//!
//! - NISTIR 8209 Table 7 (viscosity) and Table 8 (thermal conductivity),
//!   the check values at T = 278.6 K, ρ = 20.524 mol/dm³;
//! - REFPROP 10 output from the NIST Chemistry WebBook (SRD 69,
//!   <https://webbook.nist.gov/chemistry/fluid/>, fluid C10024972, retrieved
//!   2026-12-22, 8 significant digits), which evaluates the same model.
//!
//! The model's own uncertainty (k = 2, NISTIR 8209 §6.11.2) is 5 % for the
//! gas, 10 % for the saturated liquid viscosity and 5 % for the liquid
//! conductivity above 277 K below 35 MPa. NISTIR 8209 shows the deviations
//! from experimental data only as plots (Figures 183–186), so the
//! comparison with experiment rests on reproducing REFPROP 10.

use openflume_heos::{Fluid, HeosState, InputPair, TabularConfig, TabularFluid, TabularState};
use std::sync::Arc;

fn at(t: f64, rhomolar: f64) -> HeosState {
    let mut s = HeosState::by_name("NitrousOxide").unwrap();
    s.update(InputPair::DmolarT, rhomolar, t).unwrap();
    s
}

fn rel(a: f64, b: f64) -> f64 {
    ((a - b) / b).abs()
}

/// NISTIR 8209 Table 7 and Table 8 at T = 278.6 K, ρ = 20.524 mol/dm³
/// (0.9 Tc, 0.9 pc).
#[test]
fn reproduces_the_nistir_8209_check_values() {
    // Dilute gas η* = 13.86694 µPa·s (Table 7): the zero-density limit.
    let eta_star = at(278.6, 1e-6).viscosity().unwrap() * 1e6;
    assert!((eta_star - 13.86694).abs() <= 0.5e-5, "eta* = {eta_star}");
    let mut s = at(278.6, 20524.0);
    // η = 90.96945 µPa·s (Table 7). The port gives 90.969471 µPa·s: its
    // residual Δη = 77.102531 µPa·s against the printed 77.10251, 2.7e-7
    // relative. The cause is not identified; the WebBook's liquid values
    // show the same 2e-7 to 6e-7 offset (`agrees_with_refprop_10`).
    let eta = s.viscosity().unwrap() * 1e6;
    assert!(rel(eta, 90.96945) <= 3e-7, "eta = {eta}");
    // λ = 100.6284 mW/(m·K) (Table 8), to the printed digits. NISTIR 8209
    // does not print the Olchowy–Sengers amplitude R_D: 1.02 gives this
    // total, CoolProp's default 1.03 gives 100.6404.
    let lambda = s.conductivity().unwrap() * 1e3;
    assert!((lambda - 100.6284).abs() <= 0.5e-4, "lambda = {lambda}");
}

/// REFPROP 10 (NIST WebBook): T [K], ρ [mol/dm³], η [µPa·s],
/// λ [W/(m·K)], and the region the state tests.
const WEBBOOK: &[(f64, f64, f64, f64, &str)] = &[
    (
        182.33050,
        28.113399,
        320.82094,
        0.20684534,
        "sat. liquid, triple point",
    ),
    (
        182.33050,
        0.059337705,
        9.0689285,
        0.0087472441,
        "sat. vapor, triple point",
    ),
    (199.76772, 26.926037, 238.48704, 0.18543072, "sat. liquid"),
    (199.76772, 0.14594740, 10.031671, 0.010003888, "sat. vapor"),
    (230.03477, 24.670910, 156.37564, 0.14961546, "sat. liquid"),
    (230.03477, 0.49636052, 11.855496, 0.012627577, "sat. vapor"),
    (259.92291, 22.023102, 108.56653, 0.11575962, "sat. liquid"),
    (259.92291, 1.3052079, 14.023340, 0.016401101, "sat. vapor"),
    (279.94898, 19.783424, 83.893336, 0.094086660, "sat. liquid"),
    (279.94898, 2.3697132, 15.976711, 0.020914648, "sat. vapor"),
    (299.98233, 16.469860, 59.206138, 0.074237857, "sat. liquid"),
    (299.98233, 4.6068690, 19.448691, 0.033995530, "sat. vapor"),
    (304.99126, 15.025140, 51.197398, 0.072241191, "sat. liquid"),
    (304.99126, 5.8078076, 21.354679, 0.045742115, "sat. vapor"),
    (308.76566, 12.789439, 41.086855, 0.093755286, "sat. liquid"),
    (308.76566, 7.8569390, 25.015331, 0.066134102, "sat. vapor"),
    (
        309.29737,
        11.844352,
        37.460407,
        0.096926017,
        "sat. liquid, λc limited",
    ),
    (
        309.29737,
        8.7654754,
        26.893185,
        0.071508499,
        "sat. vapor, λc limited",
    ),
    (260.0, 0.50789424, 13.355804, 0.014894841, "vapor, 1 MPa"),
    (260.0, 22.819329, 119.26248, 0.12511982, "liquid, 10 MPa"),
    (260.0, 23.587308, 130.99373, 0.13496578, "liquid, 20 MPa"),
    (300.0, 0.90531010, 15.616551, 0.018660006, "vapor, 2 MPa"),
    (300.0, 18.406965, 72.399688, 0.084026037, "liquid, 10 MPa"),
    (300.0, 21.402408, 99.743436, 0.11028942, "liquid, 30 MPa"),
    (
        311.0,
        7.9606494,
        25.332159,
        0.067075059,
        "ρ < ρc, λc limited",
    ),
    (
        311.0,
        9.0929951,
        27.705897,
        0.073807984,
        "ρ < ρc, λc limited",
    ),
    (
        311.0,
        10.930162,
        34.339045,
        0.090107080,
        "ρ > ρc, λc limited",
    ),
    (311.0, 12.696231, 40.758544, 0.079012280, "ρ > ρc"),
    (
        320.0,
        7.6503709,
        25.202213,
        0.049913179,
        "8.41 MPa, below the switch",
    ),
    (
        320.0,
        7.6921011,
        26.140571,
        0.050750122,
        "8.42 MPa, above the switch",
    ),
    (350.0, 0.35521600, 17.497310, 0.022083290, "gas, 1 MPa"),
    (350.0, 11.487159, 37.439173, 0.054730954, "15 MPa"),
    (350.0, 17.395746, 65.963009, 0.079502579, "30 MPa"),
    (
        400.0,
        3.0668377,
        22.186791,
        0.030817383,
        "8.41 MPa, below the switch",
    ),
    (
        400.0,
        3.0712633,
        22.310906,
        0.030998145,
        "8.42 MPa, above the switch",
    ),
    (400.0, 13.260828, 45.637498, 0.061965184, "30 MPa"),
    (500.0, 0.24260038, 23.714385, 0.034743601, "gas, 1 MPa"),
    (500.0, 5.5018598, 29.496064, 0.043684883, "20 MPa"),
];

/// The port evaluates the model as REFPROP 10 does: the liquid at the exact
/// conformal state, the vapor-like region at θ = φ = 1, the switch between
/// them, and the near-critical limit on λc. Tolerance 2e-6 relative: over
/// 2927 WebBook states (the saturation line from 182.33 to 309.45 K and 27
/// isotherms from 250 to 500 K up to 30 MPa) the largest deviation is
/// 1.6e-6.
#[test]
fn agrees_with_refprop_10() {
    for &(t, rho, eta, lambda, what) in WEBBOOK {
        let mut s = at(t, rho * 1e3);
        let (e, l) = (s.viscosity().unwrap() * 1e6, s.conductivity().unwrap());
        assert!(
            rel(e, eta) <= 2e-6,
            "{t} K, {rho} mol/dm3 ({what}): eta {e} vs {eta}"
        );
        assert!(
            rel(l, lambda) <= 2e-6,
            "{t} K, {rho} mol/dm3 ({what}): lambda {l} vs {lambda}"
        );
    }
}

/// Saturated liquid and vapor from the QT flash, 185–309 K: finite,
/// positive, liquid above vapor, the liquid viscosity falling and the vapor
/// viscosity rising with temperature. Each phase is continuous up to the
/// saturation line: a single-phase state 1e-6 inside the phase differs from
/// the saturated value by less than 1e-4 relative.
#[test]
fn saturated_liquid_and_vapor() {
    let mut prev: Option<(f64, f64)> = None;
    for i in 0..=62 {
        let t = 185.0 + 2.0 * i as f64;
        let mut phase = [(0.0, 0.0, 0.0); 2];
        for (q, out) in [(0.0, 0), (1.0, 1)] {
            let mut s = HeosState::by_name("NitrousOxide").unwrap();
            s.update(InputPair::QT, q, t).unwrap();
            let (mu, k, rho) = (
                s.viscosity().unwrap(),
                s.conductivity().unwrap(),
                s.rhomolar(),
            );
            assert!(
                mu.is_finite() && mu > 0.0 && k.is_finite() && k > 0.0,
                "{t} K q={q}"
            );
            phase[out] = (mu, k, rho);
            // Into the phase: compressed liquid, expanded vapor.
            let inside = if q == 0.0 { 1.0 + 1e-6 } else { 1.0 - 1e-6 };
            let mut s1 = at(t, rho * inside);
            let (mu1, k1) = (s1.viscosity().unwrap(), s1.conductivity().unwrap());
            assert!(rel(mu1, mu) < 1e-4, "{t} K q={q}: mu {mu1} vs {mu}");
            assert!(rel(k1, k) < 1e-4, "{t} K q={q}: k {k1} vs {k}");
        }
        let ((mu_l, k_l, _), (mu_v, k_v, _)) = (phase[0], phase[1]);
        assert!(mu_l > mu_v && k_l > k_v, "{t} K");
        if let Some((pl, pv)) = prev {
            assert!(mu_l < pl && mu_v > pv, "{t} K: mu_l {mu_l} mu_v {mu_v}");
        }
        prev = Some((mu_l, mu_v));
    }
}

/// Every PT state of the EOS range (182.33–525 K, 100 Pa to 50 MPa) has
/// finite, positive transport properties: the exact conformal-state solver
/// fails in the dilute gas, where REFPROP's θ = φ = 1 applies.
#[test]
fn defined_over_the_eos_range() {
    for it in 0..=34 {
        let t = 183.0 + it as f64 * 10.0;
        for ip in 0..=28 {
            let p = 1e2 * openflume_heos::math::pow(10.0, ip as f64 * (5.7 / 28.0));
            let mut s = HeosState::by_name("NitrousOxide").unwrap();
            if s.update(InputPair::PT, p, t).is_err() {
                continue;
            }
            let (mu, k) = (s.viscosity(), s.conductivity());
            assert!(
                matches!(mu, Ok(m) if m.is_finite() && m > 0.0)
                    && matches!(k, Ok(k) if k.is_finite() && k > 0.0),
                "{t} K, {p} Pa: {mu:?} {k:?}"
            );
        }
    }
}

/// The tabular backend's transport against HEOS within its μ / k target,
/// 1e-5 relative (`docs/dev/tabular-backend.md`, `tabular_accuracy.rs`),
/// at liquid, vapor, near-switch and supercritical states.
#[test]
fn tabular_matches_heos() {
    let tab = Arc::new(
        TabularFluid::new(
            Fluid::by_name("NitrousOxide").unwrap(),
            TabularConfig::default(),
        )
        .unwrap(),
    );
    for (p, t) in [
        (5.0e6, 250.0),
        (1.0e5, 250.0),
        (4.0e6, 300.0),
        (8.0e6, 300.0),
        (8.3e6, 330.0),
        (8.6e6, 330.0),
        (2.0e7, 400.0),
        (1.0e6, 500.0),
    ] {
        let mut s = TabularState::new(tab.clone());
        let mut h = HeosState::by_name("NitrousOxide").unwrap();
        s.update(InputPair::PT, p, t).unwrap();
        h.update(InputPair::PT, p, t).unwrap();
        let (sm, hm) = (s.viscosity().unwrap(), h.viscosity().unwrap());
        let (sk, hk) = (s.conductivity().unwrap(), h.conductivity().unwrap());
        assert!(rel(sm, hm) <= 1e-5, "{p} Pa, {t} K: mu {sm} vs {hm}");
        assert!(rel(sk, hk) <= 1e-5, "{p} Pa, {t} K: k {sk} vs {hk}");
    }
}

/// The vapor-like region of REFPROP 10's conformal state (θ = φ = 1 where
/// ρ < ρc and p ρc0 Tc0/(ρc Tc) < 1.1 pc0) makes μ and k discontinuous
/// above Tc, a known limitation (user manual §5.4). The test walks 10 mK
/// steps to 330 K and 0.5 K steps to 525 K. On 1 mK steps from 309.53 K:
/// across ρc = 10270 mol/m³ μ steps by 5.22 % and k by
/// 4.29 %, largest next to Tc; across 1.1 pc0 ρc Tc/(ρc0 Tc0) = 8.4132 MPa
/// μ steps by 4.90 % (316.8 K, next to the corner where that isobar meets
/// ρc) and k by 1.38 % (327.6 K). The bounds are those maxima rounded up.
#[test]
fn the_conformal_switch_steps_are_bounded() {
    let (tc, rhoc) = (309.52, 10270.0);
    let p_switch = 1.1 * 3.3958e6 * rhoc * tc / (11183.9015 * 126.192);
    let step = |a: &mut HeosState, b: &mut HeosState| {
        (
            rel(a.viscosity().unwrap(), b.viscosity().unwrap()),
            rel(a.conductivity().unwrap(), b.conductivity().unwrap()),
        )
    };
    let pt = |p: f64, t: f64| {
        let mut s = HeosState::by_name("NitrousOxide").unwrap();
        s.update(InputPair::PT, p, t).unwrap();
        s
    };
    let temperatures = (0..2047)
        .map(|i| 309.53 + i as f64 * 0.01)
        .chain((0..=390).map(|i| 330.0 + i as f64 * 0.5));
    let (mut rho_mu, mut rho_k, mut p_mu, mut p_k) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for t in temperatures {
        // ±1e-9 in ρ and ±1e-5 in p bracket the switch; the smooth change
        // of μ and k across either bracket is below 1e-6.
        let mut below = at(t, rhoc * (1.0 - 1e-9));
        if below.p() < p_switch * (1.0 - 1e-5) {
            let (m, k) = step(&mut below, &mut at(t, rhoc * (1.0 + 1e-9)));
            rho_mu = rho_mu.max(m);
            rho_k = rho_k.max(k);
        }
        let (mut lo, mut hi) = (
            pt(p_switch * (1.0 - 1e-5), t),
            pt(p_switch * (1.0 + 1e-5), t),
        );
        if hi.rhomolar() < rhoc {
            let (m, k) = step(&mut lo, &mut hi);
            p_mu = p_mu.max(m);
            p_k = p_k.max(k);
        }
    }
    assert!(rho_mu > 0.05 && rho_mu <= 0.053, "μ across ρc {rho_mu:e}");
    assert!(rho_k > 0.04 && rho_k <= 0.043, "k across ρc {rho_k:e}");
    assert!(p_mu > 0.045 && p_mu <= 0.050, "μ across 8.41 MPa {p_mu:e}");
    assert!(p_k > 0.013 && p_k <= 0.014, "k across 8.41 MPa {p_k:e}");
}
