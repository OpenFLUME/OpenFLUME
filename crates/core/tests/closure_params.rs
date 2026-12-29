//! Closure parameters (scientific tier).
//!
//! ClosureParams — resolution semantics, structural exclusion of solver
//! numerics, bit-identity of the default path, and end-to-end plumbing.
//!
//! The load-bearing guarantees:
//!   1. `closureParams` unspecified  ≡  `closureParams` fully defaulted
//!      (bit-identical arithmetic — strict equality, never tolerances).
//!   2. Numerical-hack knobs (relaxation, floors, blend sharpness, trust
//!      region, thresholds, iteration caps, FD steps) are STRUCTURALLY
//!      unreachable: no fields exist, and the resolver drops unknown keys.
//!   3. Non-default parameters demonstrably REACH the physics (otherwise the
//!      calibration surface would be dead wiring).
//!
//! Resolution, validation, the friction plumbing and the convection plumbing
//! run now.  The convection cases evaluate against a `FluidModel` replaying
//! the property calls recorded from the TypeScript `RealFluid`
//! (`support::recorded`, `golden/gen_correlation_cases.ts`) and have a
//! twin on the live model.

mod support;

use openflume_core::fluids::FluidModelExt;

use openflume_core::closure_params::{
    ClosureParams, DEFAULT_CLOSURE_PARAMS, DittusBoelterOverrides, MiropolskiiOverrides,
    ResolvedClosureParams, SwameeJainOverrides, resolve_closure_params, validate_closure_params,
};

// ---------------------------------------------------------------------------
// Resolution & structural exclusion (no fluids needed)
// ---------------------------------------------------------------------------

mod closure_params_resolution {
    use super::*;

    #[test]
    fn undefined_resolves_to_the_published_defaults() {
        assert_eq!(resolve_closure_params(None), DEFAULT_CLOSURE_PARAMS);
        assert_eq!(ResolvedClosureParams::default(), DEFAULT_CLOSURE_PARAMS);
    }

    #[test]
    fn published_defaults_are_pinned_exactly_bit_identity_anchor() {
        let d = DEFAULT_CLOSURE_PARAMS;
        assert_eq!(d.dittus_boelter.leading_coefficient, 0.023);
        assert_eq!(d.dittus_boelter.reynolds_exponent, 0.8);
        assert_eq!(d.dittus_boelter.prandtl_exponent, 0.4);
        assert_eq!(d.miropolskii.leading_coefficient, 0.023);
        assert_eq!(d.miropolskii.reynolds_exponent, 0.8);
        assert_eq!(d.miropolskii.prandtl_exponent, 0.4);
        assert_eq!(d.miropolskii.y_coefficient, 0.1);
        assert_eq!(d.miropolskii.y_density_exponent, 0.4);
        assert_eq!(d.miropolskii.y_quality_exponent, 0.4);
        assert_eq!(d.swamee_jain.leading_coefficient, 0.25);
        assert_eq!(d.swamee_jain.roughness_divisor, 3.7);
        assert_eq!(d.swamee_jain.reynolds_coefficient, 5.74);
        assert_eq!(d.swamee_jain.reynolds_exponent, 0.9);
        assert_eq!(d.solid_cp_scale, 1.0);
        // …and the serialised form carries exactly the TS field names.
        assert_eq!(
            serde_json::to_value(d).unwrap(),
            serde_json::json!({
                "dittusBoelter": {
                    "leadingCoefficient": 0.023,
                    "reynoldsExponent": 0.8,
                    "prandtlExponent": 0.4
                },
                "miropolskii": {
                    "leadingCoefficient": 0.023,
                    "reynoldsExponent": 0.8,
                    "prandtlExponent": 0.4,
                    "yCoefficient": 0.1,
                    "yDensityExponent": 0.4,
                    "yQualityExponent": 0.4
                },
                "swameeJain": {
                    "leadingCoefficient": 0.25,
                    "roughnessDivisor": 3.7,
                    "reynoldsCoefficient": 5.74,
                    "reynoldsExponent": 0.9
                },
                "solidCpScale": 1.0
            })
        );
    }

