//! Port of `declarativeComponents.test.ts` (component-level parts) and the
//! factory-level cases of `usercodeIntegration.test.ts`
//! ("buildSolverContext declarative components"), user components rewritten
//! for Rhai.

use std::sync::Arc;

use indexmap::IndexMap;
use openflume_core::closure_params::DEFAULT_CLOSURE_PARAMS;
use openflume_core::components::factory::{FactoryError, build_branch_components};
use openflume_core::components::{
    BranchComponent, CustomResistance, DpTable, DropContext, FlowResistance, UserDefinedComponent,
};
use openflume_core::config::decode_network_config;
use openflume_core::dual::{Dual, variable};
use openflume_core::fluids::{FluidModel, IncompressibleLiquid};
use openflume_core::schema::{Extrapolate, ResistanceK, ResolvedNetworkConfig};
use openflume_core::usercode::sandbox::{UserCodePhase, compile_user_component};
use serde_json::json;

const NO_CTX: DropContext<'static> = DropContext {
    t: None,
    temperature: None,
    fluid: None,
    p_from: None,
    p_to: None,
};

fn dp(c: &dyn BranchComponent, mdot: f64, rho: f64, mu: f64) -> f64 {
    c.pressure_drop(mdot, rho, mu, &NO_CTX).unwrap()
}

fn close(a: f64, b: f64, digits: i32) {
    assert!(
        (a - b).abs() < 10f64.powi(-digits) / 2.0,
        "{a} vs {b} (digits {digits})"
    );
}

mod dp_table {
    use super::*;

    const POINTS: [[f64; 2]; 3] = [[0.0, 0.0], [1.0, 1000.0], [2.0, 5000.0]];

    #[test]
    fn interpolates_piecewise_linearly_inside_the_range() {
        let t = DpTable::new(&POINTS, Extrapolate::Clamp);
        assert_eq!(dp(&t, 0.5, 1000.0, 1e-3), 500.0);
        assert_eq!(dp(&t, 1.5, 1000.0, 1e-3), 3000.0);
        assert_eq!(dp(&t, 2.0, 1000.0, 1e-3), 5000.0);
    }

    #[test]
    fn clamps_by_default_and_linearly_extrapolates_when_configured() {
        let clamped = DpTable::new(&POINTS, Extrapolate::Clamp);
        assert_eq!(dp(&clamped, 10.0, 1000.0, 1e-3), 5000.0);
        let linear = DpTable::new(&POINTS, Extrapolate::Linear);
        // End segment slope = (5000-1000)/(2-1) = 4000 Pa per kg/s
        assert_eq!(dp(&linear, 3.0, 1000.0, 1e-3), 9000.0);
    }

    #[test]
    fn extends_oddly_to_reverse_flow_when_all_points_are_nonnegative() {
        let t = DpTable::new(&POINTS, Extrapolate::Clamp);
        assert_eq!(dp(&t, -1.0, 1000.0, 1e-3), -1000.0);
        assert_eq!(dp(&t, -1.5, 1000.0, 1e-3), -3000.0);
        assert_eq!(dp(&t, -0.7, 1000.0, 1e-3), -dp(&t, 0.7, 1000.0, 1e-3));
    }

    #[test]
    fn anchors_through_the_origin_when_the_first_point_is_above_mdot_0() {
        let t = DpTable::new(&[[1.0, 2000.0], [2.0, 5000.0]], Extrapolate::Clamp);
        // Segment from implicit (0,0) to (1,2000)
        assert_eq!(dp(&t, 0.5, 1000.0, 1e-3), 1000.0);
        assert_eq!(dp(&t, -0.5, 1000.0, 1e-3), -1000.0);
        assert_eq!(dp(&t, 0.0, 1000.0, 1e-3), 0.0);
    }

