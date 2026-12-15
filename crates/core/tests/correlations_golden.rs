//! TypeScript cross-check of the convection-correlation layer.
//!
//! `golden/gen_correlation_cases.ts` runs the TypeScript `evaluateConvectionH`
//! / `updateDarrHartwigLatches` / `updateTtWfStates` on the scenarios of
//! `correlations.test.ts`, `customCorrelation.test.ts`, `closureParams.test.ts`,
//! `diagnostics.test.ts`, `darrHartwig.test.ts`, `ttWf.test.ts`,
//! `fluidFrontTransport.test.ts` and `externalTransport.test.ts`, with a
//! `RealFluid` that records every property call.  Here the Rust layer runs the
//! same scenarios against a `RealFluidApi` replaying those recordings
//! (`support::recorded`) and must reproduce the TypeScript numbers.
//!
//! Tolerance: 1e-12 relative.  The layer is algebra over recorded property
//! values, so differences can only come from `pow`/`exp` last-bit differences
//! between V8 and the Rust libm; none are expected to show above 1e-14.

use openflume_core::math::DetMath;

mod support;

use std::collections::HashMap;

use openflume_core::closure_params::{ClosureParams, MiropolskiiOverrides};
use openflume_core::closure_params::{DEFAULT_CLOSURE_PARAMS, resolve_closure_params};
use openflume_core::components::SharedFluid;
use openflume_core::correlations::{
    ConvectionCorrelation, CorrelationConductor, CorrelationCtx, CorrelationNodeKind,
    CorrelationState, DarrHartwigHeatFluxArgs, DarrHartwigSharedState, DhLatchEntry,
    FALLBACK_H_FLOOR, H_RELAX, TtWfHeatFluxArgs, TtWfSharedState, TtWfWall, darr_hartwig_heat_flux,
    evaluate_convection_h, miropolskii_pipe_h, tt_wf_heat_flux, update_darr_hartwig_latches,
    update_tt_wf_states,
};
use openflume_core::dar_hartwig::{DH_L_FRONT_MIN, darr_hartwig_wet_temperature};
use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
use openflume_core::fluid_front::FluidFrontSharedState;
use openflume_core::schema::CorrelationModel as M;
use openflume_core::tt_wf::TtWfState;
use support::corr::{
    cond, ctx_ab, ctx_series, flow_area, named, nodes, recorded, rel, state, with_solid,
};
use support::recorded::{Golden, num, nums};

const TOL: f64 = 1e-12;

fn close(got: f64, want: f64, what: &str) {
    assert!(
        got == want || rel(got, want) < TOL,
        "{what}: rust {got:e} vs TS {want:e} (rel {:e})",
        rel(got, want)
    );
}

fn eval(c: &CorrelationConductor, ctx: &CorrelationCtx, s: &CorrelationState) -> f64 {
    evaluate_convection_h(c, ctx, s, None, None).unwrap()
}

mod water {
    use super::*;

    fn water() -> SharedFluid {
        recorded("water")
    }

    #[test]
    fn dittus_boelter_explicit_defaults_identical_to_omitted_and_ts() {
        let g = Golden::case("water.dittusBoelter.closure");
        let (p, t, hn) = (num(&g["P"]), num(&g["T"]), num(&g["hNode"]));
        let c = cond(named(M::DittusBoelter, 0.1), 1.0);
        for (i, m) in nums(&g["mdots"]).into_iter().enumerate() {
            let st = state("A", p, t, Some(hn), &[m]);
            let h = eval(&c, &ctx_ab(water(), true), &st);
            let mut ctx_d = ctx_ab(water(), true);
            ctx_d.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
            let h_def = eval(&c, &ctx_d, &st);
            assert_eq!(h_def, h, "defaults must be bit-identical to omitted");
            close(h, nums(&g["h"])[i], "h");
            close(h_def, nums(&g["hDefaulted"])[i], "hDefaulted");
            // no node enthalpy: viscosity/enthalpy_pt/cp path
            let st_t = state("A", p, t, None, &[m]);
            close(
                eval(&c, &ctx_ab(water(), true), &st_t),
                nums(&g["hT"])[i],
                "hT",
            );
        }
    }

    #[test]
    fn custom_expression_agrees_with_the_builtin_dittus_boelter() {
        let g = Golden::case("water.customVsDittusBoelter");
        let (p, t, d, hn) = (num(&g["P"]), num(&g["T"]), num(&g["D"]), num(&g["hNode"]));
        let a = flow_area(d);
        let builtin = cond(
            ConvectionCorrelation {
                flow_area: Some(a),
                ..named(M::DittusBoelter, d)
            },
            0.01,
        );
        let custom = cond(
            ConvectionCorrelation {
                diameter: Some(d),
                flow_area: Some(a),
                ..ConvectionCorrelation::custom(g["DB_EXPR"].as_str().unwrap())
            },
            0.01,
        );
        for (i, m) in nums(&g["mdots"]).into_iter().enumerate() {
            for (with_h, b_key, c_key) in
                [(true, "builtin", "custom"), (false, "builtinT", "customT")]
            {
                let st = state("A", p, t, with_h.then_some(hn), &[m]);
                let hb = eval(&builtin, &ctx_ab(water(), true), &st);
                let hc = eval(&custom, &ctx_ab(water(), true), &st);
                close(hb, nums(&g[b_key])[i], b_key);
                close(hc, nums(&g[c_key])[i], c_key);
                // Same property access + same arithmetic up to association order.
                assert!(rel(hc, hb) < 1e-9, "custom {hc} vs builtin {hb}");
            }
        }
    }

