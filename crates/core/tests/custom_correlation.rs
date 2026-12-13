//! Port of `src/core/__tests__/customCorrelation.test.ts`.
//!
//! Custom convection heat-transfer correlation (`correlation.model: 'custom'`).
//!
//! A convection conductor may carry a user h expression in the SAFE expression
//! language (`usercode::expression`).  The expression is compiled ONCE per
//! solver context (`build_solver_context`) and evaluated by
//! `evaluate_convection_h` on the standard correlation cadence — h-map refresh
//! at attempt start + each outer iteration, frozen inside the inner Newton,
//! floor-clamped/under-relaxed and reported identically to the named models.
//!
//! Scope (SI): t, Tf, Tw, P, G, D, area, flowArea; rho, mu, k, cp, Pr, Re,
//! quality when the fluid model/state carries them (legacy models have no k);
//! param('name') / params.name; the expression builtins.
//!
//! CoolProp-free (incompressible / hand-built contexts only), so it runs in
//! the fast tier.  The cases that need the solver (`solve_steady`,
//! `solve_transient`, `build_solver_context`) or `validate_network` are
//! `#[ignore]`d stubs naming the TS case (listed in PORTING.md).

mod support;

use std::sync::Arc;

use openflume_core::components::SharedFluid;
use openflume_core::config::decode_network_config;
use openflume_core::correlations::{
    CUSTOM_H_SCOPE_IDENTIFIERS, ConvectionCorrelation, CorrelationConductor, CorrelationCtx,
    CorrelationState, CustomExpressionCache, FALLBACK_H_FLOOR, H_RELAX, evaluate_convection_h,
};
use openflume_core::diagnostics::{get_solver_diagnostics, reset_solver_diagnostics};
use openflume_core::fluids::IncompressibleLiquid;
use openflume_core::perf::{get_perf_snapshot, set_perf_enabled};
use openflume_core::text::{parse_text, serialize_text};
use openflume_core::usercode::expression::compile_expression;
use serde_json::{Value, json};
use support::corr::{ctx_ab, state, with_solid};

/* ------------------------------------------------------------------ */
/* Shared fixtures                                                     */
/* ------------------------------------------------------------------ */

/// Flow config: boundary → flowSource → internal → pipe → boundary.
fn flow_config(correlation: Value) -> Value {
    json!({
        "meta": { "name": "custom-flow", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "in", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 350 },
            { "id": "mid", "type": "internal", "x": 1, "y": 0, "pressure": 2e5, "temperature": 350 },
            { "id": "out", "type": "boundary", "x": 2, "y": 0, "pressure": 1e5, "temperature": 350 }
        ],
        "branches": [
            { "id": "b1", "from": "in", "to": "mid", "component": { "type": "flowSource", "massFlow": 0.25 } },
            { "id": "b2", "from": "mid", "to": "out", "component": { "type": "pipe", "length": 2, "diameter": 0.03, "roughness": 1e-5 } }
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 1, "y": 1, "temperature": 400, "heatInput": 5000 }
        ],
        "conductors": [
            { "id": "conv1", "from": "mid", "to": "wall",
              "type": { "kind": "convection", "area": 0.01, "correlation": correlation } }
        ]
    })
}

fn water() -> SharedFluid {
    Arc::new(IncompressibleLiquid::water())
}

/// Hand-built minimal correlation context (incompressible water).
fn hand_ctx() -> CorrelationCtx {
    ctx_ab(water(), false)
}

fn hand_state(mdot: f64) -> CorrelationState {
    with_solid(state("A", 2e5, 350.0, None, &[mdot]), "WALL", 400.0)
}

fn custom_cond(correlation: ConvectionCorrelation, h: Option<f64>) -> CorrelationConductor {
    let c = CorrelationConductor::new("conv0", "A", "WALL", 0.02).with_correlation(correlation);
    match h {
        Some(h) => c.with_h(h),
        None => c,
    }
}

fn expr(source: &str) -> ConvectionCorrelation {
    ConvectionCorrelation::custom(source)
}