    #[test]
    fn uses_tables_with_negative_points_as_is_no_mirroring() {
        let t = DpTable::new(
            &[[-2.0, -4000.0], [0.0, 0.0], [2.0, 4000.0]],
            Extrapolate::Clamp,
        );
        assert_eq!(dp(&t, -1.0, 1000.0, 1e-3), -2000.0);
        assert_eq!(dp(&t, -5.0, 1000.0, 1e-3), -4000.0); // clamped, not mirrored
    }

    #[test]
    fn is_scalar_only() {
        let t = DpTable::new(&POINTS, Extrapolate::Clamp);
        assert!(!t.supports_dual());
        assert!(
            t.pressure_drop_dual(variable(0.5), Dual::from(1000.0), Dual::from(1e-3), &NO_CTX)
                .is_err()
        );
    }
}

mod custom_resistance {
    use super::*;

    fn table() -> CustomResistance {
        CustomResistance::new(
            ResistanceK::Table {
                k_table: vec![[1e4, 100.0], [1e5, 10.0]],
            },
            0.01,
            Some(0.1),
        )
    }

    #[test]
    fn matches_flow_resistance_for_constant_k() {
        let c = CustomResistance::new(ResistanceK::Constant(8.0), 0.01, None);
        let rho = 1000.0;
        close(
            dp(&c, 0.5, rho, 1e-3),
            (8.0 * 0.5 * 0.5) / (2.0 * rho * 0.01 * 0.01),
            6,
        );
        close(
            dp(&c, -0.5, rho, 1e-3),
            -(8.0 * 0.5 * 0.5) / (2.0 * rho * 0.01 * 0.01),
            6,
        );
        let fr = FlowResistance::new(8.0, 0.01);
        assert_eq!(dp(&c, 0.5, rho, 1e-3), dp(&fr, 0.5, rho, 1e-3));
    }

    #[test]
    fn interpolates_the_k_re_table_and_clamps_outside_the_range() {
        // A = 0.01 m^2, D = 0.1 m, rho = 1000, mu = 1e-3
        // Re = rho*|v|*D/mu = 1000 * (|mdot|/10) * 0.1 / 1e-3 = 1e4 * |mdot|
        let c = table();
        // frac = (5e4 - 1e4)/9e4 = 4/9 → K = 100 - 90·(4/9) = 60
        close(c.k_at_re(5e4), 60.0, 6);
        assert_eq!(c.k_at_re(1.0), 100.0); // clamp low
        assert_eq!(c.k_at_re(1e9), 10.0); // clamp high
        // mdot = 5 → Re = 5e4 → K = 60
        close(
            dp(&c, 5.0, 1000.0, 1e-3),
            (60.0 * 5.0 * 5.0) / (2.0 * 1000.0 * 0.01 * 0.01),
            6,
        );
    }

    #[test]
    fn zero_viscosity_takes_the_fully_turbulent_endpoint_k() {
        let c = table();
        assert_eq!(
            dp(&c, 5.0, 1000.0, 0.0),
            (10.0 * 5.0 * 5.0) / (2.0 * 1000.0 * 0.01 * 0.01)
        );
    }

    fn dual_dp(c: &CustomResistance, mdot: f64) -> Dual {
        c.pressure_drop_dual(
            variable(mdot),
            Dual::from(1000.0),
            Dual::from(1e-3),
            &NO_CTX,
        )
        .unwrap()
    }

    #[test]
    fn dual_derivative_matches_finite_difference_constant_k() {
        let c = CustomResistance::new(ResistanceK::Constant(8.0), 0.01, None);
        let mdot = 0.7;
        let d = dual_dp(&c, mdot);
        let eps = 1e-7;
        let fd =
            (dp(&c, mdot + eps, 1000.0, 1e-3) - dp(&c, mdot - eps, 1000.0, 1e-3)) / (2.0 * eps);
        close(d.v, dp(&c, mdot, 1000.0, 1e-3), 10);
        close(d.d, fd, 4);
    }

