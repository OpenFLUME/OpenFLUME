//! Port of `propertyDerivatives.test.ts` (scientific tier): validation of
//! `RealFluid::derivatives_ph` (analytic ∂ρ/∂P|_h, ∂ρ/∂h|_P, ∂T/∂P|_h,
//! ∂T/∂h|_P) against high-accuracy CENTRAL FINITE DIFFERENCES OF OUR OWN
//! `state_ph` — deliberately NOT against the EOS's own derivative numbers,
//! which would be circular for the in-dome case (the EOS's in-dome
//! `first_partial_deriv` uses a different two-phase convention than our HEM
//! mixture density).
//!
//! Coverage per fluid (Nitrogen, NitrousOxide, Water, Hydrogen):
//!   - single-phase liquid (Tsat−10 K), vapor (Tsat+40 K), supercritical
//!   - inside the dome at x = 0.01 / 0.5 / 0.99
//!   - just outside both dome edges (x ≈ ∓0.001)
//!   - exactly on both dome edges (kink convention, one-sided FDs)
//!   - branch consistency vs `state_ph`, input validation, soak

#[path = "support/ph_fixtures.rs"]
mod ph_fixtures;

use openflume_core::fluids::{FluidModel, FluidModelExt, FluidPhase, PHDerivatives};
use ph_fixtures::*;

const SMOOTH_TOL: f64 = 1e-6;

fn expect_all_four_match_fd(
    f: &Fixture,
    ps: f64,
    hs: f64,
    dp: f64,
    dh: f64,
    key: &str,
) -> PHDerivatives {
    let d = f.fluid.derivatives_ph(ps, hs).unwrap();
    expect_matches_fd(
        d.drho_dp_h,
        central_fd(|p| f.fluid.state_ph(p, hs).unwrap().rho, ps, dp),
        SMOOTH_TOL,
        key,
        &format!("{key} drhodP_h"),
    );
    expect_matches_fd(
        d.drho_dh_p,
        central_fd(|h| f.fluid.state_ph(ps, h).unwrap().rho, hs, dh),
        SMOOTH_TOL,
        key,
        &format!("{key} drhodh_P"),
    );
    expect_matches_fd(
        d.dt_dp_h,
        central_fd(|p| f.fluid.state_ph(p, hs).unwrap().t, ps, dp),
        SMOOTH_TOL,
        key,
        &format!("{key} dTdP_h"),
    );
    expect_matches_fd(
        d.dt_dh_p,
        central_fd(|h| f.fluid.state_ph(ps, h).unwrap().t, hs, dh),
        SMOOTH_TOL,
        key,
        &format!("{key} dTdh_P"),
    );
    d
}

mod single_phase {
    use super::*;

    // FD steps chosen so FD truncation AND roundoff are both ≪ 1e-6 (measured
    // worst case across the matrix: ~2e-7, Water subcooled liquid ∂T/∂P|_h,
    // whose magnitude is only ~1.7e-7 K/Pa).
    fn check(regime: &str, phase: FluidPhase) {
        for f in fixtures() {
            let ps = if regime == "supercritical" {
                f.psc
            } else {
                f.p
            };
            let hs = match regime {
                "liquid" => f.h_liquid,
                "vapor" => f.h_vapor,
                _ => f.h_supercrit,
            };
            assert_eq!(f.fluid.state_ph(ps, hs).unwrap().phase, phase);
            let dp = ps * 1e-4;
            let dh = f64::max(1e-4 * hs.abs(), 10.0);
            let d = expect_all_four_match_fd(&f, ps, hs, dp, dh, &format!("{}/{regime}", f.name));
            assert_eq!(d.phase, phase);
        }
    }

    #[test]
    fn matches_central_fd_of_state_ph_in_liquid_all_four_fluids() {
        check("liquid", FluidPhase::Liquid);
    }

    #[test]
    fn matches_central_fd_of_state_ph_in_vapor_all_four_fluids() {
        check("vapor", FluidPhase::Vapor);
    }

    #[test]
    fn matches_central_fd_of_state_ph_in_supercritical_all_four_fluids() {
        check("supercritical", FluidPhase::Supercritical);
    }
}

mod inside_the_dome {
    use super::*;

