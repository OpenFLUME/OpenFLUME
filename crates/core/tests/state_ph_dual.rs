//! Port of `statePHDual.test.ts` (scientific tier): validation of
//! `RealFluid::state_ph_dual` — the dual-valued property layer that carries a
//! seeded forward-mode derivative through `state_ph` via the analytic partials
//! of `derivatives_ph`.
//!
//!  1. VALUE FIDELITY: with constant seeds, every value field must be
//!     bitwise-identical to `state_ph` (the implementation delegates to it).
//!  2. DERIVATIVE CORRECTNESS: P-seed (d=1,0) and h-seed (d=0,1) reproduce
//!     ∂/∂P and ∂/∂h of `state_ph` itself, validated against central FD of
//!     `state_ph` (NOT the EOS's own derivatives — same non-circularity rule
//!     as `property_derivatives.rs`) to 1e-6 relative wherever smooth.
//!     cp.d tolerance is 5e-6: the cp partials themselves validate to ≤8e-7,
//!     but ∂cp/∂P magnitudes can be ~1e-6 where central-FD roundoff dominates.
//!  3. CHAIN RULE: a mixed seed (P.d=2, h.d=3) must give exactly
//!     2·∂/∂P + 3·∂/∂h — bitwise (same IEEE operations) against the
//!     single-seed runs, and within FD tolerance against combined FDs.
//!  4. FROZEN-μ DECISION: `mu.d == 0` ALWAYS (analytic μ partials are not
//!     available from the EOS; a scoped FD was measured at +97 %…+201 % of the
//!     property-call cost and rejected — see `state_ph_dual`'s doc comment).
//!     The explicit assertion keeps the choice discoverable, not accidental.
//!  5. KINK CONVENTION: exactly on the dome edges the derivatives are the
//!     one-sided limits from the two-phase side (inherited from
//!     `derivatives_ph`).
//!  6. Soak: the layer adds no new EOS interactions; prove it survives the
//!     historically fragile interleaved call sequences (the TypeScript guard
//!     was N₂O's WASM heap; here it exercises the pooled-state/cache logic).

#[path = "support/ph_fixtures.rs"]
mod ph_fixtures;

use openflume_core::dual::{Dual, constant};
use openflume_core::fluids::{FluidModel, FluidModelExt, FluidPhase};
use ph_fixtures::*;

fn seed(v: f64, d: f64) -> Dual {
    Dual::new(v, d)
}

const SMOOTH_TOL: f64 = 1e-6;
/// cp partials: FD-roundoff-limited at tiny ∂cp/∂P magnitudes.
const CP_TOL: f64 = 5e-6;