    #[test]
    fn dual_derivative_matches_finite_difference_through_the_k_re_table() {
        let c = table();
        let mdot = 5.0; // Re = 5e4, inside the table
        let d = dual_dp(&c, mdot);
        let eps = 1e-6;
        let fd =
            (dp(&c, mdot + eps, 1000.0, 1e-3) - dp(&c, mdot - eps, 1000.0, 1e-3)) / (2.0 * eps);
        close(d.v, dp(&c, mdot, 1000.0, 1e-3), 8);
        close(d.d, fd, 3);
        // Clamped region: K constant → dual slope from mdot|mdot| only
        let d_low = dual_dp(&c, 0.5);
        close(
            d_low.d,
            (2.0 * 100.0 * 0.5) / (2.0 * 1000.0 * 0.01 * 0.01),
            8,
        );
    }
}

mod user_defined_component {
    use super::*;

    const K_RES: &str = r#"
        const metadata = #{ name: "kRes", params: [#{ name: "K", "default": 4 }] };
        fn pressure_drop(args) {
            args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
        }
        fn heat(args) { args.params.K * args.mdot * 10.0 }
    "#;

    fn make(params: Option<&IndexMap<String, f64>>, area: Option<f64>) -> UserDefinedComponent {
        UserDefinedComponent::new(
            compile_user_component(K_RES, "lib/kRes").unwrap(),
            params,
            area,
            None,
        )
    }

    #[test]
    fn fits_the_branch_component_signature_and_merges_param_defaults() {
        let c = make(None, Some(0.02));
        let rho = 1000.0;
        close(
            dp(&c, 0.4, rho, 1e-3),
            (4.0 * 0.4 * 0.4) / (2.0 * rho * 0.02 * 0.02),
            6,
        );
        assert!(c.has_branch_heat());
        assert_eq!(
            c.branch_heat(2.0, 300.0, 4180.0, None, None, None).unwrap(),
            4.0 * 2.0 * 10.0
        );
        assert_eq!(c.area(), Some(0.02));
        assert_eq!(c.elevation_change(), 0.0);
        assert!(!c.supports_dual());
        assert_eq!(c.type_name(), "userComponent");
    }

    #[test]
    fn per_instance_params_override_defaults() {
        let over = IndexMap::from([("K".to_string(), 10.0)]);
        let c = make(Some(&over), Some(0.02));
        assert_eq!(c.params["K"], 10.0);
        close(
            dp(&c, 0.4, 1000.0, 1e-3),
            (10.0 * 0.16) / (2.0 * 1000.0 * 0.0004),
            6,
        );
    }

    #[test]
    fn supplies_a_branch_scoped_fluid_accessor_to_pressure_and_heat_callbacks() {
        let def = compile_user_component(
            r#"
            const metadata = #{ name: "fluid-aware" };
            fn pressure_drop(args) { args.fluid.density(2.0e5, 300.0) - args.rho }
            fn heat(args) { args.fluid.cp(2.0e5, 300) }
            "#,
            "lib/fluid",
        )
        .unwrap();
        let fluid: Arc<dyn FluidModel> = Arc::new(IncompressibleLiquid::water());
        let c = UserDefinedComponent::new(def, None, None, None);
        let rho = fluid.density(2e5, 300.0).unwrap();
        let ctx = DropContext {
            t: Some(0.0),
            temperature: Some(300.0),
            fluid: Some(&fluid),
            ..DropContext::default()
        };
        assert_eq!(
            c.pressure_drop(1.0, rho, fluid.viscosity(2e5, 300.0).unwrap(), &ctx)
                .unwrap(),
            0.0
        );
        let cp = fluid.cp(2e5, 300.0).unwrap();
        assert_eq!(
            c.branch_heat(1.0, 300.0, cp, Some(&fluid), Some(2e5), None)
                .unwrap(),
            cp
        );
    }