fn eval(c: &CorrelationConductor, ctx: &CorrelationCtx, s: &CorrelationState) -> f64 {
    evaluate_convection_h(c, ctx, s, None, None).unwrap()
}

/* ------------------------------------------------------------------ */
/* 1. Literal-h equivalence                                            */
/* ------------------------------------------------------------------ */

mod literal_equivalence {
    #[test]
    #[ignore = "pending: solver port"]
    fn expression_100_reproduces_literal_h_100_heat_transfer_exactly() {
        // TS: series config ambient 400 K –cond→ solid –conv→ fluid boundary
        // 300 K; custom {expression:'100'} vs literal h = 100: bit-identical
        // heatRate and solid temperature, heatTransferCoeff exactly 100, and
        // heatRate ≈ (400−300)/(Rcond + Rconv) to 9 digits.
        unimplemented!("re-enable when `solver` lands");
    }
}

/* ------------------------------------------------------------------ */
/* 2. Generic geometry scope on an incompressible fluid                */
/* ------------------------------------------------------------------ */

mod generic_scope_on_incompressible_fluid {
    use super::*;

    #[test]
    #[ignore = "pending: validate + solver port"]
    fn validates_without_real_fluid_and_evaluates_g_d_flow_area_params() {
        // TS: flowConfig custom "param('base') + params.slope * G * D",
        // D = 0.008, flowArea = 5e-5, params {base: 50, slope: 0.002}:
        // validate_network == [], steady solve converges, reported h ==
        // 50 + 0.002·G·D to 9 digits with G = ½(|ṁ_b1|+|ṁ_b2|)/flowArea.
        let _ = flow_config(json!({}));
        unimplemented!("re-enable when `validate` and `solver` land");
    }

    #[test]
    fn exposes_tf_tw_p_t_area_flow_area_and_the_expression_builtins() {
        let c = custom_cond(
            ConvectionCorrelation {
                flow_area: Some(2e-4),
                ..expr(
                    "0 * Tf + 0 * Tw + 0 * P + 0 * t + 0 * area + 0 * flowArea + min(9, 12) + sqrt(16) + 0 * pi",
                )
            },
            None,
        );
        // 9 + 4 = 13; zero-weighted scope reads still must RESOLVE.
        assert_eq!(eval(&c, &hand_ctx(), &hand_state(5.0)), 13.0);
    }

    #[test]
    fn tw_comes_from_the_solid_endpoint_and_tf_p_from_the_fluid_node_state() {
        let c = custom_cond(expr("0.1 * (Tw - Tf) + 1e-4 * P"), None);
        // 0.1 * (400 − 350) + 1e-4 * 2e5 = 5 + 20 = 25
        let h = eval(&c, &hand_ctx(), &hand_state(5.0));
        assert!((h - 25.0).abs() < 1e-12, "{h}");
    }

    #[test]
    fn rho_mu_cp_available_on_incompressible_k_pr_quality_absent_and_fail_over_safely() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        let rho_cond = custom_cond(expr("0 * rho + 0 * mu + 0 * cp + 7"), None);
        assert_eq!(eval(&rho_cond, &ctx, &s), 7.0);