    #[test]
    fn h_floor_clamp_counter_fires_when_the_clamp_binds() {
        let g = Golden::case("water.hFloorClamp");
        let (p, t, hn) = (num(&g["P"]), num(&g["T"]), num(&g["hNode"]));
        reset_solver_diagnostics();
        let c = cond(named(M::DittusBoelter, 1.0), 1.0);
        let ctx = ctx_ab(water(), true);
        let h = eval(&c, &ctx, &state("A", p, t, Some(hn), &[0.0]));
        assert_eq!(h, FALLBACK_H_FLOOR);
        assert_eq!(num(&g["hZeroFlow"]), FALLBACK_H_FLOOR);
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
        let h_flow = eval(&c, &ctx, &state("A", p, t, Some(hn), &[5.0]));
        assert!(h_flow > FALLBACK_H_FLOOR);
        close(h_flow, num(&g["hFlow"]), "hFlow");
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 1);
        reset_solver_diagnostics();
    }

    #[test]
    fn custom_scope_identifiers_match_the_typescript_scope() {
        let g = Golden::case("water.customScope");
        let (p, t, d, hn) = (num(&g["P"]), num(&g["T"]), num(&g["D"]), num(&g["hNode"]));
        let mdot = num(&g["mdot"]);
        for row in g["rows"].as_array().unwrap() {
            let expr = row["expr"].as_str().unwrap();
            let c = cond(
                ConvectionCorrelation {
                    diameter: Some(d),
                    flow_area: Some(flow_area(d)),
                    params: Some([("a".to_string(), 3.0), ("b".to_string(), 4.0)].into()),
                    ..ConvectionCorrelation::custom(expr)
                },
                0.01,
            );
            for (with_h, key) in [(true, "withH"), (false, "noH")] {
                let st = with_solid(
                    state("A", p, t, with_h.then_some(hn), &[mdot]),
                    "WALL",
                    400.0,
                );
                let h = evaluate_convection_h(&c, &ctx_ab(water(), true), &st, None, Some(2.5))
                    .unwrap();
                close(h, num(&row[key]), &format!("{expr} ({key})"));
            }
        }
    }

    #[test]
    fn quality_is_exposed_on_a_two_phase_state() {
        let g = Golden::case("water.customQuality");
        let st = state("A", num(&g["P"]), 372.0, Some(num(&g["hNode"])), &[1.0]);
        let c = cond(
            ConvectionCorrelation {
                diameter: Some(0.03),
                ..ConvectionCorrelation::custom("quality * 1000")
            },
            1.0,
        );
        close(eval(&c, &ctx_ab(water(), true), &st), num(&g["h"]), "h");
    }
}

mod nitrogen {
    use super::*;

    fn n2() -> SharedFluid {
        recorded("nitrogen")
    }

    fn miro(d: f64) -> CorrelationConductor {
        cond(named(M::Miropolskii, d), 1.0)
    }

    #[test]
    fn miropolskii_two_phase_defaults_identical_to_omitted_and_ts() {
        let g = Golden::case("nitrogen.miropolskii.twoPhase");
        let (p, tsat, hn) = (num(&g["P"]), num(&g["Tsat"]), num(&g["hNode"]));
        for (i, m) in nums(&g["mdots"]).into_iter().enumerate() {
            let st = state("A", p, tsat, Some(hn), &[m, m]);
            let h = eval(&miro(0.015875), &ctx_series(n2()), &st);
            let mut ctx_d = ctx_series(n2());
            ctx_d.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
            let h_def = eval(&miro(0.015875), &ctx_d, &st);
            assert_eq!(h_def, h);
            assert!(h > FALLBACK_H_FLOOR, "a real evaluation, not the floor");
            close(h, nums(&g["h"])[i], "h");
            close(h_def, nums(&g["hDefaulted"])[i], "hDefaulted");
        }
    }

