//! Unit tests of the Anzelius–Schumann closed form (port of `schumann.test.ts`).
//!
//! Reference values for `J(a, b) = Q₁(√(2b), √(2a))` come from an independent
//! 80-digit decimal evaluation of the Poisson-mixture series (python
//! decimal), which agrees with `scipy.stats.ncx2.sf(2a, 2, 2b)` to 3e-15
//! relative at every point below.  The test requires 1e-10 relative accuracy,
//! including the small values (1e-54) and the large arguments (a, b ~ 1e3).
//!
//! Plus the cross-check against the TypeScript implementation
//! (`golden/pure_cases.json`).

use openflume_core::math::DetMath;

mod support;

use openflume_validation::schumann::*;
use support::golden;

// [a, b, J(a, b)]
const REFERENCE: [(f64, f64, f64); 18] = [
    (0.3, 0.5, 0.8313205169908968),
    (2.0, 1.0, 0.39429685889233157),
    (5.0, 3.0, 0.2981933963739992),
    (10.0, 0.2, 0.0001773291515199951),
    (1.0, 8.0, 0.9973974918990147),
    (20.0, 15.0, 0.2230169880123561),
    (100.0, 90.0, 0.24528540778788624),
    (250.0, 300.0, 0.9844418084753743),
    (400.0, 380.0, 0.24250586642454308),
    (0.001, 2.0, 0.9998645970716757),
    (5.7, 2.6, 0.18061193924595495),
    (50.0, 1.0, 1.2172651930100624e-17),
    (0.01, 0.01, 0.990148347812305),
    (200.0, 10.0, 2.3834794844817346e-54),
    (700.0, 650.0, 0.08891811255316813),
    (30.0, 2.0, 9.162716512529296e-9),
    (1200.0, 1100.0, 0.018983692184875313),
    (0.04, 25.0, 0.9999999999991361),
];

fn j(a: f64, b: f64) -> f64 {
    schumann_j(a, b).unwrap()
}

fn wall(z: f64, tau: f64) -> f64 {
    schumann_wall_theta(z, tau).unwrap()
}

fn fluid(z: f64, tau: f64) -> f64 {
    schumann_fluid_theta(z, tau).unwrap()
}

#[test]
fn ln_gamma_matches_math_lgamma() {
    let reference = [
        (0.5, 0.5723649429247004),
        (1.5, -0.12078223763524543),
        (3.7, 1.4280723266653885),
        (14.9, 24.924132002217277),
        (15.0, 25.191221182738683),
        (100.5, 361.4355404677776),
        (1001.0, 5912.128178488163),
        (50000.5, 490989.83315821405),
    ];
    for (x, v) in reference {
        assert!(
            (ln_gamma(x).unwrap() - v).abs() < 1e-13 * v.abs().max(1.0),
            "lnGamma({x})"
        );
    }
    assert!(ln_gamma(1.0).unwrap().abs() < 5e-15);
    assert!((ln_gamma(10.0).unwrap() - 362880f64.dln()).abs() < 5e-13);
}

#[test]
fn ln_gamma_rejects_non_positive_arguments() {
    assert!(matches!(
        ln_gamma(0.0),
        Err(openflume_validation::Error::Range(_))
    ));
    assert!(matches!(
        ln_gamma(-1.0),
        Err(openflume_validation::Error::Range(_))
    ));
}

#[test]
fn schumann_j_matches_the_80_digit_reference_to_1e_minus_10_relative() {
    for (a, b, r) in REFERENCE {
        let v = j(a, b);
        assert!((v - r).abs() / r < 1e-10, "J({a}, {b}) = {v} vs {r}");
    }
}

#[test]
fn limits_j_0_b_is_1_and_j_a_0_is_exp_minus_a() {
    for b in [0.0, 0.3, 5.0, 800.0] {
        assert_eq!(j(0.0, b), 1.0);
    }
    for a in [1e-6, 0.5, 3.0, 40.0] {
        assert!((j(a, 0.0) - (-a).dexp()).abs() / (-a).dexp() < 1e-15);
    }
}

#[test]
fn is_monotone_decreasing_in_a_increasing_in_b() {
    let mut prev = 1.0;
    let mut a = 0.25;
    while a < 30.0 {
        let v = j(a, 3.0);
        assert!(v < prev);
        prev = v;
        a += 0.25;
    }
    prev = 0.0;
    let mut b = 0.25;
    while b < 30.0 {
        let v = j(4.0, b);
        assert!(v > prev);
        prev = v;
        b += 0.25;
    }
}

#[test]
fn agrees_with_the_defining_integral() {
    // Composite Gauss-Legendre (5 points) on the scaled integrand
    // e^{-(√b-√ξ)²} i0e(2√(bξ)) with i0e from its power series (small arguments only).
    let i0 = |x: f64| {
        let mut term = 1.0;
        let mut s = 1.0;
        for k in 1..60 {
            let k = f64::from(k);
            term *= (x * x) / (4.0 * k * k);
            s += term;
        }
        s
    };
    let gl = [
        (-0.906179845938664, 0.2369268850561891),
        (-0.5384693101056831, 0.4786286704993665),
        (0.0, 0.5688888888888889),
        (0.5384693101056831, 0.4786286704993665),
        (0.906179845938664, 0.2369268850561891),
    ];
    for (a, b) in [(0.5, 0.5), (2.0, 1.0), (3.0, 4.0), (5.7, 2.6)] {
        let mut integral = 0.0;
        let panels = 200;
        for p in 0..panels {
            let lo = (a * f64::from(p)) / f64::from(panels);
            let hi = (a * f64::from(p + 1)) / f64::from(panels);
            for (x, w) in gl {
                let xi = 0.5 * (lo + hi) + 0.5 * (hi - lo) * x;
                integral += 0.5 * (hi - lo) * w * (-(b + xi)).dexp() * i0(2.0 * (b * xi).sqrt());
            }
        }
        assert!((j(a, b) - (1.0 - integral)).abs() < 1e-12, "J({a}, {b})");
    }
}