        // k is not carried by legacy models (same limitation as dittusBoelter):
        // the expression FAILS to evaluate and falls back — never crashes.
        reset_solver_diagnostics();
        for source in ["k * 1000", "Pr", "quality"] {
            let c = custom_cond(expr(source), None);
            assert_eq!(eval(&c, &ctx, &s), FALLBACK_H_FLOOR, "{source}");
        }
        // A failure returns the floor VALUE directly — not via the floor clamp.
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 0);
    }

    #[test]
    fn re_uses_g_d_over_mu_when_g_d_and_mu_are_available() {
        let ctx = hand_ctx();
        let s = hand_state(5.0); // G = 0.5·5 / 2e-4 = 12500
        let geom = |source: &str| ConvectionCorrelation {
            diameter: Some(0.01),
            flow_area: Some(2e-4),
            ..expr(source)
        };
        assert_eq!(
            eval(&custom_cond(geom("Re * 0 + 0 * G + 11"), None), &ctx, &s),
            11.0
        );
        // G = 12500, D = 0.01, mu = 1e-3 → Re = 125000
        let h = eval(&custom_cond(geom("Re * 1e-4"), None), &ctx, &s);
        assert!((h - 12.5).abs() < 1e-12, "{h}");
    }

    #[test]
    fn the_documented_scope_identifier_list_is_exact() {
        assert_eq!(
            CUSTOM_H_SCOPE_IDENTIFIERS,
            [
                "t", "Tf", "Tw", "P", "G", "D", "area", "flowArea", "rho", "mu", "k", "cp", "Pr",
                "Re", "quality", "param", "params"
            ]
        );
    }

    #[test]
    fn geometry_is_derived_by_circle_equivalence() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        // flowArea only → D = sqrt(4A/π); diameter only → flowArea = πD²/4
        let from_area = custom_cond(
            ConvectionCorrelation {
                flow_area: Some(2e-4),
                ..expr("D * 1e6")
            },
            None,
        );
        let d = (4.0 * 2e-4 / std::f64::consts::PI).sqrt();
        assert!((eval(&from_area, &ctx, &s) - d * 1e6).abs() < 1e-9);
        let from_d = custom_cond(
            ConvectionCorrelation {
                diameter: Some(0.01),
                ..expr("flowArea * 1e9")
            },
            None,
        );
        let a = std::f64::consts::FRAC_PI_4 * 0.01 * 0.01;
        assert!((eval(&from_d, &ctx, &s) - a * 1e9).abs() < 1e-9);
        // neither → G / D / flowArea are absent and fail over to the floor
        let none = custom_cond(expr("G"), None);
        assert_eq!(eval(&none, &ctx, &s), FALLBACK_H_FLOOR);
    }
}

/* ------------------------------------------------------------------ */
/* 3. Validation                                                       */
/* ------------------------------------------------------------------ */

mod validation {
    macro_rules! pending_validate {
        ($($name:ident: $what:literal,)+) => {$(
            #[test]
            #[ignore = "pending: validate port"]
            fn $name() {
                unimplemented!("{}", concat!("TS: ", $what, " — re-enable when `validate` lands"));
            }
        )+};
    }

    pending_validate! {
        accepts_a_minimal_custom_correlation_expression_only_on_incompressible:
            "validate_network(base) == []",
        requires_a_non_empty_parseable_expression:
            "missing / '' / '   ' / '0.023 *' / 42 ⇒ /Conductor conv1 custom correlation expression/",
        rejects_non_positive_diameter_flow_area_when_supplied:
            "diameter 0 / flowArea −1 ⇒ 'Conductor conv1 correlation diameter|flowArea must be positive'",
        rejects_non_finite_non_object_params_with_field_specific_errors:
            "params {a: NaN} / [1, 2] ⇒ field-specific errors; decode rejects non-object params at conductors[1].type.correlation.params",
        keeps_the_named_models_requirements_unchanged:
            "dittusBoelter requires realFluid + positive diameter; expression/params rejected on named models",
        still_requires_a_positive_literal_h_floor_when_h_is_supplied:
            "h = −3 ⇒ 'Conductor conv1 h (fallback floor) must be positive if provided'",
    }
}

/* ------------------------------------------------------------------ */
/* 4. Runtime safety: failures, non-finite, non-positive               */
/* ------------------------------------------------------------------ */

mod runtime_safety {
    use super::*;

    #[test]
    #[ignore = "pending: validate + solver port"]
    fn unknown_identifier_in_a_solve_falls_back_to_the_literal_h_without_crashing() {
        // TS: flowConfig custom "bogusIdentifier * 2" with literal h = 42:
        // validate == [], steady solve converges, conv1 heatTransferCoeff == 42.
        unimplemented!("re-enable when `validate` and `solver` land");
    }