type State = (&'static str, f64, f64, FluidPhase);

/// All (regime, P, h, phase) states used across the suite, per fixture.
fn states_for(f: &Fixture) -> Vec<State> {
    let dhfg = f.hg - f.hf;
    vec![
        ("liquid", f.p, f.h_liquid, FluidPhase::Liquid),
        ("vapor", f.p, f.h_vapor, FluidPhase::Vapor),
        (
            "supercritical",
            f.psc,
            f.h_supercrit,
            FluidPhase::Supercritical,
        ),
        ("dome x=0.01", f.p, f.hf + 0.01 * dhfg, FluidPhase::TwoPhase),
        ("dome x=0.5", f.p, f.hf + 0.5 * dhfg, FluidPhase::TwoPhase),
        ("dome x=0.99", f.p, f.hf + 0.99 * dhfg, FluidPhase::TwoPhase),
        (
            "just-outside liquid edge",
            f.p,
            f.hf - 1e-3 * dhfg,
            FluidPhase::Liquid,
        ),
        (
            "just-outside vapor edge",
            f.p,
            f.hg + 1e-3 * dhfg,
            FluidPhase::Vapor,
        ),
    ]
}

#[test]
fn value_fidelity_constant_seeds_return_bitwise_identical_values_and_zero_derivatives() {
    for f in fixtures() {
        for (regime, ps, hs, phase) in states_for(&f) {
            let ctx = format!("{}/{regime}", f.name);
            let st = f.fluid.state_ph(ps, hs).unwrap();
            assert_eq!(st.phase, phase, "{ctx} fixture phase");
            let sd = f.fluid.state_ph_dual(constant(ps), constant(hs)).unwrap();

            // Values: bitwise identical to state_ph.
            assert_eq!(sd.rho.v.to_bits(), st.rho.to_bits(), "{ctx} rho.v");
            assert_eq!(sd.t.v.to_bits(), st.t.to_bits(), "{ctx} T.v");
            assert_eq!(sd.mu.v.to_bits(), st.mu.to_bits(), "{ctx} mu.v");
            assert_eq!(sd.quality, st.quality, "{ctx} quality");
            assert_eq!(sd.k, st.k, "{ctx} k");
            assert_eq!(sd.phase, st.phase, "{ctx} phase");
            match st.cp {
                None => assert!(sd.cp.is_none(), "{ctx} cp undefined in-dome"),
                Some(cp) => assert_eq!(sd.cp.unwrap().v.to_bits(), cp.to_bits(), "{ctx} cp.v"),
            }

            // Constant inputs ⇒ every derivative component is exactly zero
            // (== so that -0 counts as zero).
            assert!(sd.rho.d == 0.0);
            assert!(sd.t.d == 0.0);
            assert!(sd.mu.d == 0.0);
            if let Some(cp) = sd.cp {
                assert!(cp.d == 0.0);
            }
        }
    }
}

mod derivative_correctness {
    use super::*;

    // Same regimes and FD steps as property_derivatives.rs.
    fn check_regime(regime: &str) {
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
            let dp = ps * 1e-4;
            let dh = f64::max(1e-4 * hs.abs(), 10.0);
            let key = format!("{}/{regime}", f.name);

            let sd_p = f.fluid.state_ph_dual(seed(ps, 1.0), seed(hs, 0.0)).unwrap();
            let sd_h = f.fluid.state_ph_dual(seed(ps, 0.0), seed(hs, 1.0)).unwrap();

            expect_matches_fd(
                sd_p.rho.d,
                central_fd(|p| f.fluid.state_ph(p, hs).unwrap().rho, ps, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed rho.d = drho/dP"),
            );
            expect_matches_fd(
                sd_h.rho.d,
                central_fd(|h| f.fluid.state_ph(ps, h).unwrap().rho, hs, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} h-seed rho.d = drho/dh"),
            );
            expect_matches_fd(
                sd_p.t.d,
                central_fd(|p| f.fluid.state_ph(p, hs).unwrap().t, ps, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed T.d = dT/dP"),
            );
            expect_matches_fd(
                sd_h.t.d,
                central_fd(|h| f.fluid.state_ph(ps, h).unwrap().t, hs, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} h-seed T.d = dT/dh"),
            );
            assert!(!sd_p.rho.d.is_nan());

            // cp is defined single-phase / supercritical; chain must match FD too.
            let cp_key = format!("{key} cp");
            expect_matches_fd(
                sd_p.cp.unwrap().d,
                central_fd(|p| f.fluid.state_ph(p, hs).unwrap().cp.unwrap(), ps, dp),
                CP_TOL,
                &cp_key,
                &format!("{key} P-seed cp.d = dcp/dP"),
            );
            expect_matches_fd(
                sd_h.cp.unwrap().d,
                central_fd(|h| f.fluid.state_ph(ps, h).unwrap().cp.unwrap(), hs, dh),
                CP_TOL,
                &cp_key,
                &format!("{key} h-seed cp.d = dcp/dh"),
            );
        }
    }

    #[test]
    fn seeding_p_reproduces_d_dp_and_seeding_h_reproduces_d_dh_in_liquid_all_fluids() {
        check_regime("liquid");
    }

    #[test]
    fn seeding_p_reproduces_d_dp_and_seeding_h_reproduces_d_dh_in_vapor_all_fluids() {
        check_regime("vapor");
    }

    #[test]
    fn seeding_p_reproduces_d_dp_and_seeding_h_reproduces_d_dh_in_supercritical_all_fluids() {
        check_regime("supercritical");
    }

    fn check_dome(x: f64) {
        for f in fixtures() {
            let dhfg = f.hg - f.hf;
            let h = f.hf + x * dhfg;
            let dp = f.p * 1e-6;
            let dh = f64::max(1e-6 * h.abs(), dhfg * 1e-7);
            let key = format!("{}/dome x={x}", f.name);

            let sd_p = f.fluid.state_ph_dual(seed(f.p, 1.0), seed(h, 0.0)).unwrap();
            let sd_h = f.fluid.state_ph_dual(seed(f.p, 0.0), seed(h, 1.0)).unwrap();
            assert_eq!(sd_p.phase, FluidPhase::TwoPhase);
            assert!(sd_p.cp.is_none()); // state_ph returns no cp in-dome

            expect_matches_fd(
                sd_p.rho.d,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().rho, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed rho.d"),
            );
            expect_matches_fd(
                sd_h.rho.d,
                central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().rho, h, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} h-seed rho.d"),
            );
            expect_matches_fd(
                sd_p.t.d,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().t, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed T.d = dTsat/dP"),
            );
            // ∂T/∂h ≡ 0 in the dome (T = Tsat(P)): exact zero from the chain.
            assert!(sd_h.t.d == 0.0);
            let fd_dtdh = central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().t, h, dh);
            assert!(fd_dtdh.abs() < 1e-9, "{key}: {fd_dtdh}");
            record_margin(
                &format!("{key} h-seed T.d (abs FD residual)"),
                fd_dtdh.abs(),
            );
        }
    }

    #[test]
    fn matches_central_fd_of_state_ph_inside_the_dome_at_x_0_01_all_fluids() {
        check_dome(0.01);
    }

    #[test]
    fn matches_central_fd_of_state_ph_inside_the_dome_at_x_0_5_all_fluids() {
        check_dome(0.5);
    }

    #[test]
    fn matches_central_fd_of_state_ph_inside_the_dome_at_x_0_99_all_fluids() {
        check_dome(0.99);
    }

    fn check_just_outside(side: &str, x_frac: f64) {
        let want = if side == "liquid" {
            FluidPhase::Liquid
        } else {
            FluidPhase::Vapor
        };
        for f in fixtures() {
            let dhfg = f.hg - f.hf;
            let h = f.hf + x_frac * dhfg;
            assert_eq!(f.fluid.state_ph(f.p, h).unwrap().phase, want);
            let dp = f.p * 1e-4;
            let dh = f64::max(1e-4 * h.abs(), 10.0);
            let key = format!("{}/just-outside {side}", f.name);

            let sd_p = f.fluid.state_ph_dual(seed(f.p, 1.0), seed(h, 0.0)).unwrap();
            let sd_h = f.fluid.state_ph_dual(seed(f.p, 0.0), seed(h, 1.0)).unwrap();
            expect_matches_fd(
                sd_p.rho.d,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().rho, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed rho.d"),
            );
            expect_matches_fd(
                sd_h.rho.d,
                central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().rho, h, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} h-seed rho.d"),
            );
            expect_matches_fd(
                sd_p.t.d,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().t, f.p, dp),
                SMOOTH_TOL,
                &key,
                &format!("{key} P-seed T.d"),
            );
            expect_matches_fd(
                sd_h.t.d,
                central_fd(|hh| f.fluid.state_ph(f.p, hh).unwrap().t, h, dh),
                SMOOTH_TOL,
                &key,
                &format!("{key} h-seed T.d"),
            );
            // cp(h) has high curvature this close to the dome edge, so the
            // central-FD STENCIL error (O(dh²)·f‴) — not the analytic partial —
            // dominates at the standard step (measured 1.9e-5 for Water at
            // dh = 270 J/kg).  Use a 10× smaller step for the cp FDs; both FD
            // points stay single-phase (edge is ~1e-3·h_fg away) and roundoff
            // is still negligible (eps·cp/dh_cp ~ 1e-14 relative).
            let dh_cp = f64::max(1e-5 * h.abs(), 1.0);
            let cp_key = format!("{key} cp");
            expect_matches_fd(
                sd_p.cp.unwrap().d,
                central_fd(|p| f.fluid.state_ph(p, h).unwrap().cp.unwrap(), f.p, dp),
                CP_TOL,
                &cp_key,
                &format!("{key} P-seed cp.d"),
            );
            expect_matches_fd(
                sd_h.cp.unwrap().d,
                central_fd(
                    |hh| f.fluid.state_ph(f.p, hh).unwrap().cp.unwrap(),
                    h,
                    dh_cp,
                ),
                CP_TOL,
                &cp_key,
                &format!("{key} h-seed cp.d"),
            );
        }
    }

    #[test]
    fn matches_central_fd_just_outside_the_dome_on_the_liquid_side_all_fluids() {
        check_just_outside("liquid", -1e-3);
    }

    #[test]
    fn matches_central_fd_just_outside_the_dome_on_the_vapor_side_all_fluids() {
        check_just_outside("vapor", 1.0 + 1e-3);
    }
}