#[test]
fn rejects_invalid_arguments() {
    for (a, b) in [
        (-1.0, 1.0),
        (1.0, -1.0),
        (f64::NAN, 1.0),
        (1.0, f64::INFINITY),
    ] {
        assert!(
            matches!(schumann_j(a, b), Err(openflume_validation::Error::Range(_))),
            "({a}, {b})"
        );
    }
}

#[test]
fn limit_zeta_to_0_gives_theta_w_exp_minus_tau() {
    for tau in [0.01, 0.5, 2.0, 7.0] {
        let v = wall(0.0, tau);
        assert!((v - (-tau).dexp()).abs() / (-tau).dexp() < 1e-15);
        // Tiny zeta approaches the same limit linearly.
        assert!((wall(1e-9, tau) - (-tau).dexp()).abs() < 1e-8);
    }
}

#[test]
fn limit_tau_to_0_gives_theta_w_1_and_theta_w_1_before_the_front_arrives() {
    for zeta in [0.0, 0.3, 2.0, 40.0] {
        assert_eq!(wall(zeta, 0.0), 1.0);
        assert_eq!(wall(zeta, -1.0), 1.0);
        assert!((wall(zeta, 1e-12) - 1.0).abs() < 1e-11);
    }
}

#[test]
fn fluid_theta_at_tau_0_and_ahead_of_the_front() {
    for zeta in [0.1, 1.0, 3.0] {
        assert!((fluid(zeta, 0.0) - (1.0 - (-zeta).dexp())).abs() < 1e-15);
    }
    assert_eq!(fluid(2.0, -0.5), 1.0);
    // Inlet: theta_f(0, tau) = 0.
    assert_eq!(fluid(0.0, 3.0), 0.0);
}

#[test]
fn satisfies_the_governing_equations_central_finite_differences() {
    // d theta_f / d zeta = -(theta_f - theta_w),  d theta_w / d tau = theta_f - theta_w
    let h = 1e-4;
    for (zeta, tau) in [(0.5, 0.7), (2.0, 3.0), (4.0, 1.0), (1.2, 6.0)] {
        let diff = fluid(zeta, tau) - wall(zeta, tau);
        let d_f_dz = (fluid(zeta + h, tau) - fluid(zeta - h, tau)) / (2.0 * h);
        let d_w_dt = (wall(zeta, tau + h) - wall(zeta, tau - h)) / (2.0 * h);
        assert!((d_f_dz + diff).abs() < 1e-7);
        assert!((d_w_dt - diff).abs() < 1e-7);
    }
}

#[test]
fn dimensional_wrappers_apply_the_transit_delay() {
    let p = SchumannParams {
        a: 0.038,
        b: 0.94,
        u: 4.0,
        tf0: 33.15,
        tw0: 300.0,
    };
    let z = 0.5;
    // Before z/u the wall is untouched and the fluid is at its initial temperature.
    assert_eq!(
        schumann_wall_temperature(&p, z, 0.5 * (z / p.u)).unwrap(),
        300.0
    );
    assert_eq!(
        schumann_fluid_temperature(&p, z, 0.5 * (z / p.u)).unwrap(),
        300.0
    );
    // Long after the front the wall approaches the inlet temperature.
    let late = schumann_wall_temperature(&p, z, 2000.0).unwrap();
    assert!(late >= 33.15);
    assert!(late - 33.15 < 1e-6);
    // Mid-transient value equals the dimensionless formula.
    let t = 40.0;
    let tau = p.a * (t - z / p.u);
    assert!(
        (schumann_wall_temperature(&p, z, t).unwrap() - (33.15 + 266.85 * j(tau, p.b * z))).abs()
            < 5e-11
    );
}

// ---- cross-check against the TypeScript implementation ---------------------------

#[test]
fn j_and_ln_gamma_and_temperatures_agree_with_the_typescript_values() {
    let g = golden("pure_cases.json");
    // libm exp/log/pow vs V8: ulp-level differences, amplified by at most the
    // length of the summation.
    for c in g["schumannJ"].as_array().unwrap() {
        let (a, b, want) = (
            c["a"].as_f64().unwrap(),
            c["b"].as_f64().unwrap(),
            c["j"].as_f64().unwrap(),
        );
        let have = j(a, b);
        assert!(
            (have - want).abs() <= 1e-12 * want.abs().max(1e-300),
            "J({a}, {b}): {have} vs {want}"
        );
    }
    for c in g["lnGamma"].as_array().unwrap() {
        let (x, want) = (c["x"].as_f64().unwrap(), c["v"].as_f64().unwrap());
        assert!(
            (ln_gamma(x).unwrap() - want).abs() <= 1e-13 * want.abs().max(1.0),
            "lnGamma({x})"
        );
    }
    let p = SchumannParams {
        a: 0.038,
        b: 0.94,
        u: 4.0,
        tf0: 33.15,
        tw0: 300.0,
    };
    for c in g["schumannTemps"].as_array().unwrap() {
        let (z, t) = (c["z"].as_f64().unwrap(), c["t"].as_f64().unwrap());
        for (key, have) in [
            ("wall", schumann_wall_temperature(&p, z, t).unwrap()),
            ("fluid", schumann_fluid_temperature(&p, z, t).unwrap()),
        ] {
            let want = c[key].as_f64().unwrap();
            assert!(
                (have - want).abs() <= 1e-11 * want.abs(),
                "{key}({z}, {t}): {have} vs {want}"
            );
        }
    }
}