    #[test]
    fn closure_constants_reach_the_convection_h() {
        let g = Golden::case("nitrogen.miropolskii.closureReach");
        let (p, hn) = (num(&g["P"]), num(&g["hNode"]));
        let st = state("A", p, 94.0, Some(hn), &[num(&g["mdot"])]);
        let mut ctx = ctx_series(n2());
        ctx.branches.truncate(1);
        ctx.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
        let c = miro(0.015875);
        let h0 = eval(&c, &ctx, &st);
        let doubled = resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                leading_coefficient: Some(2.0 * 0.023),
                ..Default::default()
            }),
            ..Default::default()
        }));
        ctx.closure_params = Some(doubled);
        let h1 = eval(&c, &ctx, &st);
        assert!((h1 / h0 - 2.0).abs() < 1e-12);
        let no_y = resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                y_coefficient: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        }));
        ctx.closure_params = Some(no_y);
        let h2 = eval(&c, &ctx, &st);
        assert!(h2 > h0);
        close(h0, num(&g["h0"]), "h0");
        close(h1, num(&g["h1"]), "h1");
        close(h2, num(&g["h2"]), "h2");
    }

    #[test]
    fn miropolskii_pipe_h_matches_ts() {
        let g = Golden::case("nitrogen.heatedPipe");
        let fluid = Golden::fluid("nitrogen");
        let h = miropolskii_pipe_h(
            num(&g["mdot"]),
            0.015875,
            &fluid,
            num(&g["P"]),
            num(&g["hNode"]),
            &DEFAULT_CLOSURE_PARAMS,
        )
        .unwrap();
        close(h, num(&g["hPipe"]), "hPipe");
    }

    #[test]
    fn miropolskii_two_phase_matches_the_hand_calculation() {
        let g = Golden::case("nitrogen.miropolskii.handCalc");
        let (p, d, a) = (num(&g["P"]), num(&g["D"]), num(&g["Aflow"]));
        let fluid = Golden::fluid("nitrogen");
        let sat = openflume_core::fluids::RealFluidApi::saturation_properties(&fluid, p).unwrap();
        for row in g["rows"].as_array().unwrap() {
            let (mdot, quality) = (num(&row["mdot"]), num(&row["quality"]));
            let c = cond(
                ConvectionCorrelation {
                    flow_area: Some(a),
                    ..named(M::Miropolskii, d)
                },
                0.01,
            );
            let mut ctx = ctx_series(n2());
            ctx.branches = vec![
                openflume_core::correlations::CorrelationBranch::new("b1", "in", "A"),
                openflume_core::correlations::CorrelationBranch::new("b2", "A", "out"),
            ];
            let st = state("A", p, sat.tsat, Some(num(&row["hNode"])), &[mdot, mdot]);
            let h = eval(&c, &ctx, &st);
            close(h, num(&row["h"]), "h vs TS");
            // independent hand calculation (correlations.test.ts handCalcH)
            let x = quality.clamp(0.01, 0.99);
            let gm = (0.5 * (mdot.abs() + mdot.abs())) / a;
            let re_g = (gm * d) / sat.mug;
            let pr_g = (sat.cpg * sat.mug) / sat.kg;
            let y = 1.0 - 0.1 * (sat.rhof / sat.rhog - 1.0).dpowf(0.4) * (1.0 - x).dpowf(0.4);
            let nu = 0.023
                * (re_g * (x + (sat.rhog / sat.rhof) * (1.0 - x))).dpowf(0.8)
                * pr_g.dpowf(0.4)
                * y;
            let hand = (nu * sat.kg) / d;
            // the shared floor clamp applies on top of the correlation
            let want = hand.max(FALLBACK_H_FLOOR);
            assert!(rel(h, want) < 1e-12, "{h} vs hand {want} (x = {quality})");
            close(hand, num(&row["hand"]), "hand vs TS hand");
        }
    }

    #[test]
    fn single_phase_nodes_fall_back_to_dittus_boelter() {
        let g = Golden::case("nitrogen.miropolskii.singlePhase");
        let d = num(&g["D"]);
        let a = flow_area(d);
        for row in g["rows"].as_array().unwrap() {
            let (p, t, hn) = (num(&row["P"]), num(&row["T"]), num(&row["hNode"]));
            let mk = |m| {
                cond(
                    ConvectionCorrelation {
                        flow_area: Some(a),
                        ..named(m, d)
                    },
                    0.01,
                )
            };
            let ctx = ctx_ab(n2(), true);
            let st = state("A", p, t, Some(hn), &[0.5]);
            let st_t = state("A", p, t, None, &[0.5]);
            let miro = eval(&mk(M::Miropolskii), &ctx, &st);
            let db = eval(&mk(M::DittusBoelter), &ctx, &st);
            assert_eq!(miro, db, "single phase: Miropolskii == Dittus–Boelter");
            close(miro, num(&row["miro"]), "miro");
            close(db, num(&row["db"]), "db");
            close(
                eval(&mk(M::Miropolskii), &ctx, &st_t),
                num(&row["miroT"]),
                "miroT",
            );
            close(
                eval(&mk(M::DittusBoelter), &ctx, &st_t),
                num(&row["dbT"]),
                "dbT",
            );
        }
    }
}

mod para_hydrogen {
    use super::*;
    use openflume_core::fluids::{FluidModel, RealFluidApi};