    #[test]
    fn partial_overrides_merge_over_defaults_untouched_groups_stay_default() {
        let r = resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                leading_coefficient: Some(0.03),
                ..Default::default()
            }),
            ..Default::default()
        }));
        assert_eq!(r.miropolskii.leading_coefficient, 0.03);
        let mut expected = DEFAULT_CLOSURE_PARAMS.miropolskii;
        expected.leading_coefficient = 0.03;
        assert_eq!(r.miropolskii, expected);
        assert_eq!(r.dittus_boelter, DEFAULT_CLOSURE_PARAMS.dittus_boelter);
        assert_eq!(r.swamee_jain, DEFAULT_CLOSURE_PARAMS.swamee_jain);
        assert_eq!(r.solid_cp_scale, 1.0);
    }

    #[test]
    fn structural_exclusion_solver_numerics_keys_cannot_reach_the_resolver() {
        // Smuggle every numerical-hack knob a calibration must never touch,
        // through the JSON door a config would use.  The TypeScript resolver
        // dropped such keys silently; the Rust decoder is stricter
        // (`deny_unknown_fields` on the persisted type) and rejects them, so
        // they cannot reach the resolver at all.
        let top = [
            ("hRelax", serde_json::json!(0.99)),
            ("H_RELAX", serde_json::json!(0.99)),
            ("FALLBACK_H_FLOOR", serde_json::json!(42)),
            ("trustRegionDelta", serde_json::json!(5)),
            ("ptcDeltaTau", serde_json::json!(1e6)),
            ("zeroFlowThreshold", serde_json::json!(1)),
            ("blendSharpness", serde_json::json!(1000)),
            ("maxIterations", serde_json::json!(1)),
            ("fdStep", serde_json::json!(1e-9)),
        ];
        for (key, value) in top {
            let doc = serde_json::json!({ key: value });
            assert!(
                serde_json::from_value::<ClosureParams>(doc).is_err(),
                "top-level key {key} must be rejected"
            );
        }
        let nested = [
            serde_json::json!({ "dittusBoelter": { "laminarNusselt": 9.99 } }),
            serde_json::json!({ "dittusBoelter": { "blendLoRe": 1 } }),
            serde_json::json!({ "swameeJain": { "laminarCoefficient": 32 } }),
            serde_json::json!({ "miropolskii": { "qualityClamp": 0.5 } }),
        ];
        for doc in nested {
            assert!(
                serde_json::from_value::<ClosureParams>(doc.clone()).is_err(),
                "{doc} must be rejected"
            );
        }
        // What remains decodable resolves to exactly the default groups, and
        // the serialised form has EXACTLY the default group's keys.
        let r = resolve_closure_params(Some(&ClosureParams::default()));
        assert_eq!(r, DEFAULT_CLOSURE_PARAMS);
        let keys = |v: &serde_json::Value| -> Vec<String> {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        let (rj, dj) = (
            serde_json::to_value(r).unwrap(),
            serde_json::to_value(DEFAULT_CLOSURE_PARAMS).unwrap(),
        );
        assert_eq!(keys(&rj), keys(&dj));
        for g in ["dittusBoelter", "miropolskii", "swameeJain"] {
            assert_eq!(keys(&rj[g]), keys(&dj[g]));
        }
        assert!(rj.get("hRelax").is_none());
        assert!(rj.get("FALLBACK_H_FLOOR").is_none());
        // The numerics constants still live where they always lived (untouched):
        assert_eq!(openflume_core::correlations::H_RELAX, 0.5);
        assert_eq!(openflume_core::correlations::FALLBACK_H_FLOOR, 5.0);
    }

    #[test]
    fn explicit_undefined_values_fall_back_to_defaults() {
        // `undefined` / absent / JSON null all deserialise to None.
        let p: ClosureParams = serde_json::from_value(serde_json::json!({
            "swameeJain": { "reynoldsExponent": null, "reynoldsCoefficient": 6.0 }
        }))
        .unwrap();
        let r = resolve_closure_params(Some(&p));
        assert_eq!(r.swamee_jain.reynolds_exponent, 0.9);
        assert_eq!(r.swamee_jain.reynolds_coefficient, 6.0);
        // Built directly:
        let r = resolve_closure_params(Some(&ClosureParams {
            swamee_jain: Some(SwameeJainOverrides {
                reynolds_exponent: None,
                reynolds_coefficient: Some(6.0),
                ..Default::default()
            }),
            ..Default::default()
        }));
        assert_eq!(r.swamee_jain.reynolds_exponent, 0.9);
    }

    #[test]
    fn empty_closure_params_resolve_bit_identically_to_unspecified() {
        let a = resolve_closure_params(None);
        let b = resolve_closure_params(Some(&ClosureParams::default()));
        assert_eq!(a, b);
        // Serialisation of an empty config adds no keys.
        assert_eq!(
            serde_json::to_value(ClosureParams::default()).unwrap(),
            serde_json::json!({})
        );
    }
}