    #[test]
    fn fluid_failures_surface_as_evaluate_errors() {
        let def = compile_user_component(
            "const metadata = #{ name: \"sat\" };\nfn pressure_drop(args) { args.fluid.saturationTemperature(1.0e5) }",
            "lib/sat",
        )
        .unwrap();
        let fluid: Arc<dyn FluidModel> = Arc::new(IncompressibleLiquid::water());
        let c = UserDefinedComponent::new(def, None, None, None);
        let ctx = DropContext {
            fluid: Some(&fluid),
            ..DropContext::default()
        };
        let e = c
            .pressure_drop(1.0, 1000.0, 1e-3, &ctx)
            .unwrap_err()
            .to_string();
        assert!(e.contains("saturation curve"), "{e}");
    }

    #[test]
    fn throws_a_helpful_user_code_error_on_non_finite_output() {
        let bad = compile_user_component(
            "const metadata = #{ name: \"bad\" };\nfn pressure_drop(args) { args.mdot / 0.0 }",
            "lib/bad",
        )
        .unwrap();
        let c = UserDefinedComponent::new(bad, None, None, Some("branch/b1".to_string()));
        let e = c.pressure_drop(1.0, 1000.0, 1e-3, &NO_CTX).unwrap_err();
        let msg = e.to_string();
        assert!(msg.starts_with("[branch/b1] evaluate: "), "{msg}");
        assert!(msg.contains("non-finite"), "{msg}");
    }

    #[test]
    fn wraps_user_exceptions_and_reports_the_heat_phase() {
        let thrower = compile_user_component(
            r#"
            const metadata = #{ name: "t" };
            fn pressure_drop(args) { throw "nope"; }
            fn heat(args) { 0.0 / 0.0 }
            "#,
            "lib/t",
        )
        .unwrap();
        let c = UserDefinedComponent::new(thrower, None, None, None);
        assert!(
            c.pressure_drop(1.0, 1.0, 1.0, &NO_CTX)
                .unwrap_err()
                .to_string()
                .contains("nope")
        );
        let e = c
            .branch_heat(1.0, 300.0, 4180.0, None, None, None)
            .unwrap_err();
        match e {
            openflume_core::components::ComponentError::UserCode(u) => {
                assert_eq!(u.phase, UserCodePhase::Heat);
            }
            other => panic!("unexpected {other:?}"),
        }
        // No heat function → 0
        let no_heat = compile_user_component(
            "const metadata = #{ name: \"nh\" };\nfn pressure_drop(args) { 0.0 }",
            "lib/nh",
        )
        .unwrap();
        let c = UserDefinedComponent::new(no_heat, None, None, None);
        assert!(!c.has_branch_heat());
        assert_eq!(
            c.branch_heat(1.0, 300.0, 4180.0, None, None, None).unwrap(),
            0.0
        );
    }
}

mod factory {
    use super::*;