    fn check(x: f64) {
        for f in fixtures() {
            let dhfg = f.hg - f.hf;
            let h = f.hf + x * dhfg;
            let st = f.fluid.state_ph(f.p, h).unwrap();
            assert_eq!(st.phase, FluidPhase::TwoPhase);
            assert!((st.quality.unwrap() - x).abs() < 0.5e-12);

            // Small steps: FD truncation is negligible here (measured ≤7e-9);
            // both FD points stay well inside the dome.
            let dp = f.p * 1e-6;
            let dh = f64::max(1e-6 * h.abs(), dhfg * 1e-7);
            let key = format!("{}/dome x={x}", f.name);
            let d = f.fluid.derivatives_ph(f.p, h).unwrap();
            assert_eq!(d.phase, FluidPhase::TwoPhase);
            expect_matches_fd(
                d.drho_dp_h,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().rho, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} drhodP_h"),
            );
            expect_matches_fd(
                d.drho_dh_p,
                central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().rho, h, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} drhodh_P"),
            );
            expect_matches_fd(
                d.dt_dp_h,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().t, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} dTdP_h (= dTsat/dP)"),
            );
            // ∂T/∂h|_P ≡ 0 in the dome (T = Tsat(P)); the FD residual is pure
            // roundoff (~1e-12), so assert absolutely rather than relatively.
            let fd_dtdh = central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().t, h, dh);
            assert_eq!(d.dt_dh_p, 0.0);
            assert!(fd_dtdh.abs() < 1e-9, "{key}: {fd_dtdh}");
            record_margin(&format!("{key} dTdh_P (abs FD residual)"), fd_dtdh.abs());
        }
    }

    #[test]
    fn matches_central_fd_of_state_ph_at_x_0_01_all_four_fluids() {
        check(0.01);
    }

    #[test]
    fn matches_central_fd_of_state_ph_at_x_0_5_all_four_fluids() {
        check(0.5);
    }

    #[test]
    fn matches_central_fd_of_state_ph_at_x_0_99_all_four_fluids() {
        check(0.99);
    }
}

mod just_outside_the_dome_boundaries {
    use super::*;

    fn check(side: &str, x_frac: f64, want: FluidPhase) {
        for f in fixtures() {
            let dhfg = f.hg - f.hf;
            let h = f.hf + x_frac * dhfg;
            assert_eq!(f.fluid.state_ph(f.p, h).unwrap().phase, want, "{side}");
            // Single-phase steps; both FD points stay single-phase (boundary is
            // ~1e-3·h_fg away in h, and the anchors move ≪ that over ±dP).
            let dp = f.p * 1e-4;
            let dh = f64::max(1e-4 * h.abs(), 10.0);
            let d = expect_all_four_match_fd(
                &f,
                f.p,
                h,
                dp,
                dh,
                &format!("{}/just-outside {side}", f.name),
            );
            assert_eq!(d.phase, want);
        }
    }

    #[test]
    fn matches_central_fd_at_x_minus_0_001_on_the_liquid_side_all_four_fluids() {
        check("liquid", -1e-3, FluidPhase::Liquid);
    }

    #[test]
    fn matches_central_fd_at_x_1_001_on_the_vapor_side_all_four_fluids() {
        check("vapor", 1.0 + 1e-3, FluidPhase::Vapor);
    }
}

mod saturation_boundary_kink_convention {
    use super::*;

    #[test]
    fn branches_two_phase_exactly_on_both_dome_edges_consistent_with_state_ph() {
        for f in fixtures() {
            for h_e in [f.hf, f.hg] {
                assert_eq!(
                    f.fluid.state_ph(f.p, h_e).unwrap().phase,
                    FluidPhase::TwoPhase
                );
                assert_eq!(
                    f.fluid.derivatives_ph(f.p, h_e).unwrap().phase,
                    FluidPhase::TwoPhase
                );
            }
        }
    }