    #[test]
    fn unknown_param_name_and_non_string_param_argument_fall_back() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        let params = || Some([("a".to_string(), 1.0)].into());
        for source in ["param('nope')", "param(3)"] {
            let c = custom_cond(
                ConvectionCorrelation {
                    params: params(),
                    ..expr(source)
                },
                None,
            );
            assert_eq!(eval(&c, &ctx, &s), FALLBACK_H_FLOOR, "{source}");
        }
        // a known param resolves, via both access forms
        let c = custom_cond(
            ConvectionCorrelation {
                params: Some([("a".to_string(), 10.0)].into()),
                ..expr("param('a') + params.a")
            },
            None,
        );
        assert_eq!(eval(&c, &ctx, &s), 20.0);
    }

    #[test]
    fn non_finite_results_fall_back_negative_zero_hit_the_floor_clamp_and_counter() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        reset_solver_diagnostics();

        for source in ["1/0", "log(0)", "sqrt(-1)"] {
            let c = custom_cond(expr(source), None);
            assert_eq!(eval(&c, &ctx, &s), FALLBACK_H_FLOOR, "{source}");
        }
        // Failovers substitute the floor value directly — no clamp counted.
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 0);

        // Finite but non-positive / below-floor: the SHARED floor clamp binds
        // and is counted — identical to a named correlation returning a low h.
        assert_eq!(
            eval(&custom_cond(expr("-50"), None), &ctx, &s),
            FALLBACK_H_FLOOR
        );
        assert_eq!(
            eval(&custom_cond(expr("0"), None), &ctx, &s),
            FALLBACK_H_FLOOR
        );
        // literal-h floor wins
        assert_eq!(eval(&custom_cond(expr("1"), Some(100.0)), &ctx, &s), 100.0);
        assert_eq!(get_solver_diagnostics().h_floor_clamp_count, 3);
        reset_solver_diagnostics();
    }

    #[test]
    fn empty_missing_or_unparseable_expressions_fall_back_to_the_literal_h() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        for e in [None, Some(""), Some("   "), Some("0.023 *")] {
            let corr = ConvectionCorrelation {
                expression: e.map(str::to_string),
                ..ConvectionCorrelation::new(openflume_core::schema::CorrelationModel::Custom)
            };
            assert_eq!(
                eval(&custom_cond(corr.clone(), Some(42.0)), &ctx, &s),
                42.0,
                "{e:?}"
            );
            assert_eq!(
                eval(&custom_cond(corr, None), &ctx, &s),
                FALLBACK_H_FLOOR,
                "{e:?}"
            );
        }
    }

    #[test]
    #[ignore = "pending: validate + solver port"]
    fn a_solve_with_a_failing_expression_converges_at_the_fallback_h() {
        // TS: series config, literal h = 25 + custom "sqrt(-1)": validate == [],
        // steady converges, heatTransferCoeff == 25, heatRate ≈
        // (400−300)/(Rcond + 1/(25·0.01)) to 9 digits.
        unimplemented!("re-enable when `validate` and `solver` land");
    }
}

/* ------------------------------------------------------------------ */
/* 5. Cadence / under-relaxation / compile-cache                       */
/* ------------------------------------------------------------------ */

mod cadence_under_relaxation_compilation {
    use super::*;