    fn lh2() -> SharedFluid {
        recorded("paraH2")
    }

    const P: f64 = 2e5;
    const D: f64 = 0.0102;

    fn dh_ctx(shared: DarrHartwigSharedState) -> CorrelationCtx {
        use CorrelationNodeKind::{Boundary, Internal};
        let mut ctx = CorrelationCtx::new(
            lh2(),
            true,
            vec![
                openflume_core::correlations::CorrelationBranch::new("b0", "in", "f1"),
                openflume_core::correlations::CorrelationBranch::new("b1", "f1", "out"),
            ],
            nodes(&[("in", Boundary), ("f1", Internal), ("out", Boundary)]),
        );
        ctx.dar_hartwig = Some(shared);
        ctx
    }

    fn dh_cond() -> CorrelationConductor {
        CorrelationConductor::new("c1", "f1", "w1", std::f64::consts::PI * D * 0.5)
            .with_correlation(ConvectionCorrelation {
                flow_area: Some(flow_area(D)),
                axial_position: Some(0.5),
                ..named(M::DarrHartwig, D)
            })
    }

    fn dh_shared() -> DarrHartwigSharedState {
        DarrHartwigSharedState {
            latch: Default::default(),
            axial_position: [("c1".to_string(), 0.5)].into(),
        }
    }

    fn dh_state(fluid: &dyn RealFluidApi, tw: f64, xe: f64, mdot: f64) -> CorrelationState {
        let sat = fluid.saturation_properties(P).unwrap();
        with_solid(
            state(
                "f1",
                P,
                sat.tsat,
                Some(sat.hf + xe * (sat.hg - sat.hf)),
                &[mdot, mdot],
            ),
            "w1",
            tw,
        )
    }

    #[test]
    fn darr_hartwig_plumbing_matches_direct_evaluation_and_ts() {
        let g = Golden::case("paraH2.darrHartwig.plumbing");
        let fluid = Golden::fluid("paraH2");
        let (gm, mdot) = (num(&g["G"]), num(&g["mdot"]));
        reset_solver_diagnostics();
        let h = eval(
            &dh_cond(),
            &dh_ctx(dh_shared()),
            &dh_state(&fluid, 100.0, 0.3, mdot),
        );
        let sat = fluid.saturation_properties(P).unwrap();
        let mut args = DarrHartwigHeatFluxArgs {
            p: P,
            h_node: sat.hf + 0.3 * (sat.hg - sat.hf),
            t_node: sat.tsat,
            tw: 100.0,
            g: gm,
            d: D,
            l: 0.5,
            inlet_liquid_reynolds: None,
            latched: false,
        };
        let direct = darr_hartwig_heat_flux(&fluid, &args).unwrap().h_eff;
        assert!(rel(h, direct) < 1e-12);
        close(h, num(&g["h"]), "h vs TS");
        close(direct, num(&g["direct"]), "direct vs TS");
        let d = get_solver_diagnostics().darr_hartwig;
        assert_eq!(d.property_failure_count, 0);
        assert_eq!(d.missing_wall_temp_count, 0);

        // inletLiquidReynolds override is honored (per-pipe global value)
        let mut c_re = dh_cond();
        c_re.correlation.as_mut().unwrap().inlet_liquid_reynolds = Some(1e5);
        let h_re = eval(
            &c_re,
            &dh_ctx(dh_shared()),
            &dh_state(&fluid, 100.0, 0.3, mdot),
        );
        args.inlet_liquid_reynolds = Some(1e5);
        let direct_re = darr_hartwig_heat_flux(&fluid, &args).unwrap().h_eff;
        assert!(rel(h_re, direct_re) < 1e-12);
        close(h_re, num(&g["hRe"]), "hRe vs TS");
        close(direct_re, num(&g["directRe"]), "directRe vs TS");

        // missing wall temperature → fallback floor + counted
        reset_solver_diagnostics();
        let mut st = dh_state(&fluid, 100.0, 0.3, mdot);
        st.solid_t = Some(HashMap::new());
        assert_eq!(
            eval(&dh_cond(), &dh_ctx(dh_shared()), &st),
            FALLBACK_H_FLOOR
        );
        assert_eq!(num(&g["hNoWall"]), FALLBACK_H_FLOOR);
        assert_eq!(
            get_solver_diagnostics()
                .darr_hartwig
                .missing_wall_temp_count,
            1
        );
        reset_solver_diagnostics();
    }

