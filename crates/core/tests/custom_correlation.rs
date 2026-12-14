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
//! the fast tier; the solver cases run `solve_steady` / `solve_transient`.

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
use openflume_core::validate::validate_network;
use serde_json::{Value, json};
use support::corr::{ctx_ab, state, with_solid};
use support::solve::{cfg, steady, transient};

/* ------------------------------------------------------------------ */
/* Shared fixtures                                                     */
/* ------------------------------------------------------------------ */

/// Series config: ambient 400 K –cond→ solid –conv→ fluid boundary 300 K.
fn series_config(conv_type: Value) -> Value {
    json!({
        "meta": { "name": "custom-series", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
            { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 }
        ],
        "solidNodes": [
            { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": 400 },
            { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 }
        ],
        "conductors": [
            { "id": "cond1", "from": "a1", "to": "s1", "type": { "kind": "conduction", "k": 10, "area": 0.01, "length": 0.1 } },
            { "id": "conv1", "from": "s1", "to": "f1", "type": conv_type }
        ],
        "branches": [{ "id": "dummy", "from": "f1", "to": "f2", "component": { "type": "flowSource", "massFlow": 0 } }]
    })
}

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
    use super::*;

    #[test]
    fn expression_100_reproduces_literal_h_100_heat_transfer_exactly() {
        let custom = cfg(series_config(json!({ "kind": "convection", "area": 0.01,
            "correlation": { "model": "custom", "expression": "100" } })));
        let literal = cfg(series_config(
            json!({ "kind": "convection", "h": 100, "area": 0.01 }),
        ));
        assert!(validate_network(&custom).is_empty());
        let (rc, rl) = (steady(&custom), steady(&literal));
        assert!(rc.converged && rl.converged);
        let (cc, cl) = (
            &rc.conductors.as_ref().unwrap()["conv1"],
            &rl.conductors.as_ref().unwrap()["conv1"],
        );
        // Bit-identical: h is exactly 100 at every refresh.
        assert_eq!(cc.heat_rate, cl.heat_rate);
        assert_eq!(
            rc.solid_nodes.as_ref().unwrap()["s1"].temperature,
            rl.solid_nodes.as_ref().unwrap()["s1"].temperature
        );
        assert_eq!(cc.heat_transfer_coeff, Some(100.0));
        let r_cond = 0.1 / (10.0 * 0.01);
        let r_conv = 1.0 / (100.0 * 0.01);
        assert_close!(cc.heat_rate, (400.0 - 300.0) / (r_cond + r_conv), 9);
    }
}

/* ------------------------------------------------------------------ */
/* 2. Generic geometry scope on an incompressible fluid                */
/* ------------------------------------------------------------------ */

mod generic_scope_on_incompressible_fluid {
    use super::*;