    #[test]
    fn returns_the_dome_side_one_sided_derivative_at_h_hf_and_h_hg_the_documented_kink() {
        // Tolerances are looser than the smooth-regime 1e-6 because one-sided FD
        // stencils are only 2nd-order and the in-dome ρ(h) has large curvature
        // near the edges (worst: Water bubble-point ∂ρ/∂h, stencil error ~1.4e-4).
        const TOL_H: f64 = 1e-3;
        const TOL_P: f64 = 1e-5;
        for f in fixtures() {
            let dhfg = f.hg - f.hf;
            let delta = dhfg * 1e-5;
            let dp = f.p * 1e-6;
            for (edge, h_e, h_side) in [("bubble (h=hf)", f.hf, 1.0), ("dew (h=hg)", f.hg, -1.0)] {
                let key = format!("{}/boundary {edge}", f.name);
                let d = f.fluid.derivatives_ph(f.p, h_e).unwrap();

                // ∂ρ/∂h|_P: dome side is h+δ at the bubble edge, h−δ at the dew edge.
                let rho_of_h = |h: f64| f.fluid.state_ph(f.p, h).unwrap().rho;
                let fd_dome_h = one_sided_fd(rho_of_h, h_e, delta, h_side);
                let fd_out_h = one_sided_fd(rho_of_h, h_e, delta, -h_side);
                expect_matches_fd(
                    d.drho_dh_p,
                    fd_dome_h,
                    TOL_H,
                    &key,
                    &format!("{key} drhodh_P dome-side"),
                );
                // The kink is genuine: the single-phase-side slope differs
                // (factor ≥1.4 measured, up to ~2000 with sign flip for Water at
                // bubble).
                assert!(rel_err(d.drho_dh_p, fd_out_h) > 0.2, "{key}");

                // ∂ρ/∂P|_h and ∂T/∂P|_h: which P-side is in-dome depends on the
                // sign of dh_f/dP (bubble) or dh_g/dP (dew — positive for Water at
                // 2 bar!), so detect it from state_ph's own phase classification.
                let plus_is_dome =
                    f.fluid.state_ph(f.p + dp, h_e).unwrap().phase == FluidPhase::TwoPhase;
                let minus_is_dome =
                    f.fluid.state_ph(f.p - dp, h_e).unwrap().phase == FluidPhase::TwoPhase;
                assert!(
                    plus_is_dome != minus_is_dome,
                    "{key}: exactly one side is in-dome"
                );
                let p_side = if plus_is_dome { 1.0 } else { -1.0 };
                let rho_of_p = |p: f64| f.fluid.state_ph(p, h_e).unwrap().rho;
                expect_matches_fd(
                    d.drho_dp_h,
                    one_sided_fd(rho_of_p, f.p, dp, p_side),
                    TOL_P,
                    &key,
                    &format!("{key} drhodP_h dome-side"),
                );
                // Bubble-edge ∂ρ/∂P kink is strong (≥12×) for every fluid —
                // assert it.  Dew-edge ∂ρ/∂P kink is weak for some fluids (N₂O
                // ~3e-2, Water ~4e-2), so it is documented but not asserted.
                if edge.starts_with("bubble") {
                    let fd_out_p = one_sided_fd(rho_of_p, f.p, dp, -p_side);
                    assert!(rel_err(d.drho_dp_h, fd_out_p) > 1.0, "{key}");
                }

                // T at the edge: dome convention gives ∂T/∂h|_P = 0 and ∂T/∂P|_h =
                // dTsat/dP; the single-phase side has nonzero ∂T/∂h (kink).
                assert_eq!(d.dt_dh_p, 0.0);
                let fd_dtdh_out =
                    one_sided_fd(|h| f.fluid.state_ph(f.p, h).unwrap().t, h_e, delta, -h_side);
                assert!(fd_dtdh_out.abs() > 1e-5, "{key}");
                let t_of_p = |p: f64| f.fluid.state_ph(p, h_e).unwrap().t;
                expect_matches_fd(
                    d.dt_dp_h,
                    one_sided_fd(t_of_p, f.p, dp, p_side),
                    TOL_P,
                    &key,
                    &format!("{key} dTdP_h dome-side (= dTsat/dP)"),
                );
                // ∂T/∂P kink at the bubble edge: liquid-side slope is ~100× smaller.
                if edge.starts_with("bubble") {
                    let fd_dtdp_out = one_sided_fd(t_of_p, f.p, dp, -p_side);
                    assert!(rel_err(d.dt_dp_h, fd_dtdp_out) > 0.5, "{key}");
                }
            }
        }
    }
}

mod branch_consistency_and_input_validation {
    use super::*;

    #[test]
    fn phase_branch_matches_state_ph_across_a_dome_crossing_h_sweep() {
        for f in fixtures() {
            let lo = f.hf - 0.05 * (f.hg - f.hf);
            let hi = f.hg + 0.05 * (f.hg - f.hf);
            for i in 0..=200 {
                let h = lo + (i as f64 / 200.0) * (hi - lo);
                assert_eq!(
                    f.fluid.derivatives_ph(f.p, h).unwrap().phase,
                    f.fluid.state_ph(f.p, h).unwrap().phase,
                    "{} h={h}",
                    f.name
                );
            }
        }
    }