    #[test]
    fn latch_state_machine_via_update_darr_hartwig_latches_step_level() {
        let g = Golden::case("paraH2.darrHartwig.latch");
        let fluid = Golden::fluid("paraH2");
        let gm = 38.0;
        let mdot = gm * flow_area(D);
        let mut ctx = dh_ctx(dh_shared());
        let c = dh_cond();
        let sat = fluid.saturation_properties(P).unwrap();
        let t_wet = darr_hartwig_wet_temperature(
            gm,
            D,
            sat.rhof,
            fluid.surface_tension(P).unwrap(),
            fluid.critical_temperature(),
        )
        .t_wet;
        close(t_wet, num(&g["Twet"]), "Twet");
        let latched =
            |ctx: &CorrelationCtx| ctx.dar_hartwig.as_ref().unwrap().latch["c1"].rewet_latched;
        // The TS steps: hot (unlatched) → cool through T_wet (latched) →
        // rebound within the 2 K band (stays) → reheat beyond (clears) → cool again.
        let steps = g["steps"].as_array().unwrap();
        let tws = [
            100.0,
            t_wet - 0.5,
            t_wet + 1.5,
            t_wet + 2.0 + 0.5,
            t_wet - 0.5,
        ];
        for (tw, step) in tws.iter().zip(steps) {
            update_darr_hartwig_latches(
                &mut ctx,
                std::slice::from_ref(&c),
                &dh_state(&fluid, *tw, 0.3, mdot),
            );
            assert_eq!(
                latched(&ctx),
                step["latched"].as_bool().unwrap(),
                "Tw = {tw}"
            );
        }
        assert!(latched(&ctx));
        // …and the evaluation honors the frozen latch: at T_wet + 1.5 the
        // unlatched map would be FB; the latched map stays TB.  Quench-front
        // L semantics: z_qf is the most-downstream LATCHED position — here c1
        // itself (z = 0.5), so L = z − z_qf = 0 at the front node, floored to
        // DH_L_FRONT_MIN (counted as frontDistance).
        let h_latched = eval(&c, &ctx, &dh_state(&fluid, t_wet + 1.5, 0.3, mdot));
        let direct = darr_hartwig_heat_flux(
            &fluid,
            &DarrHartwigHeatFluxArgs {
                p: P,
                h_node: sat.hf + 0.3 * (sat.hg - sat.hf),
                t_node: sat.tsat,
                tw: t_wet + 1.5,
                g: gm,
                d: D,
                l: DH_L_FRONT_MIN,
                inlet_liquid_reynolds: None,
                latched: true,
            },
        )
        .unwrap();
        assert!(rel(h_latched, direct.h_eff) < 1e-12);
        close(h_latched, num(&g["hLatched"]), "hLatched vs TS");
        close(
            direct.h_eff,
            num(&g["directLatched"]),
            "directLatched vs TS",
        );
    }

    #[test]
    fn latch_update_is_a_no_op_without_shared_state_or_real_fluid_and_keeps_latch_on_missing_wall()
    {
        let fluid = Golden::fluid("paraH2");
        let mdot = 38.0 * flow_area(D);
        let st = dh_state(&fluid, 20.0, 0.3, mdot);
        // no shared state
        let mut ctx = dh_ctx(dh_shared());
        ctx.dar_hartwig = None;
        update_darr_hartwig_latches(&mut ctx, &[dh_cond()], &st);
        assert!(ctx.dar_hartwig.is_none());
        // is_real_fluid == false
        let mut ctx = dh_ctx(dh_shared());
        ctx.is_real_fluid = false;
        update_darr_hartwig_latches(&mut ctx, &[dh_cond()], &st);
        assert!(ctx.dar_hartwig.as_ref().unwrap().latch.is_empty());
        // missing wall temperature keeps the previous latch
        let mut ctx = dh_ctx(dh_shared());
        ctx.dar_hartwig.as_mut().unwrap().latch.insert(
            "c1".into(),
            DhLatchEntry {
                rewet_latched: true,
            },
        );
        let mut st2 = st.clone();
        st2.solid_t = Some(HashMap::new());
        update_darr_hartwig_latches(&mut ctx, &[dh_cond()], &st2);
        assert!(ctx.dar_hartwig.as_ref().unwrap().latch["c1"].rewet_latched);
    }

    fn tt_cond(front: bool) -> CorrelationConductor {
        CorrelationConductor::new("conv-ttwf", "A", "WALL", 0.1).with_correlation(
            ConvectionCorrelation {
                axial_position: Some(0.5),
                segment_length: Some(1.0),
                fluid_front: front,
                ..named(M::TtWf, D)
            },
        )
    }

    fn tt_ctx(accepted: Option<TtWfState>) -> CorrelationCtx {
        let mut ctx = ctx_ab(lh2(), true);
        if let Some(a) = accepted {
            ctx.tt_wf = Some(TtWfSharedState {
                state: [("conv-ttwf".to_string(), a)].into(),
                axial_position: [("conv-ttwf".to_string(), 0.5)].into(),
                wall: [("conv-ttwf".to_string(), TtWfWall::constant_cp(0.5, 385.0))].into(),
                last_snapshot: Default::default(),
            });
        }
        ctx
    }

    fn tt_state(fluid: &dyn RealFluidApi, tw: f64) -> CorrelationState {
        let sat = fluid.saturation_properties(P).unwrap();
        with_solid(
            state(
                "A",
                P,
                sat.tsat,
                Some(sat.hf + 0.5 * (sat.hg - sat.hf)),
                &[0.01],
            ),
            "WALL",
            tw,
        )
    }