#[test]
fn chain_rule_p_d_2_h_d_3_gives_exactly_2_dp_plus_3_dh_bitwise_and_fd_checked() {
    for f in fixtures() {
        for (regime, ps, hs, phase) in states_for(&f) {
            let sd_p = f.fluid.state_ph_dual(seed(ps, 1.0), seed(hs, 0.0)).unwrap();
            let sd_h = f.fluid.state_ph_dual(seed(ps, 0.0), seed(hs, 1.0)).unwrap();
            let sd_m = f.fluid.state_ph_dual(seed(ps, 2.0), seed(hs, 3.0)).unwrap();
            let ctx = format!("{}/{regime}", f.name);

            // Exact linearity: the mixed-seed chain performs the same IEEE
            // operations as 2·(P-part) + 3·(h-part), so it is bitwise identical
            // (the single-seed .d values ARE the raw partials: x·1 + y·0 === x).
            assert_eq!(
                sd_m.rho.d.to_bits(),
                (2.0 * sd_p.rho.d + 3.0 * sd_h.rho.d).to_bits(),
                "{ctx} rho chain"
            );
            assert_eq!(
                sd_m.t.d.to_bits(),
                (2.0 * sd_p.t.d + 3.0 * sd_h.t.d).to_bits(),
                "{ctx} T chain"
            );
            if phase != FluidPhase::TwoPhase {
                assert_eq!(
                    sd_m.cp.unwrap().d.to_bits(),
                    (2.0 * sd_p.cp.unwrap().d + 3.0 * sd_h.cp.unwrap().d).to_bits(),
                    "{ctx} cp chain"
                );
            }
            assert_eq!(sd_m.mu.d, 0.0, "{ctx} mu stays frozen under mixed seed");

            // And the combined derivative is physically correct: within FD
            // tolerance of 2·FD_P + 3·FD_h on state_ph (smooth states only; at
            // the smooth states of states_for, which excludes exact edges).
            let in_dome = phase == FluidPhase::TwoPhase;
            let dp = if in_dome { ps * 1e-6 } else { ps * 1e-4 };
            let dhfg = f.hg - f.hf;
            let dh = if in_dome {
                f64::max(1e-6 * hs.abs(), dhfg * 1e-7)
            } else {
                f64::max(1e-4 * hs.abs(), 10.0)
            };
            let key = format!("{ctx} chain");
            let fd_comb_rho = 2.0 * central_fd(|p| f.fluid.state_ph(p, hs).unwrap().rho, ps, dp)
                + 3.0 * central_fd(|h| f.fluid.state_ph(ps, h).unwrap().rho, hs, dh);
            expect_matches_fd(
                sd_m.rho.d,
                fd_comb_rho,
                5.0 * SMOOTH_TOL,
                &key,
                &format!("{ctx} mixed-seed rho.d vs 2FD_P+3FD_h"),
            );
            let fd_comb_t = 2.0 * central_fd(|p| f.fluid.state_ph(p, hs).unwrap().t, ps, dp)
                + 3.0 * central_fd(|h| f.fluid.state_ph(ps, h).unwrap().t, hs, dh);
            expect_matches_fd(
                sd_m.t.d,
                fd_comb_t,
                5.0 * SMOOTH_TOL,
                &key,
                &format!("{ctx} mixed-seed T.d vs 2FD_P+3FD_h"),
            );
        }
    }
}