    fn config(
        library: serde_json::Value,
        branch_component: serde_json::Value,
    ) -> ResolvedNetworkConfig {
        let mut doc = json!({
            "meta": { "name": "t", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 },
            ],
            "branches": [{ "id": "u1", "from": "A", "to": "B", "component": branch_component }],
        });
        if !library.is_null() {
            doc["componentLibrary"] = library;
        }
        ResolvedNetworkConfig::new(decode_network_config(&doc).unwrap()).unwrap()
    }

    const K_CODE: &str = r#"
        const metadata = #{ name: "kRes", params: [#{ name: "K", "default": 8, min: 0 }] };
        fn pressure_drop(args) {
            args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
        }
    "#;

    #[test]
    fn builds_a_define_component_user_component_matching_the_builtin_resistance() {
        let cfg = config(
            json!({ "kRes": { "code": K_CODE } }),
            json!({ "type": "userComponent", "component": "kRes", "area": 0.01 }),
        );
        let built = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap();
        assert_eq!(built.len(), 1);
        let user = &built[0].component;
        let builtin = FlowResistance::new(8.0, 0.01);
        let a = dp(user.as_ref(), 3.0, 998.0, 1e-3);
        let b = dp(&builtin, 3.0, 998.0, 1e-3);
        assert!((a - b).abs() < 1e-9 * b.abs());
    }

    #[test]
    fn builds_an_inline_format_user_component() {
        let cfg = config(
            json!({ "lin": { "format": "inline", "code": "return args.mdot * 1000.0;" } }),
            json!({ "type": "userComponent", "component": "lin" }),
        );
        let built = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap();
        assert_eq!(dp(built[0].component.as_ref(), 2.0, 998.0, 1e-3), 2000.0);
    }

    #[test]
    fn builds_dp_table_and_custom_resistance_branches() {
        let cfg = config(
            serde_json::Value::Null,
            json!({ "type": "dpTable", "points": [[0, 0], [1, 1000]] }),
        );
        let built = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap();
        assert_eq!(built[0].component.type_name(), "dpTable");
        assert_eq!(dp(built[0].component.as_ref(), 0.5, 998.0, 1e-3), 500.0);
        let cfg = config(
            serde_json::Value::Null,
            json!({ "type": "customResistance", "k": 2.5, "area": 0.0001 }),
        );
        let built = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap();
        assert_eq!(built[0].component.type_name(), "customResistance");
    }

    #[test]
    fn fails_on_an_unknown_component_library_reference() {
        let cfg = config(
            serde_json::Value::Null,
            json!({ "type": "userComponent", "component": "ghost" }),
        );
        let e = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap_err();
        assert!(matches!(e, FactoryError::UnknownLibraryEntry { .. }));
        assert!(
            e.to_string()
                .contains("unknown componentLibrary entry \"ghost\"")
        );
    }

    #[test]
    fn propagates_user_code_evaluation_errors_with_the_branch_source_id() {
        let cfg = config(
            json!({ "bad": { "code": "const metadata = #{ name: \"bad\" };\nfn pressure_drop(args) { args.mdot / 0.0 }" } }),
            json!({ "type": "userComponent", "component": "bad", "area": 0.01 }),
        );
        let built = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap();
        let e = built[0]
            .component
            .pressure_drop(1.0, 1000.0, 1e-3, &NO_CTX)
            .unwrap_err()
            .to_string();
        assert!(e.contains("branch u1 (bad)"), "{e}");
    }

    #[test]
    fn compile_errors_name_the_library_entry() {
        let cfg = config(
            json!({ "broken": { "code": "fn pressure_drop(" } }),
            json!({ "type": "userComponent", "component": "broken" }),
        );
        let e = build_branch_components(&cfg, &DEFAULT_CLOSURE_PARAMS).unwrap_err();
        assert!(
            e.to_string()
                .starts_with("[componentLibrary/broken] compile: "),
            "{e}"
        );
    }

    // The TS case "throws on an unknown component type" is unrepresentable:
    // the typed schema rejects `type: "banana"` at decode time
    // (`config::decode_network_config`, covered by tests/config.rs).
}

/// Network-level cases that need `solve_steady` / `validate_network`.
mod pending {
    #[test]
    #[ignore = "pending: solver port"]
    fn solves_a_full_network_with_a_define_component_user_component() {
        unimplemented!(
            "usercodeIntegration: buildSolverContext declarative components (solve with user K=8, area 0.01 vs built-in resistance)"
        );
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn solves_a_network_with_an_inline_format_user_component() {
        unimplemented!("usercodeIntegration");
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn solves_networks_with_dp_table_and_custom_resistance_branches() {
        unimplemented!("usercodeIntegration");
    }

    #[test]
    #[ignore = "pending: solver port"]
    fn solve_steady_propagates_user_code_errors_with_the_branch_source_id() {
        unimplemented!("usercodeIntegration: solveSteady(cfg) throws /branch u1 \\(bad\\)/");
    }

    #[test]
    #[ignore = "pending: validate port"]
    fn validation_of_declarative_and_user_components() {
        unimplemented!(
            "declarativeComponents: 'validation of declarative/user components' block (5 cases, incl. non-compiling code is rejected without executing)"
        );
    }
}