    #[test]
    fn tt_wf_conductor_evaluates_the_integrated_closure_never_silent_d_h() {
        let g = Golden::case("paraH2.ttWf.plumbing");
        let fluid = Golden::fluid("paraH2");
        reset_solver_diagnostics();
        let accepted = TtWfState {
            f_wet: 0.3,
            rewet_latched: true,
        };
        let ctx = tt_ctx(Some(accepted));
        let h = eval(&tt_cond(false), &ctx, &tt_state(&fluid, 40.0));
        let sat = fluid.saturation_properties(P).unwrap();
        let wall = TtWfWall::constant_cp(0.5, 385.0);
        let gexp = (0.5 * 0.01) / flow_area(D);
        close(gexp, num(&g["Gexp"]), "G");
        let direct = tt_wf_heat_flux(
            &fluid,
            &TtWfHeatFluxArgs {
                p: P,
                h_node: sat.hf + 0.5 * (sat.hg - sat.hf),
                t_node: sat.tsat,
                tw: 40.0,
                g: gexp,
                d: D,
                l: 0.0,
                inlet_liquid_reynolds: None,
                segment_length: 1.0,
                wall: wall.as_context(),
                state: accepted,
                params: None,
                dt: 0.0,
            },
        )
        .unwrap();
        assert_eq!(h, direct.h_eff);
        close(h, num(&g["h"]), "h vs TS");
        close(direct.h_eff, num(&g["hDirect"]), "hDirect vs TS");
        assert_ne!(h, FALLBACK_H_FLOOR);
        // The Phase-1 guard counter stays at zero forever after integration.
        assert_eq!(get_solver_diagnostics().tt_wf.not_integrated_count, 0);
        // …and the frozen accepted state was not mutated by the h-map evaluation.
        assert_eq!(ctx.tt_wf.as_ref().unwrap().state["conv-ttwf"], accepted);
        reset_solver_diagnostics();
    }

    #[test]
    fn tt_wf_conductor_without_shared_state_takes_the_counted_loud_fallback() {
        let g = Golden::case("paraH2.ttWf.plumbing");
        let fluid = Golden::fluid("paraH2");
        reset_solver_diagnostics();
        let h = eval(&tt_cond(false), &tt_ctx(None), &tt_state(&fluid, 40.0));
        assert_eq!(h, FALLBACK_H_FLOOR);
        assert_eq!(num(&g["hNoState"]), FALLBACK_H_FLOOR);
        let d = get_solver_diagnostics().tt_wf;
        assert_eq!(d.invalid_input_count, 1);
        assert_eq!(d.not_integrated_count, 0);
        reset_solver_diagnostics();
    }

    #[test]
    fn tt_wf_state_lifecycle_matches_ts() {
        let g = Golden::case("paraH2.ttWf.lifecycle");
        let fluid = Golden::fluid("paraH2");
        for (name, scenario) in [("wetStart", &g["wetStart"]), ("quench", &g["quench"])] {
            let mut ctx = tt_ctx(Some(TtWfState {
                f_wet: 0.0,
                rewet_latched: false,
            }));
            ctx.tt_wf.as_mut().unwrap().state.clear();
            reset_solver_diagnostics();
            for (i, step) in scenario["log"].as_array().unwrap().iter().enumerate() {
                let tw = num(&step["Tw"]);
                let dt = step["dt"].as_f64();
                let st = tt_state(&fluid, tw);
                let snaps = update_tt_wf_states(&mut ctx, &[tt_cond(false)], &st, dt)
                    .unwrap()
                    .expect("ttWf state is present");
                let snap = snaps["conv-ttwf"];
                let want = &step["snapshot"];
                let ctxn = format!("{name} step {i}");
                close(snap.f_wet, num(&want["fWet"]), &format!("{ctxn} fWet"));
                assert_eq!(
                    snap.rewet_latched,
                    want["rewetLatched"].as_bool().unwrap(),
                    "{ctxn}"
                );
                assert_eq!(
                    snap.regime.as_str(),
                    want["regime"].as_str().unwrap(),
                    "{ctxn}"
                );
                let committed = ctx.tt_wf.as_ref().unwrap().state["conv-ttwf"];
                close(
                    committed.f_wet,
                    num(&step["state"]["fWet"]),
                    &format!("{ctxn} state"),
                );
                // the h-map then evaluates the accepted state
                close(
                    eval(&tt_cond(false), &ctx, &st),
                    num(&step["h"]),
                    &format!("{ctxn} h"),
                );
            }
            let d = get_solver_diagnostics().tt_wf;
            let want = &scenario["diagnostics"];
            assert_eq!(
                d.f_wet_clamp_count as f64,
                num(&want["fWetClampCount"]),
                "{name}"
            );
            assert_eq!(
                d.latch_set_count as f64,
                num(&want["latchSetCount"]),
                "{name}"
            );
            assert_eq!(
                d.latch_clear_count as f64,
                num(&want["latchClearCount"]),
                "{name}"
            );
            assert_eq!(
                d.invalid_input_count as f64,
                num(&want["invalidInputCount"]),
                "{name}"
            );
            assert_eq!(
                d.energy_limiter_count as f64,
                num(&want["energyLimiterCount"]),
                "{name}"
            );
            assert_eq!(
                d.supply_limiter_count as f64,
                num(&want["supplyLimiterCount"]),
                "{name}"
            );
            reset_solver_diagnostics();
        }
    }