#[test]
fn frozen_mu_decision_mu_d_is_zero_for_every_fluid_regime_and_seed_while_mu_v_equals_state_ph_mu() {
    // Rationale (`state_ph_dual` doc comment): the EOS rejects analytic μ
    // partials; a scoped FD for μ was measured at 2 extra flashes ≈ 138–888 µs
    // per call (+97 %…+201 % of the property-layer cost) vs sub-µs for an
    // analytic partial, and the dropped term is 4–7 orders of magnitude below
    // the ρ-carried terms at the same states (turbulent Darcy ∂f/∂μ is weak).
    // For N₂O μ ≡ 0 in state_ph, so frozen is exact.
    for f in fixtures() {
        for (regime, ps, hs, _) in states_for(&f) {
            let st = f.fluid.state_ph(ps, hs).unwrap();
            for (pd, hd) in [(1.0, 0.0), (0.0, 1.0), (2.0, 3.0)] {
                let sd = f.fluid.state_ph_dual(seed(ps, pd), seed(hs, hd)).unwrap();
                assert_eq!(
                    sd.mu.d, 0.0,
                    "{}/{regime} mu.d frozen (seed {pd},{hd})",
                    f.name
                );
                assert_eq!(
                    sd.mu.v.to_bits(),
                    st.mu.to_bits(),
                    "{}/{regime} mu.v",
                    f.name
                );
            }
        }
    }
}

