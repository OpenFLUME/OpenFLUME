//! The two-zone tank cases of the two-zone tank report (scientific tier):
//! Sample F with a native tank, the K-Site bounds, the Van Dresar &
//! Haberbusch bounds and the Zimmerman N₂O blowdowns
//! (`openflume_validation::two_zone_tank`).

mod support;

use openflume_validation::reports::models::example;
use openflume_validation::tank_self_pressurization::hasan_cases;
use openflume_validation::two_zone_tank::*;
use support::solve_transient;

/// Fill, pressure, liquid temperature and TVS flow within 2 % of the deck
/// at 15 min, the emulation's agreement (design §2.7).  The vapor
/// temperature is +2.08 % from the deck and +1.23 % from the emulation:
/// recorded disagreements (docs/dev/verification-record.md).  Their bounds
/// pin the findings; they are not acceptance tolerances.
#[test]
fn native_sample_f_against_the_deck_and_the_emulation() {
    let native = sample_f_native(&solve_transient(&example(SAMPLE_F_NATIVE).unwrap()).unwrap())
        .unwrap()
        .values();
    let emu = sample_f_emulation(&solve_transient(&example(SAMPLE_F_EMULATION).unwrap()).unwrap())
        .unwrap()
        .values();
    let deck = SAMPLE_F_DECK.values();
    for i in [0, 1, 3, 4] {
        assert!((native[i] / deck[i] - 1.0).abs() < 0.02, "{i}: {native:?}");
        assert!(
            (native[i] / emu[i] - 1.0).abs() < 0.01,
            "{i}: {native:?} vs {emu:?}"
        );
    }
    let tv_deck = native[2] / deck[2] - 1.0;
    let tv_emu = native[2] / emu[2] - 1.0;
    assert!(tv_deck > 0.02 && tv_deck < 0.021, "{tv_deck}");
    assert!(tv_emu > 0.01 && tv_emu < 0.013, "{tv_emu}");
}

/// The Simpson band area of the whole spheroid against the closed form:
/// 1e-12 relative.
#[test]
fn the_ksite_wetted_area_integrates_to_the_spheroid_area() {
    let g = ksite_geometry();
    let full = spheroid_band_area(g.a, g.c, g.c);
    assert!((full / g.area - 1.0).abs() < 1e-12, "{full} vs {}", g.area);
    assert!(g.wetted_area > 0.7 * g.area && g.wetted_area < g.area);
}

/// The equilibrium bound reproduces the analytic homogeneous rise rate to
/// 1e-3 relative (design §2.7); the measured rate lies between the bounds
/// and above the equilibrium bound at every heat flux (documented
/// disagreement, measured/equilibrium 1.06 to 3.04).
#[test]
fn ksite_bounds_bracket_the_measured_rise_rate() {
    for c in hasan_cases().unwrap() {
        let eq = solve_ksite(&solve_transient, &c, KSITE_H_EQUILIBRIUM, KSITE_STEPS).unwrap();
        let zero = solve_ksite(&solve_transient, &c, 0.0, KSITE_STEPS).unwrap();
        assert!(eq.converged && zero.converged);
        assert!((eq.rate / eq.analytic - 1.0).abs() < 1e-3, "{eq:?}");
        let m = c.measured_steady_boiloff;
        assert!(eq.rate < m && m < zero.rate, "q {}", c.heat_flux);
        assert!(eq.valve_leak < 1e-12 && zero.valve_leak < 1e-12);
    }
}

/// TM-106476 Eqs. 3–5 against the tank at the equilibrium h: 0.5 % in
/// pressurant mass (design §2.7).  Eq. 1 against the tank at h = 0: 0.5 %
/// at F1 = 0.99; at F1 = 0.95 the documented −2.91 % (mixed ullage), and
/// in every ideal run the mixed-ullage reference to 1e-4.  Tank mass closes
/// on the boundary flows to 1e-9 of the pressurant mass.
#[test]
fn van_dresar_bounds() {
    for (b, c) in van_dresar_cases().unwrap() {
        match b {
            VanDresarBound::Equilibrium => {
                let r = solve_van_dresar(&solve_transient, &c, VD_H_EQUILIBRIUM).unwrap();
                assert!(r.converged, "{}", c.label);
                let dev = r.pressurant / r.bound - 1.0;
                assert!(dev.abs() < 5e-3, "{}: {dev}", c.label);
                assert!((r.closure / r.pressurant).abs() < 1e-9);
            }
            VanDresarBound::Ideal => {
                let r = solve_van_dresar(&solve_transient, &c, 0.0).unwrap();
                assert!(r.converged, "{}", c.label);
                assert!((r.pressurant / r.mixed - 1.0).abs() < 1e-4, "{}", c.label);
                assert!((r.closure / r.pressurant).abs() < 1e-9);
                let dev = r.pressurant / r.bound - 1.0;
                if c.f1 >= 0.99 {
                    assert!(dev.abs() < 5e-3, "{}: {dev}", c.label);
                } else if c.f1 >= 0.95 {
                    // Recorded disagreement: −2.91 %.
                    assert!(dev < -0.028 && dev > -0.030, "{}: {dev}", c.label);
                }
            }
        }
    }
}

/// The equilibrium blowdown: h = 0 and the equilibrium h give the same
/// P_LRO to 1e-9 relative (both zones stay saturated); halving the steps
/// moves it by less than 1e-3.  The measured P_LRO is within −12 % to
/// +2 % (documented spread, not an acceptance band).
#[test]
fn zimmerman_blowdowns_reach_run_out_at_the_equilibrium_pressure() {
    for t in zimmerman_tests().unwrap() {
        let r = solve_zimmerman(&solve_transient, &t, 0.0, ZIMMERMAN_STEPS).unwrap();
        let rh =
            solve_zimmerman(&solve_transient, &t, KSITE_H_EQUILIBRIUM, ZIMMERMAN_STEPS).unwrap();
        let rdt = solve_zimmerman(&solve_transient, &t, 0.0, ZIMMERMAN_STEPS / 2).unwrap();
        assert!(
            r.converged && rh.converged && rdt.converged,
            "test {}",
            t.test
        );
        assert!((rh.p_lro / r.p_lro - 1.0).abs() < 1e-9, "test {}", t.test);
        assert!((rdt.p_lro / r.p_lro - 1.0).abs() < 1e-3, "test {}", t.test);
        let e = r.p_lro / t.p_lro - 1.0;
        assert!(e > -0.12 && e < 0.02, "test {}: {e}", t.test);
    }
}

#[test]
fn transcribes_the_five_n2o_blowdowns() {
    let t = zimmerman_tests().unwrap();
    assert_eq!(
        t.iter().map(|t| t.test).collect::<Vec<_>>(),
        [275, 281, 287, 279, 289]
    );
    assert!(
        t.iter()
            .all(|t| t.p_lro < t.p_min && t.p_min < t.p_max && t.p_max < t.p_initial)
    );
}