    // ---- fluid-front dry-side gate (fluidFrontTransport.test.ts §C) ----

    struct Gate {
        ctx: CorrelationCtx,
        cond: CorrelationConductor,
        state: CorrelationState,
    }

    fn gate(a: Option<f64>, flagged: bool, f_wet: f64) -> Gate {
        use CorrelationNodeKind::{Boundary, Internal};
        let g = Golden::case("paraH2.fluidFront.gate");
        let (hn, mdot) = (num(&g["hNode"]), num(&g["mdot"]));
        let mut ctx = CorrelationCtx::new(
            lh2(),
            true,
            vec![
                openflume_core::correlations::CorrelationBranch::new("b1", "F0", "A"),
                openflume_core::correlations::CorrelationBranch::new("b2", "A", "F2"),
            ],
            nodes(&[
                ("F0", Boundary),
                ("A", Internal),
                ("F2", Boundary),
                ("WALL", Boundary),
            ]),
        );
        ctx.tt_wf = Some(TtWfSharedState {
            state: [(
                "conv0".to_string(),
                TtWfState {
                    f_wet,
                    rewet_latched: f_wet > 0.0,
                },
            )]
            .into(),
            axial_position: [("conv0".to_string(), 0.5)].into(),
            wall: [("conv0".to_string(), TtWfWall::constant_cp(0.1, 385.0))].into(),
            last_snapshot: Default::default(),
        });
        ctx.fluid_front = a.map(|a| FluidFrontSharedState {
            a: [("A".to_string(), a)].into(),
            boundary: Default::default(),
            node_ids: vec!["A".into()],
            prev_mass: [("A".to_string(), 1.0)].into(),
        });
        let cond = CorrelationConductor::new("conv0", "A", "WALL", std::f64::consts::PI * D)
            .with_correlation(ConvectionCorrelation {
                axial_position: Some(0.5),
                segment_length: Some(1.0),
                fluid_front: flagged,
                ..named(M::TtWf, D)
            });
        let mut st = state("A", P, 100.0, Some(hn), &[mdot, mdot]);
        st.node_mu = Some([("A".to_string(), 1e-5)].into());
        Gate {
            ctx,
            cond,
            state: with_solid(st, "WALL", 300.0),
        }
    }

    fn gate_h(a: Option<f64>, flagged: bool, f_wet: f64) -> f64 {
        let g = gate(a, flagged, f_wet);
        eval(&g.cond, &g.ctx, &g.state)
    }

    #[test]
    fn closed_gate_is_exactly_zero_open_gate_is_bit_identical_to_ungated() {
        let g = Golden::case("paraH2.fluidFront.gate");
        assert_eq!(gate_h(Some(0.0), true, 0.0), 0.0);
        let ungated = gate_h(None, false, 0.0);
        close(ungated, num(&g["hUngated"]), "hUngated vs TS");
        assert_eq!(gate_h(Some(1.0), true, 0.0), ungated);
        assert!(ungated > 0.0);
        for pair in g["sweep"].as_array().unwrap() {
            let (a, want) = (num(&pair[0]), num(&pair[1]));
            close(gate_h(Some(a), true, 0.0), want, &format!("sweep a = {a}"));
        }
    }

    #[test]
    fn smooth_sweep_in_a_is_c1_bounded_and_monotone() {
        let h1 = gate_h(Some(1.0), true, 0.0);
        let mut prev = 0.0;
        let da = 1e-3;
        let mut a: f64 = da;
        while a <= 1.0 + 1e-12 {
            let h = gate_h(Some(a.min(1.0)), true, 0.0);
            assert!(h >= 0.0);
            assert!(h <= h1 + 1e-9);
            assert!(h >= prev, "monotone non-decreasing");
            // smoothstep slope ≤ 1.5 ⇒ |Δh| ≤ 1.5·h1·Δa (tight C1 check)
            assert!((h - prev).abs() <= 1.6 * h1 * da);
            prev = h;
            a += da;
        }
        assert_eq!(prev, h1);
        // zero-slope ends (quadratic approach)
        let d = 1e-3;
        assert!(gate_h(Some(d), true, 0.0) <= 3.5 * d * d * h1);
        assert!(h1 - gate_h(Some(1.0 - d), true, 0.0) <= 3.5 * d * d * h1);
    }