    #[test]
    fn validates_without_real_fluid_and_evaluates_g_d_flow_area_params() {
        let (d, flow_area, mdot) = (0.008, 5.0e-5, 0.25);
        let config = cfg(flow_config(
            json!({ "model": "custom", "expression": "param('base') + params.slope * G * D",
            "diameter": d, "flowArea": flow_area, "params": { "base": 50, "slope": 0.002 } }),
        ));
        assert!(validate_network(&config).is_empty());
        let res = steady(&config);
        assert!(res.converged);
        // G = ½·(|ṁ_b1| + |ṁ_b2|) / flowArea.
        let g = (0.5 * (f64::abs(mdot) + res.branches["b2"].mdot.abs())) / flow_area;
        let h = res.conductors.as_ref().unwrap()["conv1"]
            .heat_transfer_coeff
            .unwrap();
        assert_close!(h, 50.0 + 0.002 * g * d, 9);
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
    use openflume_core::config::decode_network_config;
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    /// `seriesConfig(convType)`: ambient 400 K –cond→ solid –conv→ fluid
    /// boundary, with a dummy flowSource branch.
    fn series_config(conv_type: Value) -> Value {
        json!({
            "meta": { "name": "custom-series", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "f1", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "f2", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "solidNodes": [
                { "id": "a1", "type": "ambient", "x": 0, "y": 0, "temperature": 400 },
                { "id": "s1", "type": "solid", "x": 1, "y": 0, "temperature": 350 },
            ],
            "conductors": [
                { "id": "cond1", "from": "a1", "to": "s1",
                  "type": { "kind": "conduction", "k": 10, "area": 0.01, "length": 0.1 } },
                { "id": "conv1", "from": "s1", "to": "f1", "type": conv_type },
            ],
            "branches": [{ "id": "dummy", "from": "f1", "to": "f2",
                           "component": { "type": "flowSource", "massFlow": 0 } }],
        })
    }

    fn base() -> Value {
        series_config(json!({ "kind": "convection", "area": 0.01,
                              "correlation": { "model": "custom", "expression": "100" } }))
    }

    fn with_correlation(correlation: Value) -> Value {
        let mut cfg = base();
        cfg["conductors"][1]["type"]["correlation"] = correlation;
        cfg
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    fn joined(config: &Value) -> String {
        validate(config).join(" ")
    }

    #[test]
    fn accepts_a_minimal_custom_correlation_expression_only_on_incompressible() {
        assert_eq!(validate(&base()), Vec::<String>::new());
    }

    #[test]
    fn requires_a_non_empty_parseable_expression() {
        // `expression: 42` is a decode error in the typed schema.
        for correlation in [
            json!({ "model": "custom" }),
            json!({ "model": "custom", "expression": "" }),
            json!({ "model": "custom", "expression": "   " }),
            json!({ "model": "custom", "expression": "0.023 *" }),
        ] {
            let errs = validate(&with_correlation(correlation.clone()));
            assert!(!errs.is_empty(), "{correlation}");
            assert!(
                errs.join(" ")
                    .contains("Conductor conv1 custom correlation expression"),
                "{correlation}: {errs:?}"
            );
        }
        assert!(
            decode_network_config(&with_correlation(
                json!({ "model": "custom", "expression": 42 })
            ))
            .is_err()
        );
    }

    #[test]
    fn rejects_non_positive_diameter_flow_area_when_supplied() {
        assert!(
            joined(&with_correlation(
                json!({ "model": "custom", "expression": "100", "diameter": 0 })
            ))
            .contains("Conductor conv1 correlation diameter must be positive")
        );
        assert!(
            joined(&with_correlation(
                json!({ "model": "custom", "expression": "100", "flowArea": -1 })
            ))
            .contains("Conductor conv1 correlation flowArea must be positive")
        );
    }

    #[test]
    fn rejects_non_finite_non_object_params_with_field_specific_errors() {
        // NaN is not JSON: poison the decoded config.
        let mut cfg = decode_network_config(&with_correlation(
            json!({ "model": "custom", "expression": "100", "params": { "a": 1 } }),
        ))
        .unwrap();
        if let Some(conductors) = cfg.conductors.as_mut()
            && let openflume_core::schema::ConductorType::Convection {
                correlation: Some(corr),
                ..
            } = &mut conductors[1].spec
        {
            corr.params.as_mut().unwrap().insert("a".into(), f64::NAN);
        }
        assert!(
            validate_network(&cfg)
                .join(" ")
                .contains("Conductor conv1 custom correlation param \"a\" must be a finite number")
        );
        // The decode boundary rejects non-object params structurally.
        let err = decode_network_config(&with_correlation(
            json!({ "model": "custom", "expression": "100", "params": [1, 2] }),
        ))
        .unwrap_err();
        assert!(
            err.path.starts_with("conductors[1].type.correlation"),
            "{}",
            err.path
        );
    }

    #[test]
    fn keeps_the_named_models_requirements_unchanged() {
        // dittusBoelter still requires realFluid …
        let db = with_correlation(json!({ "model": "dittusBoelter", "diameter": 0.05 }));
        assert!(joined(&db).contains("Conductor conv1 correlation requires realFluid fluid model"));
        // … and a positive diameter (now also when absent).
        let mut db_no_d = series_config(json!({ "kind": "convection", "area": 0.01, "h": 10,
                                                "correlation": { "model": "dittusBoelter" } }));
        db_no_d["fluid"] = json!({ "model": "realFluid", "params": { "fluidName": "Water" } });
        assert!(joined(&db_no_d).contains("Conductor conv1 correlation diameter must be positive"));
        // expression/params are rejected on named models.
        let db_expr = with_correlation(
            json!({ "model": "dittusBoelter", "diameter": 0.05, "expression": "100" }),
        );
        assert!(joined(&db_expr).contains("expression is only supported for the custom model"));
        let db_params = with_correlation(
            json!({ "model": "dittusBoelter", "diameter": 0.05, "params": { "a": 1 } }),
        );
        assert!(joined(&db_params).contains("params are only supported for the custom model"));
    }

    #[test]
    fn still_requires_a_positive_literal_h_floor_when_h_is_supplied() {
        let mut cfg = with_correlation(json!({ "model": "custom", "expression": "100" }));
        cfg["conductors"][1]["type"]["h"] = json!(-3);
        assert!(
            joined(&cfg)
                .contains("Conductor conv1 h (fallback floor) must be positive if provided")
        );
    }

    /// The `validate_network == []` assertions embedded in the solver cases.
    #[test]
    fn the_solver_case_networks_validate() {
        let flow = |correlation: Value, h: Option<f64>| {
            let mut cfg = super::flow_config(correlation);
            if let Some(h) = h {
                cfg["conductors"][0]["type"]["h"] = json!(h);
            }
            cfg
        };
        let g_d = flow(
            json!({ "model": "custom", "expression": "param('base') + params.slope * G * D",
                    "diameter": 0.008, "flowArea": 5e-5, "params": { "base": 50, "slope": 0.002 } }),
            None,
        );
        assert_eq!(validate(&g_d), Vec::<String>::new());
        let bogus = flow(
            json!({ "model": "custom", "expression": "bogusIdentifier * 2" }),
            Some(42.0),
        );
        assert_eq!(validate(&bogus), Vec::<String>::new());
        let failing = series_config(json!({ "kind": "convection", "area": 0.01, "h": 25,
            "correlation": { "model": "custom", "expression": "sqrt(-1)" } }));
        assert_eq!(validate(&failing), Vec::<String>::new());
    }
}

/* ------------------------------------------------------------------ */
/* 4. Runtime safety: failures, non-finite, non-positive               */
/* ------------------------------------------------------------------ */

mod runtime_safety {
    use super::*;

    #[test]
    fn unknown_identifier_in_a_solve_falls_back_to_the_literal_h_without_crashing() {
        // Unknown identifiers parse fine but fail at evaluation → the literal-h
        // fallback applies.
        let mut v = flow_config(json!({ "model": "custom", "expression": "bogusIdentifier * 2" }));
        v["conductors"][0]["type"]["h"] = json!(42);
        let config = cfg(v);
        assert!(validate_network(&config).is_empty());
        let res = steady(&config);
        assert!(res.converged);
        assert_eq!(
            res.conductors.as_ref().unwrap()["conv1"].heat_transfer_coeff,
            Some(42.0)
        );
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
    fn a_solve_with_a_failing_expression_converges_at_the_fallback_h() {
        let config = cfg(series_config(
            json!({ "kind": "convection", "h": 25, "area": 0.01,
            "correlation": { "model": "custom", "expression": "sqrt(-1)" } }),
        ));
        assert!(validate_network(&config).is_empty());
        let res = steady(&config);
        assert!(res.converged);
        let c = &res.conductors.as_ref().unwrap()["conv1"];
        assert_eq!(c.heat_transfer_coeff, Some(25.0));
        let r_cond = 0.1 / (10.0 * 0.01);
        let r_conv = 1.0 / (25.0 * 0.01);
        assert_close!(c.heat_rate, (400.0 - 300.0) / (r_cond + r_conv), 9);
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
    fn build_solver_context_compiles_each_custom_expression_exactly_once_and_reuses_it() {
        use openflume_core::solver::{
            build_solver_context, compute_conductor_h_map, create_initial_state,
        };
        let config = cfg(flow_config(
            json!({ "model": "custom", "expression": "100 + G * 0" }),
        ));
        let ctx = build_solver_context(&config).unwrap();
        let cache = ctx.corr.custom_expressions.as_ref().unwrap();
        assert_eq!(cache.len(), 1);
        let compiled = cache.get("conv1").unwrap();
        let state = create_initial_state(&ctx, &config).unwrap();
        compute_conductor_h_map(&ctx, &state, None, None, None).unwrap();
        compute_conductor_h_map(&ctx, &state, None, None, None).unwrap();
        // Same compiled object across refreshes — no recompilation in the loop.
        assert!(Arc::ptr_eq(&cache.get("conv1").unwrap(), &compiled));
    }

    #[test]
    fn build_solver_context_parses_a_source_shared_by_several_conductors_once() {
        let mut v = flow_config(json!({ "model": "custom", "expression": "100 + G * 0" }));
        let mut twin = v["conductors"][0].clone();
        twin["id"] = json!("conv1b");
        v["conductors"].as_array_mut().unwrap().push(twin);
        let ctx = openflume_core::solver::build_solver_context(&cfg(v)).unwrap();
        let cache = ctx.corr.custom_expressions.as_ref().unwrap();
        assert_eq!(cache.len(), 2);
        // One immutable compiled form shared by reference.
        assert!(Arc::ptr_eq(
            &cache.get("conv1b").unwrap(),
            &cache.get("conv1").unwrap()
        ));
    }

    #[test]
    fn transient_recorded_h_tracks_the_step_time_t_reporting_path_is_unrelaxed() {
        let config = cfg(json!({
            "settings": { "mode": "transient", "dt": 0.1, "endTime": 0.3, "tolerance": 1e-8, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "in", "type": "boundary", "pressure": 2e5, "temperature": 350 },
                { "id": "mid", "type": "internal", "pressure": 2e5, "temperature": 350, "volume": 1e-3 },
                { "id": "out", "type": "boundary", "pressure": 1e5, "temperature": 350 }
            ],
            "branches": [
                { "id": "b1", "from": "in", "to": "mid", "component": { "type": "flowSource", "massFlow": 0.1 } },
                { "id": "b2", "from": "mid", "to": "out", "component": { "type": "pipe", "length": 1, "diameter": 0.03, "roughness": 1e-5 } }
            ],
            "solidNodes": [{ "id": "wall", "type": "solid", "temperature": 400, "mass": 0.5, "cp": 500 }],
            "conductors": [{ "id": "conv1", "from": "mid", "to": "wall",
                "type": { "kind": "convection", "area": 0.01, "correlation": { "model": "custom", "expression": "100 + t" } } }]
        }));
        assert!(validate_network(&config).is_empty());
        let res = transient(&config);
        assert!(res.converged);
        let h = res.conductors.as_ref().unwrap()["conv1"]
            .heat_transfer_coeff
            .as_ref()
            .unwrap();
        assert_eq!(h.len(), res.times.len());
        for (hi, t) in h.iter().zip(&res.times) {
            assert_close!(*hi, 100.0 + t, 9);
        }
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