    #[test]
    fn standalone_derivatives_replay_state_ph_region_tests_on_a_fresh_instance() {
        // `derivatives_ph` before any `state_ph` at the key takes the
        // standalone path (cached-satProps test / flash-first phase()); it must
        // reach the same verdict on a cold instance.
        for f in fixtures() {
            let cold = openflume_core::fluids::RealFluid::new(f.name).unwrap();
            let lo = f.hf - 0.05 * (f.hg - f.hf);
            let hi = f.hg + 0.05 * (f.hg - f.hf);
            for i in 0..=40 {
                let h = lo + (i as f64 / 40.0) * (hi - lo);
                let d = cold.derivatives_ph(f.p, h).unwrap();
                assert_eq!(d.phase, f.fluid.state_ph(f.p, h).unwrap().phase);
            }
        }
    }

    #[test]
    fn rejects_invalid_inputs() {
        let fx = fixtures();
        let f = &fx[0].fluid;
        let msg =
            |r: openflume_core::fluids::FluidResult<PHDerivatives>| r.unwrap_err().to_string();
        assert!(msg(f.derivatives_ph(-1.0, 0.0)).contains("Pressure must be positive"));
        assert!(msg(f.derivatives_ph(0.0, 0.0)).contains("Pressure must be positive"));
        assert!(msg(f.derivatives_ph(1e6, f64::NAN)).contains("Non-finite"));
        assert!(msg(f.derivatives_ph(f64::INFINITY, 1e5)).contains("Non-finite"));
    }
}

#[test]
fn soak_survives_5000_interleaved_calls_then_revalidates_against_fd() {
    // The TypeScript guard was N₂O's HEOS/WASM heap corruption on a cached
    // AbstractState; here the soak cycles all four fluids × all three
    // derivative regimes and interleaves the solver's own call patterns
    // (dome state_ph → PQ updates, density → PT updates) on the same pooled
    // states and caches.
    let fx = fixtures();
    let mut n = 0;
    for i in 0..5000usize {
        let f = &fx[i % fx.len()];
        let dhfg = f.hg - f.hf;
        match i % 3 {
            0 => {
                // single-phase liquid, drifting h to force fresh HmassP updates
                let d = f
                    .fluid
                    .derivatives_ph(f.p, f.h_liquid - (i % 97) as f64 * 50.0)
                    .unwrap();
                assert!(d.drho_dp_h.is_finite() && d.drho_dh_p.is_finite());
            }
            1 => {
                // in-dome (PQ-updates + first_saturation_deriv path)
                let d = f.fluid.derivatives_ph(f.p, f.hf + 0.37 * dhfg).unwrap();
                assert!(d.drho_dh_p.is_finite());
            }
            _ => {
                let d = f
                    .fluid
                    .derivatives_ph(f.psc, f.h_supercrit + (i % 89) as f64 * 100.0)
                    .unwrap();
                assert!(d.dt_dp_h.is_finite());
            }
        }
        if i % 5 == 0 {
            f.fluid.state_ph(f.p, f.hf + 0.63 * dhfg).unwrap();
        }
        if i % 11 == 0 {
            f.fluid.density(f.p, f.tsat + 25.0).unwrap();
        }
        n += 1;
    }
    assert_eq!(n, 5000);

    // Post-soak sanity: known states still evaluate correctly…
    let n2 = &fx[0];
    assert!((n2.fluid.density(101325.0, 300.0).unwrap() - 1.1382).abs() / 1.1382 < 0.005);
    let h2o = &fx[2];
    assert!((h2o.fluid.density(101325.0, 300.0).unwrap() - 996.56).abs() / 996.56 < 0.005);
    // …and derivatives still validate against FD after the soak (N₂O).
    let n2o = &fx[1];
    let d = n2o.fluid.derivatives_ph(n2o.p, n2o.h_vapor).unwrap();
    let dh = f64::max(1e-4 * n2o.h_vapor.abs(), 10.0);
    let fd = central_fd(
        |h| n2o.fluid.state_ph(n2o.p, h).unwrap().rho,
        n2o.h_vapor,
        dh,
    );
    assert!(rel_err(d.drho_dh_p, fd) < 1e-6);
    print_margins("propertyDerivatives");
}