#[test]
fn saturation_boundary_kink_branches_two_phase_exactly_on_both_edges_with_dome_side_derivatives() {
    // Same stencil and tolerances as property_derivatives.rs: one-sided FDs
    // are 2nd-order and in-dome ρ(h) curvature near the edges is large.
    const TOL_H: f64 = 1e-3;
    const TOL_P: f64 = 1e-5;
    for f in fixtures() {
        let dhfg = f.hg - f.hf;
        let delta = dhfg * 1e-5;
        let dp = f.p * 1e-6;
        for (edge, h_e, h_side) in [("bubble (h=hf)", f.hf, 1.0), ("dew (h=hg)", f.hg, -1.0)] {
            let key = format!("{}/boundary {edge}", f.name);
            // Exactly on the edge state_ph classifies two-phase; the dual layer
            // must inherit both the branch and the dome-side subgradient.
            assert_eq!(
                f.fluid.state_ph(f.p, h_e).unwrap().phase,
                FluidPhase::TwoPhase
            );
            let sd_h = f
                .fluid
                .state_ph_dual(seed(f.p, 0.0), seed(h_e, 1.0))
                .unwrap();
            assert_eq!(sd_h.phase, FluidPhase::TwoPhase);
            assert!(sd_h.cp.is_none());

            let rho_of_h = |h: f64| f.fluid.state_ph(f.p, h).unwrap().rho;
            let fd_dome_h = one_sided_fd(rho_of_h, h_e, delta, h_side);
            expect_matches_fd(
                sd_h.rho.d,
                fd_dome_h,
                TOL_H,
                &key,
                &format!("{key} h-seed rho.d dome-side"),
            );
            // The kink is genuine: the single-phase-side slope differs.
            let fd_out_h = one_sided_fd(rho_of_h, h_e, delta, -h_side);
            assert!(rel_err(sd_h.rho.d, fd_out_h) > 0.2, "{key}");
            // ∂T/∂h from the dome side is exactly zero.
            assert!(sd_h.t.d == 0.0);

            let plus_is_dome =
                f.fluid.state_ph(f.p + dp, h_e).unwrap().phase == FluidPhase::TwoPhase;
            let p_side = if plus_is_dome { 1.0 } else { -1.0 };
            let sd_p = f
                .fluid
                .state_ph_dual(seed(f.p, 1.0), seed(h_e, 0.0))
                .unwrap();
            let fd_dome_p =
                one_sided_fd(|p| f.fluid.state_ph(p, h_e).unwrap().rho, f.p, dp, p_side);
            expect_matches_fd(
                sd_p.rho.d,
                fd_dome_p,
                TOL_P,
                &key,
                &format!("{key} P-seed rho.d dome-side"),
            );
            let fd_dtdp_dome =
                one_sided_fd(|p| f.fluid.state_ph(p, h_e).unwrap().t, f.p, dp, p_side);
            expect_matches_fd(
                sd_p.t.d,
                fd_dtdp_dome,
                TOL_P,
                &key,
                &format!("{key} P-seed T.d dome-side (= dTsat/dP)"),
            );
        }
    }
    print_margins("statePHDual");
}