    #[test]
    fn under_relaxes_with_h_relax_exactly_like_the_named_models() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        let c = custom_cond(expr("100"), None);
        assert_eq!(eval(&c, &ctx, &s), 100.0); // no prevH
        assert_eq!(
            evaluate_convection_h(&c, &ctx, &s, Some(50.0), None).unwrap(),
            50.0 + H_RELAX * (100.0 - 50.0)
        );
        // Non-finite prevH is ignored (same guard as the named path).
        assert_eq!(
            evaluate_convection_h(&c, &ctx, &s, Some(f64::NAN), None).unwrap(),
            100.0
        );
    }

    #[test]
    fn exposes_t_default_0_threaded_from_the_h_map_refresh() {
        let ctx = hand_ctx();
        let s = hand_state(5.0);
        let c = custom_cond(expr("100 + t"), None);
        assert_eq!(eval(&c, &ctx, &s), 100.0);
        assert_eq!(
            evaluate_convection_h(&c, &ctx, &s, None, Some(2.5)).unwrap(),
            102.5
        );
    }

    #[test]
    fn a_hand_built_ctx_memoizes_the_compiled_expression_into_the_cache_once() {
        // The cache is shared by reference (Arc) with the solver context; the
        // custom branch compiles on first use and never re-parses afterwards.
        let cache = Arc::new(CustomExpressionCache::new());
        let mut ctx = hand_ctx();
        ctx.custom_expressions = Some(cache.clone());
        let s = hand_state(5.0);
        let c = custom_cond(expr("100 + G * 0"), None);
        let c = CorrelationConductor {
            correlation: Some(ConvectionCorrelation {
                flow_area: Some(2e-4),
                ..c.correlation.clone().unwrap()
            }),
            ..c
        };
        assert!(cache.is_empty());
        eval(&c, &ctx, &s);
        assert_eq!(cache.len(), 1);
        let first = cache.get("conv0").expect("memoized");
        eval(&c, &ctx, &s);
        eval(&c, &ctx, &s);
        assert!(Arc::ptr_eq(&first, &cache.get("conv0").unwrap()));
    }

    #[test]
    fn a_precompiled_expression_in_the_cache_wins_over_the_config_source() {
        let cache = Arc::new(CustomExpressionCache::new());
        cache.insert("conv0", Arc::new(compile_expression("77").unwrap()));
        let mut ctx = hand_ctx();
        ctx.custom_expressions = Some(cache);
        let c = custom_cond(expr("100"), None);
        assert_eq!(eval(&c, &ctx, &hand_state(5.0)), 77.0);
    }

    #[test]
    fn perf_profiler_counts_custom_h_evaluations_when_enabled() {
        set_perf_enabled(true);
        let c = custom_cond(expr("100"), None);
        for _ in 0..3 {
            eval(&c, &hand_ctx(), &hand_state(5.0));
        }
        assert_eq!(get_perf_snapshot().custom_h_evals, 3);
        set_perf_enabled(false);
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn build_solver_context_compiles_each_custom_expression_exactly_once_and_reuses_it() {
        // TS: flowConfig custom "100 + G * 0": ctx.customExpressions.size == 1,
        // the same compiled object across two compute_conductor_h_map refreshes.
        unimplemented!("re-enable when `solver` lands");
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn build_solver_context_parses_a_source_shared_by_several_conductors_once() {
        // TS: two conductors with the same source ⇒ size 2, SAME compiled
        // object (a ~1 MB generated correlation repeated per segment is parsed
        // once).  Use `Arc::ptr_eq` on the cache entries.
        unimplemented!("re-enable when `solver` lands");
    }

    #[test]
    #[ignore = "pending: transient port"]
    fn transient_recorded_h_tracks_the_step_time_t_reporting_path_is_unrelaxed() {
        // TS: transient incompressible network, custom "100 + t": recorded
        // heatTransferCoeff[i] ≈ 100 + times[i] to 9 digits.
        unimplemented!("re-enable when `transient` lands");
    }
}

/* ------------------------------------------------------------------ */
/* 6. Text projection round-trip                                       */
/* ------------------------------------------------------------------ */

mod text_projection {
    use super::*;

    #[test]
    fn round_trips_expression_params_losslessly() {
        let config = decode_network_config(&flow_config(json!({
            "model": "custom",
            "expression": "0.023 * (G * D / mu)^0.8 * (cp * mu / k)^0.4 * k / D * param('multiplier')",
            "diameter": 0.008,
            "flowArea": 5.0e-5,
            "params": { "multiplier": 1 }
        })))
        .unwrap();
        let text = serialize_text(&config);
        let result = parse_text(&text);
        assert!(result.errors.is_empty(), "{:#?}", result.errors);
        assert_eq!(result.config.as_ref(), Some(&config));
        // And the serialized line is stable (re-serializing the parse is identical).
        assert_eq!(serialize_text(result.config.as_ref().unwrap()), text);
    }
}