mod closure_params_validation {
    use super::*;

    #[test]
    fn accepts_defaults_and_sensible_overrides() {
        assert_eq!(
            validate_closure_params(&ClosureParams::default()),
            Vec::<String>::new()
        );
        assert_eq!(
            validate_closure_params(&ClosureParams {
                miropolskii: Some(MiropolskiiOverrides {
                    leading_coefficient: Some(0.03),
                    y_coefficient: Some(0.0),
                    ..Default::default()
                }),
                solid_cp_scale: Some(1.2),
                ..Default::default()
            }),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rejects_non_positive_non_finite_values() {
        let errs = validate_closure_params(&ClosureParams {
            dittus_boelter: Some(DittusBoelterOverrides {
                leading_coefficient: Some(-0.023),
                ..Default::default()
            }),
            miropolskii: Some(MiropolskiiOverrides {
                y_coefficient: Some(-1.0),
                ..Default::default()
            }),
            swamee_jain: Some(SwameeJainOverrides {
                roughness_divisor: Some(f64::NAN),
                ..Default::default()
            }),
            solid_cp_scale: Some(0.0),
        });
        assert_eq!(errs.len(), 4);
        let all = errs.join(" ");
        assert!(all.contains("dittusBoelter.leadingCoefficient"));
        assert!(all.contains("miropolskii.yCoefficient"));
        assert!(all.contains("swameeJain.roughnessDivisor"));
        assert!(all.contains("solidCpScale"));
        // Exact wording and order (the TS messages, `got` rendered as JS would).
        assert_eq!(
            errs,
            vec![
                "closureParams.dittusBoelter.leadingCoefficient must be a positive finite number (got -0.023)",
                "closureParams.miropolskii.yCoefficient must be a non-negative finite number (got -1)",
                "closureParams.swameeJain.roughnessDivisor must be a positive finite number (got NaN)",
                "closureParams.solidCpScale must be a positive finite number (got 0)",
            ]
        );
    }

    #[test]
    fn exponents_must_be_finite_but_may_be_negative_or_zero() {
        let errs = validate_closure_params(&ClosureParams {
            dittus_boelter: Some(DittusBoelterOverrides {
                reynolds_exponent: Some(-0.5),
                prandtl_exponent: Some(f64::INFINITY),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(
            errs,
            vec!["closureParams.dittusBoelter.prandtlExponent must be finite (got Infinity)"]
        );
    }

    #[test]
    fn validate_network_surfaces_closure_params_errors() {
        // TS uses its chilldown `minimalNetwork()`; the assertion only needs a
        // valid network carrying `closureParams`, so a one-pipe water network
        // stands in.
        let cfg = serde_json::json!({
            "meta": { "name": "closure", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "closureParams": { "solidCpScale": -1 },
            "nodes": [
                { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "branches": [{ "id": "p", "from": "a", "to": "b",
                "component": { "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 } }],
        });
        let cfg = openflume_core::config::decode_network_config(&cfg).unwrap();
        let errs = openflume_core::validate::validate_network(&cfg);
        assert!(
            errs.iter()
                .any(|e| e.contains("closureParams.solidCpScale")),
            "{errs:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Friction bit-identity (no fluids needed in TS; needs components here)
// ---------------------------------------------------------------------------

mod swamee_jain_closure_plumbing {
    // RE_SWEEP = [1, 10, 100, 1000, 2299, 2300, 2301, 3000, 3999, 4000, 4001,
    //             1e4, 1e5, 1e6, 1e7, 1e8, Infinity];  EPS_D = [0, 1e-6, 1e-4, 1e-2]

    use super::DEFAULT_CLOSURE_PARAMS;
    use openflume_core::components::friction_factor::{
        PO_CIRCULAR, darcy_friction_factor, darcy_friction_factor_default,
    };
    use openflume_core::components::{Bend, BranchComponent, DropContext, Pipe};
    use openflume_core::dual::{Dual, constant};

    const RE_SWEEP: [f64; 17] = [
        1.0,
        10.0,
        100.0,
        1000.0,
        2299.0,
        2300.0,
        2301.0,
        3000.0,
        3999.0,
        4000.0,
        4001.0,
        1e4,
        1e5,
        1e6,
        1e7,
        1e8,
        f64::INFINITY,
    ];
    const EPS_D: [f64; 4] = [0.0, 1e-6, 1e-4, 1e-2];

    #[test]
    fn scalar_path_explicit_defaults_are_strictly_identical_to_omitted() {
        for re in RE_SWEEP {
            for e in EPS_D {
                let a =
                    darcy_friction_factor(re, e, &DEFAULT_CLOSURE_PARAMS.swamee_jain, PO_CIRCULAR);
                assert_eq!(a.to_bits(), darcy_friction_factor_default(re, e).to_bits());
            }
        }
    }

    #[test]
    fn dual_path_value_and_derivative_strictly_identical_to_omitted() {
        for re in RE_SWEEP {
            for e in EPS_D {
                let a: Dual = darcy_friction_factor(
                    constant(re),
                    e,
                    &DEFAULT_CLOSURE_PARAMS.swamee_jain,
                    PO_CIRCULAR,
                );
                let b: Dual = darcy_friction_factor_default(constant(re), e);
                assert_eq!(a.v.to_bits(), b.v.to_bits());
                assert_eq!(a.d.to_bits(), b.d.to_bits());
            }
        }
    }

    #[test]
    fn component_level_pipe_bend_with_explicit_defaults_are_strictly_identical() {
        let sj = DEFAULT_CLOSURE_PARAMS.swamee_jain;
        let ctx = DropContext::default();
        for mdot in [-5.0, -0.01, 0.01, 0.1, 1.0, 50.0] {
            let p1 = Pipe::new(10.0, 0.05, 1e-5);
            let p2 = Pipe::new(10.0, 0.05, 1e-5).with_friction_params(sj);
            assert_eq!(
                p2.pressure_drop(mdot, 1000.0, 1e-3, &ctx)
                    .unwrap()
                    .to_bits(),
                p1.pressure_drop(mdot, 1000.0, 1e-3, &ctx)
                    .unwrap()
                    .to_bits()
            );
            let dd = |p: &Pipe| {
                p.pressure_drop_dual(constant(mdot), Dual::from(1000.0), Dual::from(1e-3), &ctx)
                    .unwrap()
            };
            let (d1, d2) = (dd(&p1), dd(&p2));
            assert_eq!(d2.v.to_bits(), d1.v.to_bits());
            assert_eq!(d2.d.to_bits(), d1.d.to_bits());

            let b1 = Bend::new(0.05, 90.0, 2.0, 1e-5);
            let b2 = Bend::new(0.05, 90.0, 2.0, 1e-5).with_friction_params(sj);
            assert_eq!(
                b2.pressure_drop(mdot, 1000.0, 1e-3, &ctx)
                    .unwrap()
                    .to_bits(),
                b1.pressure_drop(mdot, 1000.0, 1e-3, &ctx)
                    .unwrap()
                    .to_bits()
            );
        }
    }

    #[test]
    fn non_default_swamee_jain_constants_reach_the_friction_factor() {
        let (re, e) = (1e5, 1e-4);
        let base = darcy_friction_factor_default(re, e);
        let mut sj = DEFAULT_CLOSURE_PARAMS.swamee_jain;
        sj.reynolds_coefficient = 2.0 * 5.74;
        let bumped = darcy_friction_factor(re, e, &sj, PO_CIRCULAR);
        assert!(bumped > base); // larger Re-term ⇒ larger f
    }
}

// ---------------------------------------------------------------------------
// Convection bit-identity + reachability (real fluids)
// ---------------------------------------------------------------------------

mod convection_closure_plumbing {
    use super::*;
    use openflume_core::components::BranchComponent;
    use openflume_core::components::SharedFluid;
    use openflume_core::components::heated_pipe::HeatedPipe;
    use openflume_core::correlations::{
        CorrelationConductor, FALLBACK_H_FLOOR, evaluate_convection_h, miropolskii_pipe_h,
    };
    use openflume_core::schema::{BoilingModel, CorrelationModel as M};
    use support::corr::{cond, ctx_ab, ctx_series, live, named, recorded, state};

    fn eval(
        c: &CorrelationConductor,
        ctx: &openflume_core::correlations::CorrelationCtx,
        s: &openflume_core::correlations::CorrelationState,
    ) -> f64 {
        evaluate_convection_h(c, ctx, s, None, None).unwrap()
    }

    fn dittus_boelter_defaults_identical(fluid: SharedFluid) {
        let (p, t) = (1e5, 300.0);
        let h_node = fluid.enthalpy_pt(p, t).unwrap();
        let c = cond(named(M::DittusBoelter, 0.1), 1.0);
        for mdot in [0.5, 5.0, 50.0] {
            let s = state("A", p, t, Some(h_node), &[mdot]);
            let omitted = ctx_ab(fluid.clone(), true);
            let mut defaulted = ctx_ab(fluid.clone(), true);
            defaulted.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
            assert_eq!(eval(&c, &defaulted, &s), eval(&c, &omitted, &s));
        }
    }

    #[test]
    fn dittus_boelter_explicit_defaults_strictly_identical_to_omitted() {
        dittus_boelter_defaults_identical(recorded("water"));
    }

    #[test]
    fn dittus_boelter_explicit_defaults_strictly_identical_to_omitted_live() {
        dittus_boelter_defaults_identical(live("Water"));
    }

    fn miropolskii_two_phase_defaults_identical(fluid: SharedFluid) {
        let p = 5e5;
        let sat = fluid.saturation(p).unwrap();
        let h_mix = 0.5 * (sat.hf + sat.hg); // quality 0.5 — two-phase
        let c = cond(named(M::Miropolskii, 0.015875), 1.0);
        for mdot in [0.02, 0.2, 2.0] {
            let s = state("A", p, sat.tsat, Some(h_mix), &[mdot, mdot]);
            let omitted = ctx_series(fluid.clone());
            let mut defaulted = ctx_series(fluid.clone());
            defaulted.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
            let h_omitted = eval(&c, &omitted, &s);
            assert_eq!(eval(&c, &defaulted, &s), h_omitted);
            // not the floor: a real evaluation
            assert!(h_omitted > FALLBACK_H_FLOOR);
        }
    }

    #[test]
    fn miropolskii_two_phase_explicit_defaults_strictly_identical_to_omitted() {
        miropolskii_two_phase_defaults_identical(recorded("nitrogen"));
    }

    #[test]
    fn miropolskii_two_phase_explicit_defaults_strictly_identical_to_omitted_live() {
        miropolskii_two_phase_defaults_identical(live("Nitrogen"));
    }

    fn closure_constants_reach(fluid: SharedFluid) {
        let p = 5e5;
        let sat = fluid.saturation(p).unwrap();
        let h_mix = 0.5 * (sat.hf + sat.hg);
        let c = cond(named(M::Miropolskii, 0.015875), 1.0);
        let mut ctx = ctx_series(fluid);
        ctx.branches.truncate(1);
        ctx.closure_params = Some(DEFAULT_CLOSURE_PARAMS);
        let s = state("A", p, sat.tsat, Some(h_mix), &[0.2]);
        let h0 = eval(&c, &ctx, &s);
        ctx.closure_params = Some(resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                leading_coefficient: Some(2.0 * 0.023),
                ..Default::default()
            }),
            ..Default::default()
        })));
        let h1 = eval(&c, &ctx, &s);
        // h is linear in the leading coefficient (no floor binding: h0 >> 5)
        assert!((h1 / h0 - 2.0).abs() < 1e-12);

        // Y-coefficient zeroing must RAISE film-boiling h (Y ≤ 1 by construction)
        ctx.closure_params = Some(resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                y_coefficient: Some(0.0),
                ..Default::default()
            }),
            ..Default::default()
        })));
        let h2 = eval(&c, &ctx, &s);
        assert!(h2 > h0);

        // …and the Dittus–Boelter constants reach the single-phase path
        let db = cond(named(M::DittusBoelter, 0.015875), 1.0);
        let mut dctx = ctx_ab(ctx.fluid.clone(), true);
        let h_liq = ctx.fluid.enthalpy_pt(p, 80.0).unwrap();
        let sl = state("A", p, 80.0, Some(h_liq), &[0.5]);
        let b0 = eval(&db, &dctx, &sl);
        dctx.closure_params = Some(resolve_closure_params(Some(&ClosureParams {
            dittus_boelter: Some(DittusBoelterOverrides {
                leading_coefficient: Some(2.0 * 0.023),
                ..Default::default()
            }),
            ..Default::default()
        })));
        // (a turbulent state: Re ≫ 4000, so h is linear in the coefficient)
        assert!((eval(&db, &dctx, &sl) / b0 - 2.0).abs() < 1e-12);
    }

    #[test]
    fn closure_constants_reach_the_convection_h_both_models() {
        closure_constants_reach(recorded("nitrogen"));
    }

    #[test]
    fn closure_constants_reach_the_convection_h_both_models_live() {
        closure_constants_reach(live("Nitrogen"));
    }

    fn heated_pipe_honours_closure(fluid: SharedFluid) {
        let p = 5e5;
        let sat = fluid.saturation(p).unwrap();
        let h_mix = 0.5 * (sat.hf + sat.hg);
        // A 1 m pipe: the dome piece then takes 7.1 kW at the default
        // coefficient and 14 kW doubled, both short of the 17 kW that dries
        // out 0.2 kg/s at quality 0.5, so Q = h·πDL·(T_w − T_sat) is linear in
        // the coefficient.  At 10 m the stream dries out within the pipe and
        // the heat is capped by ṁ (h_g − h_in) plus the vapor's share.
        let mk = |closure: Option<&ResolvedClosureParams>| {
            HeatedPipe::new(
                1.0,
                0.015875,
                1.5e-6,
                0.0,
                50.0,
                300.0,
                Some(BoilingModel::Miropolskii),
                closure,
                miropolskii_pipe_h,
            )
        };
        let heat = |hp: &HeatedPipe| {
            hp.branch_heat(0.2, 90.0, 1000.0, Some(&fluid), Some(p), Some(h_mix))
                .unwrap()
        };
        let q0 = heat(&mk(None));
        let q1 = heat(&mk(Some(&DEFAULT_CLOSURE_PARAMS)));
        assert_eq!(q1, q0);
        let doubled = resolve_closure_params(Some(&ClosureParams {
            miropolskii: Some(MiropolskiiOverrides {
                leading_coefficient: Some(2.0 * 0.023),
                ..Default::default()
            }),
            ..Default::default()
        }));
        let q2 = heat(&mk(Some(&doubled)));
        assert!(
            q2 < 0.2 * (sat.hg - h_mix),
            "the doubled case stays in the dome"
        );
        assert!((q2 / q0 - 2.0).abs() < 1e-12);
    }

    #[test]
    fn heated_pipe_miropolskii_branch_honours_the_threaded_closure_params() {
        heated_pipe_honours_closure(recorded("nitrogen"));
    }

    #[test]
    fn heated_pipe_miropolskii_branch_honours_the_threaded_closure_params_live() {
        heated_pipe_honours_closure(live("Nitrogen"));
    }

    #[test]
    fn heated_pipe_boiling_h_is_the_real_correlation_through_the_constructed_component() {
        // The component registry wires `correlations::miropolskii_pipe_h`
        // (ConstructEnv::new); the closure params reach it from the config.
        use openflume_core::components::registry::ConstructEnv;
        let user_definition =
            |_: &str| -> Result<_, openflume_core::usercode::sandbox::UserCodeError> {
                unreachable!("no user components")
            };
        let env = ConstructEnv::new("b1", &DEFAULT_CLOSURE_PARAMS, &user_definition);
        let f: openflume_core::components::heated_pipe::MiropolskiiPipeH = env.miropolskii_pipe_h;
        let fluid = recorded("nitrogen");
        let p = 5e5;
        let sat = fluid.saturation(p).unwrap();
        let h_mix = 0.5 * (sat.hf + sat.hg);
        let via_env = f(0.2, 0.015875, &*fluid, p, h_mix, &DEFAULT_CLOSURE_PARAMS).unwrap();
        let direct =
            miropolskii_pipe_h(0.2, 0.015875, &*fluid, p, h_mix, &DEFAULT_CLOSURE_PARAMS).unwrap();
        assert_eq!(via_env, direct);
        assert!(via_env > FALLBACK_H_FLOOR);
    }
}

// ---------------------------------------------------------------------------
// End-to-end: transient bit-identity of defaults, cp-scale plumbing
// ---------------------------------------------------------------------------

mod end_to_end_plumbing_real_fluid_transient {
    use super::*;
    use openflume_core::schema::{NetworkConfig, TransientResult};
    use openflume_core::solid_properties::{SolidProperty, get_solid_material_table};
    use serde_json::{Value, json};

    /// Small two-phase chilldown network (N=2, 6 m, Nitrogen, endTime 20 s,
    /// dt 10 s fixed).
    fn minimal_network() -> Value {
        let n = 2usize;
        let (l, p_in, p_out, t_init) = (6.0, 0.5169e6, 101325.0, 300.0);
        let (d, od, roughness, rho_cu) = (0.015875_f64, 0.01905_f64, 1.5e-6, 8960.0);
        let seg_l = l / n as f64;
        let a_fluid = (std::f64::consts::PI / 4.0) * d * d;
        let a_metal = (std::f64::consts::PI / 4.0) * (od * od - d * d);
        let vol = a_fluid * seg_l;
        let mass_solid = rho_cu * a_metal * seg_l;
        let conv_area = std::f64::consts::PI * d * seg_l;
        let mut conductors: Vec<Value> = (0..3)
            .map(|i| json!({ "id": format!("conv{i}"), "from": format!("f{i}"), "to": format!("s{i}"),
                "type": { "kind": "convection", "area": conv_area,
                    "correlation": { "model": "miropolskii", "diameter": d, "flowArea": a_fluid } } }))
            .collect();
        conductors.extend((0..2).map(|i| json!({ "id": format!("cond{i}"), "from": format!("s{i}"),
            "to": format!("s{}", i + 1), "type": { "kind": "conduction", "k": 400, "area": a_metal, "length": seg_l } })));
        json!({
            "meta": { "name": "closureParams test network", "version": 2 },
            "settings": { "mode": "transient", "tolerance": 1e-5, "maxIterations": 200, "relaxation": 0.7,
                "endTime": 20, "dt": 10, "timeStepping": "fixed" },
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            "nodes": [
                { "id": "f0", "type": "boundary", "x": 0, "y": 0, "pressure": p_in, "quality": 0 },
                { "id": "f1", "type": "internal", "x": 1, "y": 0, "pressure": (p_in + p_out) / 2.0, "temperature": t_init, "volume": vol },
                { "id": "f2", "type": "boundary", "x": 2, "y": 0, "pressure": p_out, "temperature": t_init }
            ],
            "solidNodes": (0..3).map(|i| json!({ "id": format!("s{i}"), "type": "solid", "x": i, "y": 1,
                "temperature": t_init, "mass": mass_solid, "cp": 385 })).collect::<Vec<_>>(),
            "conductors": conductors,
            "branches": (0..2).map(|i| json!({ "id": format!("pipe{i}"), "from": format!("f{i}"), "to": format!("f{}", i + 1),
                "component": { "type": "pipe", "length": seg_l, "diameter": d, "roughness": roughness } })).collect::<Vec<_>>()
        })
    }

    fn run(v: Value) -> TransientResult {
        support::solve::transient(&support::solve::cfg(v))
    }

    fn same(a: &TransientResult, b: &TransientResult) {
        assert_eq!(
            serde_json::to_string(a).unwrap(),
            serde_json::to_string(b).unwrap()
        );
    }

    #[test]
    fn unspecified_closure_params_equal_explicit_defaults_bit_identical_trajectories() {
        let a = run(minimal_network());
        assert!(a.converged);
        let mut b = minimal_network();
        b["closureParams"] = serde_json::to_value(resolve_closure_params(None)).unwrap();
        let mut c = minimal_network();
        c["closureParams"] = json!({});
        same(&run(b), &a);
        same(&run(c), &a);
    }

    #[test]
    fn solid_cp_scale_on_constant_cp_equals_hand_scaled_cp_and_differs_from_default() {
        let mut scaled = minimal_network();
        scaled["closureParams"] = json!({ "solidCpScale": 2 });
        let scaled = run(scaled);
        let mut manual = minimal_network();
        for s in manual["solidNodes"].as_array_mut().unwrap() {
            s["cp"] = json!(770); // = 385 × 2
        }
        same(&scaled, &run(manual));
        let base = run(minimal_network());
        // The parameter demonstrably reaches the physics.
        assert_ne!(
            scaled.solid_nodes.as_ref().unwrap()["s1"].temperature,
            base.solid_nodes.as_ref().unwrap()["s1"].temperature
        );
    }

    #[test]
    fn solid_cp_scale_on_a_material_cp_curve_equals_explicit_scaled_table() {
        let mk = |cp: Value, closure: Option<Value>| {
            let mut c = minimal_network();
            for s in c["solidNodes"].as_array_mut().unwrap() {
                s["cp"] = cp.clone();
            }
            if let Some(cl) = closure {
                c["closureParams"] = cl;
            }
            c
        };
        let via_scale = run(mk(
            json!({ "material": "ofhc-copper" }),
            Some(json!({ "solidCpScale": 1.1 })),
        ));
        let table: Vec<[f64; 2]> = get_solid_material_table("ofhc-copper", SolidProperty::Cp)
            .unwrap()
            .into_iter()
            .map(|p| {
                let [t, v]: [f64; 2] =
                    serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
                [t, v * 1.1]
            })
            .collect();
        let via_table = run(mk(json!({ "table": table }), None));
        same(&via_scale, &via_table);
    }

    #[test]
    fn build_solver_context_carries_resolved_params_into_the_correlation_context() {
        let mut v = minimal_network();
        v["closureParams"] = json!({ "miropolskii": { "leadingCoefficient": 0.03 } });
        let cfg: NetworkConfig = support::solve::cfg(v);
        let ctx = openflume_core::solver::build_solver_context(&cfg).unwrap();
        assert_eq!(ctx.closure_params.miropolskii.leading_coefficient, 0.03);
        assert_eq!(
            ctx.closure_params.dittus_boelter,
            DEFAULT_CLOSURE_PARAMS.dittus_boelter
        );
        let pipe = ctx.branches[0].component.as_pipe().unwrap();
        assert_eq!(pipe.friction_params, DEFAULT_CLOSURE_PARAMS.swamee_jain);
    }
}
