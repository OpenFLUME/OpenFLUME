//! Port of src/core/__tests__/closureParams.test.ts (scientific tier).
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
//! Resolution, validation and the friction plumbing run now. The remaining plumbing cases need the
//! correlations, real-fluid and solver ports and are `#[ignore]`d until then
//! (listed in PORTING.md).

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
        // (The TS also asserts H_RELAX === 0.5 and FALLBACK_H_FLOOR === 5 from
        // correlations; those constants are checked where correlations lands.)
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
    #[ignore = "pending: validate port"]
    fn validate_network_surfaces_closure_params_errors() {
        // TS: minimalNetwork() with `closureParams = { solidCpScale: -1 }` ->
        // validate_network(cfg) contains an error including
        // "closureParams.solidCpScale".
        unimplemented!("re-enable when `validate` lands");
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
    #[test]
    #[ignore = "pending: correlations + fluids port"]
    fn dittus_boelter_explicit_defaults_strictly_identical_to_omitted() {
        // Water, P = 1e5, T = 300, mdot in [0.5, 5, 50]: evaluate_convection_h
        // with ctx.closure_params = defaults is bit-equal to omitted.
        unimplemented!("re-enable when `correlations` lands");
    }

    #[test]
    #[ignore = "pending: correlations + fluids port"]
    fn miropolskii_two_phase_explicit_defaults_strictly_identical_to_omitted() {
        // Nitrogen at 5e5 Pa, quality 0.5 (h = (hf + hg)/2), mdot in
        // [0.02, 0.2, 2]; also h > FALLBACK_H_FLOOR (a real evaluation).
        unimplemented!("re-enable when `correlations` lands");
    }

    #[test]
    #[ignore = "pending: correlations + fluids port"]
    fn closure_constants_reach_the_convection_h_both_models() {
        // h is linear in the Miropolskii leading coefficient (|h1/h0 - 2| <
        // 1e-12 when it is doubled); zeroing yCoefficient strictly raises h.
        unimplemented!("re-enable when `correlations` lands");
    }

    #[test]
    #[ignore = "pending: correlations port + heos adapter (HeatedPipe seam: miropolskii_pipe_h)"]
    fn heated_pipe_miropolskii_branch_honours_the_threaded_closure_params() {
        // HeatedPipe(10, 0.015875, 1.5e-6, 0, 50, 300, "miropolskii", closure):
        // defaults == omitted bit-equal; doubled leading coefficient doubles the
        // branch heat (|q2/q0 - 2| < 1e-12).
        unimplemented!("re-enable when `components` lands");
    }
}

// ---------------------------------------------------------------------------
// End-to-end: transient bit-identity of defaults, cp-scale plumbing
// ---------------------------------------------------------------------------

mod end_to_end_plumbing_real_fluid_transient {
    // minimalNetwork(): small two-phase chilldown network (N=2, 6 m, Nitrogen,
    // endTime 20 s, dt 10 s fixed), converging in ~1 s.

    #[test]
    #[ignore = "pending: transient port"]
    fn unspecified_closure_params_equal_explicit_defaults_bit_identical_trajectories() {
        unimplemented!("re-enable when `transient` lands");
    }

    #[test]
    #[ignore = "pending: transient port"]
    fn solid_cp_scale_on_constant_cp_equals_hand_scaled_cp_and_differs_from_default() {
        unimplemented!("re-enable when `transient` lands");
    }

    #[test]
    #[ignore = "pending: transient + solid_properties port"]
    fn solid_cp_scale_on_a_material_cp_curve_equals_explicit_scaled_table() {
        unimplemented!("re-enable when `transient` lands");
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn build_solver_context_carries_resolved_params_into_the_correlation_context() {
        unimplemented!("re-enable when `solver` lands");
    }
}