    #[test]
    fn fully_wetted_conductor_gate_is_inert() {
        let g = Golden::case("paraH2.fluidFront.gate");
        let h0 = gate_h(Some(0.0), true, 1.0);
        let h05 = gate_h(Some(0.5), true, 1.0);
        let h1 = gate_h(Some(1.0), true, 1.0);
        assert_eq!(h0, h1);
        assert_eq!(h05, h1);
        assert!(h1 > 0.0);
        for (got, want) in [h0, h05, h1].iter().zip(nums(&g["fWet1"])) {
            close(*got, want, "fWet = 1");
        }
    }

    #[test]
    fn flag_off_with_transport_state_present_gate_not_applied() {
        let g = Golden::case("paraH2.fluidFront.gate");
        let h = gate_h(Some(0.0), false, 0.0);
        assert_eq!(h, gate_h(None, false, 0.0));
        close(h, num(&g["flagOffAZero"]), "flagOffAZero");
    }

    #[test]
    fn boundary_attached_conductor_reads_the_configured_boundary_value() {
        let g = Golden::case("paraH2.fluidFront.gate");
        let b = &g["boundary"];
        let (hn, mdot) = (num(&g["hNode"]), num(&g["mdot"]));
        let base = gate(None, false, 0.0);
        let cond_b = |flagged: bool| {
            let mut c = base.cond.clone();
            c.from = "F0".into();
            c.to = "WALL".into();
            c.correlation.as_mut().unwrap().fluid_front = flagged;
            c
        };
        let state_f0 = with_solid(
            {
                let mut s = state("F0", P, 100.0, Some(hn), &[mdot, mdot]);
                s.node_mu = Some([("F0".to_string(), 1e-5)].into());
                s
            },
            "WALL",
            300.0,
        );
        let mk_ff = |bnd: Option<f64>| FluidFrontSharedState {
            a: [("A".to_string(), 0.5)].into(),
            boundary: bnd
                .map(|b| [("F0".to_string(), b)].into())
                .unwrap_or_default(),
            node_ids: vec!["A".into()],
            prev_mass: [("A".to_string(), 1.0)].into(),
        };
        let ungated = eval(&cond_b(false), &base.ctx, &state_f0);
        assert!(ungated > 0.0);
        close(ungated, num(&b["ungated"]), "ungated");
        let mut ctx = base.ctx.clone();
        // a_bnd = 1 (cryogenic inlet): fully open gate — bit-identical.
        ctx.fluid_front = Some(mk_ff(Some(1.0)));
        let open = eval(&cond_b(true), &ctx, &state_f0);
        assert_eq!(open, ungated);
        close(open, num(&b["open"]), "open");
        // a_bnd = 0 (warm boundary) or absent: gate fully closed — exactly 0.
        ctx.fluid_front = Some(mk_ff(Some(0.0)));
        assert_eq!(eval(&cond_b(true), &ctx, &state_f0), 0.0);
        ctx.fluid_front = Some(mk_ff(None));
        assert_eq!(eval(&cond_b(true), &ctx, &state_f0), 0.0);
        assert_eq!(num(&b["warm"]), 0.0);
        assert_eq!(num(&b["absent"]), 0.0);
    }

    #[test]
    fn partially_open_gate_is_relaxed_but_not_floored() {
        let g = Golden::case("paraH2.fluidFront.gate");
        let gt = gate(Some(0.5), true, 0.0);
        let h = evaluate_convection_h(&gt.cond, &gt.ctx, &gt.state, Some(100.0), None).unwrap();
        close(h, num(&g["hGatedRelaxed"]), "hGatedRelaxed");
        // under-relaxation: prev + H_RELAX·(gated − prev) with gated from the unrelaxed call
        let gated = eval(&gt.cond, &gt.ctx, &gt.state);
        close(h, 100.0 + H_RELAX * (gated - 100.0), "relax identity");
    }
}

mod external_transport {
    use super::*;

    #[test]
    fn custom_h_that_carries_its_own_transport_evaluates_on_a_fluid_without_viscosity() {
        let g = Golden::case("r21.externalTransport");
        let (p, t) = (num(&g["P"]), num(&g["T"]));
        for row in g["rows"].as_array().unwrap() {
            let expr = row["expr"].as_str().unwrap();
            let with_h = row["withH"].as_bool().unwrap();
            let c = cond(
                ConvectionCorrelation {
                    diameter: Some(0.01),
                    params: Some([("h0".to_string(), 500.0)].into()),
                    ..ConvectionCorrelation::custom(expr)
                },
                0.1 / 4.0,
            );
            let hn = row["hNode"].as_f64();
            assert_eq!(hn.is_some(), with_h);
            let st = state("A", p, t, hn, &[0.02]);
            let h = eval(&c, &ctx_ab(recorded("r21"), true), &st);
            close(h, num(&row["h"]), expr);
        }
    }
}