#[test]
fn soak_survives_2000_interleaved_calls_then_revalidates_against_fd() {
    // state_ph_dual adds no new EOS interactions (it calls only state_ph +
    // derivatives_ph); this soak proves the pooled states and caches survive
    // the solver's own call patterns.  (The TypeScript guard was N₂O's WASM
    // heap.)
    let fx = fixtures();
    let mut n = 0;
    for i in 0..2000usize {
        let f = &fx[i % fx.len()];
        let dhfg = f.hg - f.hf;
        match i % 3 {
            0 => {
                let sd = f
                    .fluid
                    .state_ph_dual(
                        seed(f.p, 1.0),
                        seed(f.h_liquid - (i % 97) as f64 * 50.0, 0.0),
                    )
                    .unwrap();
                assert!(sd.rho.d.is_finite());
            }
            1 => {
                let sd = f
                    .fluid
                    .state_ph_dual(seed(f.p, 0.0), seed(f.hf + 0.37 * dhfg, 1.0))
                    .unwrap();
                assert!(sd.rho.d.is_finite());
                assert_eq!(sd.phase, FluidPhase::TwoPhase);
            }
            _ => {
                let sd = f
                    .fluid
                    .state_ph_dual(
                        seed(f.psc, 2.0),
                        seed(f.h_supercrit + (i % 89) as f64 * 100.0, 3.0),
                    )
                    .unwrap();
                assert!(sd.t.d.is_finite());
                assert!(sd.cp.unwrap().d.is_finite());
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
    assert_eq!(n, 2000);

    // Post-soak sanity and FD revalidation (N₂O vapor).
    let h2o = &fx[2];
    assert!((h2o.fluid.density(101325.0, 300.0).unwrap() - 996.56).abs() / 996.56 < 0.005);
    let n2o = &fx[1];
    let dh = f64::max(1e-4 * n2o.h_vapor.abs(), 10.0);
    let sd = n2o
        .fluid
        .state_ph_dual(seed(n2o.p, 0.0), seed(n2o.h_vapor, 1.0))
        .unwrap();
    let fd = central_fd(
        |h| n2o.fluid.state_ph(n2o.p, h).unwrap().rho,
        n2o.h_vapor,
        dh,
    );
    assert!(rel_err(sd.rho.d, fd) < 1e-6);
    assert_eq!(sd.mu.v, 0.0); // N₂O safeViscosity ⇒ frozen μ is exact
    assert_eq!(sd.mu.d, 0.0);
}
