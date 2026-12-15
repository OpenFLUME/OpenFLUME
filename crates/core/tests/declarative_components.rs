//! Port of `declarativeComponents.test.ts` (component-level parts) and the
//! factory-level cases of `usercodeIntegration.test.ts`
//! ("buildSolverContext declarative components"), user components rewritten
//! for Rhai.

use openflume_core::math::DetMath;
use std::sync::Arc;

use indexmap::IndexMap;
use openflume_core::closure_params::DEFAULT_CLOSURE_PARAMS;
use openflume_core::components::factory::{FactoryError, build_branch_components};
use openflume_core::components::{
    BranchComponent, CustomResistance, DpTable, DropContext, FlowResistance, UserDefinedComponent,
};
use openflume_core::config::decode_network_config;
use openflume_core::dual::{Dual, variable};
use openflume_core::fluids::{FluidModel, FluidModelExt, IncompressibleLiquid};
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
        (a - b).abs() < 10f64.dpowi(-digits) / 2.0,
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

/// Network-level cases of `usercodeIntegration.test.ts`
/// (`buildSolverContext declarative components`).
mod solver_integration {
    use openflume_core::config::decode_network_config;
    use openflume_core::schema::NetworkConfig;
    use openflume_core::solver::{SteadyOptions, solve_steady};
    use serde_json::{Value, json};

    const K_CODE: &str = r#"
        const metadata = #{ name: "kRes", params: [#{ name: "K", "default": 8, min: 0 }] };
        fn pressure_drop(args) {
            args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
        }
    "#;

    fn make(library: Option<Value>, branch: Value) -> NetworkConfig {
        let mut c = json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 },
            ],
            "branches": [branch],
        });
        if let Some(l) = library {
            c["componentLibrary"] = l;
        }
        decode_network_config(&c).unwrap()
    }

    fn mdot(cfg: &NetworkConfig, id: &str) -> f64 {
        let r = solve_steady(cfg, SteadyOptions::default()).unwrap();
        assert!(r.converged);
        r.branches[id].mdot
    }

    /// ΔP = K·ṁ²/(2ρA²) → ṁ = sqrt(2·998·0.01²·1e5/8).
    fn expected() -> f64 {
        ((2.0 * 998.0 * 0.01 * 0.01 * 1e5) / 8.0_f64).sqrt()
    }

    fn close6(a: f64, b: f64) {
        assert!((a - b).abs() < 0.5e-6, "{a} vs {b}");
    }

    #[test]
    fn solves_a_full_network_with_a_define_component_user_component() {
        let user = mdot(
            &make(
                Some(json!({ "kRes": { "code": K_CODE } })),
                json!({ "id": "u1", "from": "A", "to": "B",
                    "component": { "type": "userComponent", "component": "kRes", "params": { "K": 8 }, "area": 0.01 } }),
            ),
            "u1",
        );
        let builtin = mdot(
            &make(
                None,
                json!({ "id": "r1", "from": "A", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }),
            ),
            "r1",
        );
        close6(user, expected());
        // The user component must land on the same solution as the built-in.
        close6(user, builtin);
    }

    #[test]
    fn solves_a_network_with_an_inline_format_user_component() {
        let m = mdot(
            &make(
                Some(json!({ "kInline": { "format": "inline",
                    "code": "return args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area);" } })),
                json!({ "id": "u1", "from": "A", "to": "B",
                    "component": { "type": "userComponent", "component": "kInline", "params": { "K": 8 }, "area": 0.01 } }),
            ),
            "u1",
        );
        close6(m, expected());
    }

    #[test]
    fn solves_networks_with_dp_table_and_custom_resistance_branches() {
        // Linear table through the origin: ΔP = 2000·ṁ → at ΔP = 1e5, ṁ = 50.
        let t = mdot(
            &make(
                None,
                json!({ "id": "t1", "from": "A", "to": "B",
                    "component": { "type": "dpTable", "points": [[0, 0], [50, 1e5]], "extrapolate": "linear" } }),
            ),
            "t1",
        );
        close6(t, 50.0);
        let c = mdot(
            &make(
                None,
                json!({ "id": "c1", "from": "A", "to": "B", "component": { "type": "customResistance", "k": 8, "area": 0.01 } }),
            ),
            "c1",
        );
        close6(c, expected());
    }

    #[test]
    fn solve_steady_propagates_user_code_errors_with_the_branch_source_id() {
        let cfg = make(
            Some(
                json!({ "bad": { "code": "const metadata = #{ name: \"bad\" };\nfn pressure_drop(args) { args.mdot / 0.0 }" } }),
            ),
            json!({ "id": "u1", "from": "A", "to": "B",
                "component": { "type": "userComponent", "component": "bad", "area": 0.01 } }),
        );
        let err = solve_steady(&cfg, SteadyOptions::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("branch u1 (bad)"), "{err}");
    }
}

/// `logic runtime — steady / transient lifecycle` blocks of
/// `usercodeIntegration.test.ts`: the registers + LogicRule lifecycle runtime
/// driven through `solve_steady` / `solve_transient`.
mod logic_runtime_lifecycle {
    use openflume_core::config::decode_network_config;
    use openflume_core::schema::NetworkConfig;
    use openflume_core::solver::{SteadyOptions, solve_steady};
    use openflume_core::transient::{TransientOptions, solve_transient};
    use serde_json::{Value, json};

    fn nodes() -> Value {
        json!([
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
            { "id": "M", "type": "internal", "x": 1, "y": 0, "pressure": 150000, "temperature": 300, "volume": 0.01 },
            { "id": "B", "type": "boundary", "x": 2, "y": 0, "pressure": 100000, "temperature": 300 }
        ])
    }

    fn r1_only() -> Value {
        json!([{ "id": "r1", "from": "A", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }])
    }

    fn steady_config(extra: Value) -> NetworkConfig {
        let mut v = json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 }
            ],
            "branches": []
        });
        for (k, e) in extra.as_object().unwrap() {
            v[k] = e.clone();
        }
        decode_network_config(&v).unwrap()
    }

    fn transient_config(extra: Value) -> NetworkConfig {
        let mut v = json!({
            "meta": { "name": "test-transient", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.05, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes(),
            "branches": [
                { "id": "r1", "from": "A", "to": "M", "component": { "type": "resistance", "k": 8, "area": 0.01 } },
                { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }
            ]
        });
        for (k, e) in extra.as_object().unwrap() {
            v[k] = e.clone();
        }
        decode_network_config(&v).unwrap()
    }

    #[test]
    fn steady_runs_init_step_accepted_per_outer_iteration_converged_and_solve_end() {
        let mut progress_calls = 0usize;
        let cfg = steady_config(json!({
            "branches": r1_only(),
            "registers": { "hits": 0, "initialized": 0, "sawConverged": 0, "sawEnd": 0, "lastMdot": 0 },
            "logic": [
                { "id": "init", "on": "init", "when": "1", "set": { "initialized": "1" } },
                // `on` omitted → defaults to stepAccepted.
                { "id": "count", "when": "1", "set": { "hits": "hits + 1", "lastMdot": "branch('r1').mdot" } },
                { "id": "conv", "on": "converged", "when": "residual < 1e-6", "set": { "sawConverged": "1" } },
                { "id": "end", "on": "solveEnd", "when": "1", "set": { "sawEnd": "1" } }
            ]
        }));
        let res = solve_steady(
            &cfg,
            SteadyOptions {
                on_progress: Some(Box::new(|_| progress_calls += 1)),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(res.converged);
        let regs = res.final_registers.as_ref().unwrap();
        assert_eq!(regs["initialized"], 1.0);
        assert_eq!(regs["hits"], progress_calls as f64);
        assert!(progress_calls > 0);
        assert_eq!(regs["sawConverged"], 1.0);
        assert_eq!(regs["sawEnd"], 1.0);
        // branch('r1').mdot read the current iterate at the last outer iteration.
        assert!((regs["lastMdot"] - res.branches["r1"].mdot).abs() < 0.5e-6);
        assert_eq!(res.user_terminated, None);
    }

    #[test]
    fn steady_honors_stop_rules_early_aborted_exit_with_termination_fields() {
        let cfg = steady_config(json!({
            "branches": r1_only(),
            // Fires at the first outer-iteration callback (iter starts at 0) —
            // the wrapped should-abort then ends the solve early.
            "logic": [{ "id": "stopper", "on": "stepAccepted", "when": "iter >= 0", "stop": true, "reason": "enough iterations" }]
        }));
        let res = solve_steady(&cfg, SteadyOptions::default()).unwrap();
        assert_eq!(res.user_terminated, Some(true));
        assert_eq!(res.termination_reason.as_deref(), Some("enough iterations"));
        assert_eq!(res.aborted, Some(true));
        assert!(res.iterations < cfg.settings.max_iterations);
        assert!(res.final_registers.is_some());
    }

    #[test]
    fn steady_fails_loudly_when_a_rule_reads_an_unknown_register_or_node() {
        let bad_reg = steady_config(
            json!({ "branches": r1_only(), "logic": [{ "id": "bad", "on": "init", "when": "reg('nope') > 0" }] }),
        );
        let e = solve_steady(&bad_reg, SteadyOptions::default())
            .unwrap_err()
            .to_string();
        assert!(e.contains("Unknown register \"nope\""), "{e}");
        let bad_node = steady_config(
            json!({ "branches": r1_only(), "logic": [{ "id": "bad", "on": "init", "when": "node('ghost').P > 0" }] }),
        );
        let e = solve_steady(&bad_node, SteadyOptions::default())
            .unwrap_err()
            .to_string();
        assert!(e.contains("Unknown node \"ghost\""), "{e}");
    }

    #[test]
    fn transient_fires_init_step_accepted_converged_solve_end_with_register_state_and_dt_scope() {
        let cfg = transient_config(json!({
            "registers": { "acc": 0, "sawConverged": 0, "sawEnd": 0, "midP": 0 },
            "logic": [
                { "id": "init", "on": "init", "when": "1", "set": { "acc": "10" } },
                { "id": "accum", "when": "1", "set": { "acc": "acc + dt", "midP": "node('M').P" } },
                { "id": "conv", "on": "converged", "when": "1", "set": { "sawConverged": "1" } },
                { "id": "end", "on": "solveEnd", "when": "1", "set": { "sawEnd": "1" } }
            ]
        }));
        let res = solve_transient(&cfg, TransientOptions::default()).unwrap();
        assert!(res.converged);
        assert_eq!(res.times, [0.0, 0.01, 0.02, 0.03, 0.04, 0.05]);
        let regs = res.final_registers.as_ref().unwrap();
        // init set 10, then 5 accepted steps of dt = 0.01.
        assert!((regs["acc"] - 10.05).abs() < 0.5e-12);
        assert_eq!(regs["sawConverged"], 1.0);
        assert_eq!(regs["sawEnd"], 1.0);
        assert!((regs["midP"] - res.nodes["M"].pressure.last().unwrap()).abs() < 0.5e-6);
        assert_eq!(res.user_terminated, None);
    }

    #[test]
    fn transient_stop_rule_in_a_fixed_run_returns_the_partial_result_with_termination_fields() {
        let cfg = transient_config(json!({
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-9, "maxIterations": 200, "relaxation": 0.9 },
            "registers": { "steps": 0 },
            "logic": [
                { "id": "count", "when": "1", "set": { "steps": "steps + 1" } },
                { "id": "stopper", "on": "stepAccepted", "when": "t >= 0.029", "stop": true, "reason": "target reached" }
            ]
        }));
        let res = solve_transient(&cfg, TransientOptions::default()).unwrap();
        assert_eq!(res.user_terminated, Some(true));
        assert_eq!(res.termination_reason.as_deref(), Some("target reached"));
        // The accepted step that triggered the stop IS recorded: t = 0, …, 0.03.
        assert_eq!(res.times, [0.0, 0.01, 0.02, 0.03]);
        assert_eq!(res.final_registers.as_ref().unwrap()["steps"], 3.0);
        assert_eq!(res.nodes["M"].pressure.len(), res.times.len());
        assert_eq!(res.branches["r1"].mdot.len(), res.times.len());
    }

    /// Tight-tolerance blowdown (mirrors `adaptive.test.ts`) — forces rejections.
    fn blowdown(extra: Value) -> NetworkConfig {
        let mut v = json!({
            "meta": { "name": "blowdown-logic", "version": 2 },
            "settings": { "mode": "transient", "timeStepping": "adaptive",
                "adaptive": { "dtMin": 0.001, "dtMax": 0.05, "relTol": 1e-10, "absTolP": 1e-6, "absTolT": 1e-6, "safety": 0.9 },
                "endTime": 0.02, "tolerance": 1e-6, "maxIterations": 200, "relaxation": 0.9 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "nodes": [
                { "id": "tank", "type": "internal", "x": 0, "y": 0, "pressure": 1e6, "temperature": 300, "volume": 0.1 },
                { "id": "out", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 }
            ],
            "branches": [{ "id": "o1", "from": "tank", "to": "out", "component": { "type": "orifice", "area": 1e-4, "cd": 0.6 } }]
        });
        for (k, e) in extra.as_object().unwrap() {
            v[k] = e.clone();
        }
        decode_network_config(&v).unwrap()
    }

    #[test]
    fn adaptive_step_rejected_sees_rolled_back_registers_step_accepted_counts_accepted_steps_only()
    {
        let cfg = blowdown(json!({
            "registers": { "starts": 0, "rejects": 0, "accepts": 0 },
            "logic": [
                { "id": "s", "on": "stepStart", "when": "1", "set": { "starts": "starts + 1" } },
                { "id": "r", "on": "stepRejected", "when": "1", "set": { "rejects": "rejects + 1" } },
                { "id": "a", "on": "stepAccepted", "when": "1", "set": { "accepts": "accepts + 1" } }
            ]
        }));
        let res = solve_transient(&cfg, TransientOptions::default()).unwrap();
        assert!(res.converged);
        let stats = res.stats.as_ref().unwrap();
        assert!(stats.rejected_steps > 0);
        let regs = res.final_registers.as_ref().unwrap();
        // Steps forced through the dtMin error floor remain in the diagnostic
        // trajectory but are not certified stepAccepted lifecycle events.
        assert_eq!(regs["accepts"], stats.steps as f64);
        // Rollback discipline: stepStart writes of rejected and error-floor
        // candidates are rolled back; only certified stepAccepted events keep
        // their speculative writes.
        assert_eq!(regs["starts"], regs["accepts"]);
        assert!(regs["rejects"] > 0.0);
        // Every error-estimate rejection either fired stepRejected or was
        // force-accepted at dtMin (counted by dtAtMinCount).
        assert!(
            regs["rejects"] + f64::from(stats.dt_at_min_count.unwrap_or(0))
                >= f64::from(stats.rejected_steps)
        );
        assert_eq!(res.user_terminated, None);
    }

    #[test]
    fn adaptive_stop_rule_in_step_rejected_ends_the_run_at_the_last_accepted_state() {
        let cfg = blowdown(json!({
            "logic": [{ "id": "panic", "on": "stepRejected", "when": "1", "stop": true, "reason": "reject budget exceeded" }]
        }));
        let res = solve_transient(&cfg, TransientOptions::default()).unwrap();
        assert_eq!(res.user_terminated, Some(true));
        assert_eq!(
            res.termination_reason.as_deref(),
            Some("reject budget exceeded")
        );
        // Stopped at the first rejection: no new step was recorded after it.
        assert_eq!(
            res.stats.as_ref().unwrap().steps as usize,
            res.times.len() - 1
        );
        assert!(*res.times.last().unwrap() < 0.02);
    }
}

/// `validation of declarative/user components` block of
/// `declarativeComponents.test.ts` plus `logic validation additions` of
/// `usercodeIntegration.test.ts`.
///
/// Type-level rejections of the TypeScript cases (`on: "bogus"`, a controller
/// `type: ""`, `stop: 1`, `reason: 2`, an unknown component library `format`)
/// are decode errors in the typed schema and are covered by the `config`
/// suite; the reference, range and syntax checks run here.
mod validation_of_declarative_and_user_components {
    use openflume_core::config::decode_network_config;
    use openflume_core::schema::{BranchComponent as Schema, ControllerConfig};
    use openflume_core::validate::validate_network;
    use serde_json::{Value, json};

    fn make_config(overrides: &[(&str, Value)]) -> Value {
        let mut c = json!({
            "meta": { "name": "test", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "a", "type": "boundary", "x": 0, "y": 0, "pressure": 2e5, "temperature": 300 },
                { "id": "b", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "branches": [],
        });
        for (k, v) in overrides {
            c[*k] = v.clone();
        }
        c
    }

    fn validate(config: &Value) -> Vec<String> {
        validate_network(&decode_network_config(config).unwrap())
    }

    fn any(errs: &[String], needle: &str) -> bool {
        errs.iter().any(|e| e.contains(needle))
    }

    fn one_branch(component: Value) -> Value {
        make_config(&[(
            "branches",
            json!([{ "id": "b1", "from": "a", "to": "b", "component": component }]),
        )])
    }

    const MINE: &str = "const metadata = #{ name: \"mine\" };\nfn pressure_drop(args) { 0.0 }";

    #[test]
    fn accepts_a_valid_dp_table_custom_resistance_user_component_network() {
        let cfg = make_config(&[
            (
                "branches",
                json!([
                    { "id": "b1", "from": "a", "to": "b",
                      "component": { "type": "dpTable", "points": [[0, 0], [1, 1000]], "extrapolate": "linear" } },
                    { "id": "b2", "from": "a", "to": "b",
                      "component": { "type": "customResistance",
                                     "k": { "kTable": [[100, 5], [1000, 2]] }, "area": 0.01, "diameter": 0.1 } },
                    { "id": "b3", "from": "a", "to": "b",
                      "component": { "type": "userComponent", "component": "mine",
                                     "params": { "K": 3 }, "area": 0.01 } },
                ]),
            ),
            ("componentLibrary", json!({ "mine": { "code": MINE } })),
        ]);
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }

    #[test]
    fn rejects_unsorted_non_finite_dp_table_points() {
        let mk =
            |points: Value| validate(&one_branch(json!({ "type": "dpTable", "points": points })));
        assert!(any(&mk(json!([[1, 0], [0.5, 1]])), "strictly increasing"));
        assert!(any(&mk(json!([[0, 0]])), "at least 2"));
        // NaN cannot be written in JSON: build the config and poison a point.
        let mut cfg = decode_network_config(&one_branch(
            json!({ "type": "dpTable", "points": [[0, 0], [1, 1]] }),
        ))
        .unwrap();
        if let Schema::DpTable { points, .. } = &mut cfg.branches[0].component {
            points[1][1] = f64::NAN;
        }
        assert!(any(&validate_network(&cfg), "finite"));
    }

    #[test]
    fn rejects_bad_custom_resistance_specs() {
        let mk = |c: Value| validate(&one_branch(c));
        assert!(any(
            &mk(json!({ "type": "customResistance", "k": -1, "area": 0.01 })),
            "non-negative"
        ));
        assert!(any(
            &mk(
                json!({ "type": "customResistance", "k": { "kTable": [[1, 1]] },
                        "area": 0.01, "diameter": 0.1 })
            ),
            "at least 2"
        ));
        assert!(any(
            &mk(
                json!({ "type": "customResistance", "k": { "kTable": [[2, 1], [1, 1]] },
                        "area": 0.01, "diameter": 0.1 })
            ),
            "strictly increasing"
        ));
        assert!(any(
            &mk(
                json!({ "type": "customResistance", "k": { "kTable": [[1, 1], [2, 1]] },
                        "area": 0.01 })
            ),
            "diameter"
        ));
    }

    #[test]
    fn rejects_unknown_library_references_and_non_compiling_code_without_executing() {
        let cfg = one_branch(json!({ "type": "userComponent", "component": "ghost" }));
        assert!(any(
            &validate(&cfg),
            "unknown componentLibrary entry: ghost"
        ));

        let dummy = json!([{ "id": "d", "from": "a", "to": "b",
                             "component": { "type": "orifice", "area": 0.01, "cd": 0.6 } }]);
        let cfg2 = make_config(&[
            ("branches", dummy.clone()),
            (
                "componentLibrary",
                json!({ "bad": { "code": "fn pressure_drop(args) {" } }),
            ),
        ]);
        assert!(any(&validate(&cfg2), "does not compile"));

        // Compile-check must not execute: side-effecting code still passes
        // (the Rhai analogue of `throw new Error('must not run')`).
        let cfg3 = make_config(&[
            ("branches", dummy),
            (
                "componentLibrary",
                json!({ "sneak": { "code": "throw \"must not run\";", "format": "inline" } }),
            ),
        ]);
        assert_eq!(validate(&cfg3), Vec::<String>::new());
    }

    #[test]
    fn validates_registers_logic_controllers_shapes_and_expression_syntax() {
        let good = make_config(&[
            (
                "settings",
                json!({ "mode": "transient", "dt": 0.01, "endTime": 0.05,
                        "tolerance": 1e-9, "maxIterations": 100 }),
            ),
            (
                "branches",
                json!([{ "id": "d", "from": "a", "to": "b",
                         "component": { "type": "valve", "area": 0.01, "cd": 0.6, "position": 0.5 } }]),
            ),
            ("registers", json!({ "pumpOn": 1 })),
            (
                "logic",
                json!([{ "id": "l1", "on": "stepAccepted", "when": "node('a').P > 1e5",
                         "set": { "pumpOn": "1 - pumpOn" } }]),
            ),
            (
                "controllers",
                json!([{ "id": "c1", "type": "pid",
                         "sense": { "kind": "node", "id": "b", "quantity": "pressure" },
                         "setpoint": 1.5e5, "gains": { "kp": 1e-6, "ki": 0, "kd": 0 },
                         "output": { "kind": "valvePosition", "id": "d" },
                         "limits": { "min": 0, "max": 1 }, "initialOutput": 0.5 }]),
            ),
        ]);
        assert_eq!(validate(&good), Vec::<String>::new());

        let bad = make_config(&[
            (
                "logic",
                json!([{ "id": "l1", "when": "1 +" }, { "id": "l1", "when": "1" }]),
            ),
            (
                "controllers",
                json!([{ "id": "c1", "type": "pid",
                         "sense": { "kind": "node", "id": "ghost", "quantity": "pressure" },
                         "setpoint": 1, "gains": { "kp": 1, "ki": 0, "kd": 0 },
                         "output": { "kind": "valvePosition", "id": "ghostBranch" } }]),
            ),
        ]);
        let errs = validate(&bad);
        assert!(any(&errs, "Logic rule l1 when"));
        assert!(any(&errs, "Duplicate logic rule id"));
        assert!(any(
            &errs,
            "Controller c1 sense references missing node: ghost"
        ));
        assert!(any(
            &errs,
            "Controller c1 output references missing branch: ghostBranch"
        ));
        // makeConfig is steady-mode: controllers are transient-only.
        assert!(any(
            &errs,
            "Controllers require settings.mode \"transient\""
        ));
        // Non-finite register / setpoint / gain values are not representable
        // in JSON: poison the decoded config.
        let mut cfg = decode_network_config(&bad).unwrap();
        cfg.registers = Some([("r".to_string(), f64::NAN)].into_iter().collect());
        if let Some(ControllerConfig::Pid(p)) = cfg.controllers.as_mut().and_then(|c| c.first_mut())
        {
            p.setpoint = f64::NAN;
            p.gains.kp = f64::INFINITY;
        }
        let errs = validate_network(&cfg);
        assert!(any(&errs, "Register \"r\""));
        assert!(any(&errs, "Controller c1 setpoint must be a finite number"));
        assert!(any(&errs, "Controller c1 gains.kp must be a finite number"));
    }

    #[test]
    fn logic_accepts_stop_and_reason() {
        // usercodeIntegration "logic validation additions": the wrong-type
        // half (stop: 1, reason: 2) is a decode error in the typed schema.
        let good = make_config(&[
            (
                "branches",
                json!([{ "id": "r1", "from": "a", "to": "b",
                         "component": { "type": "resistance", "k": 8, "area": 0.01 } }]),
            ),
            (
                "logic",
                json!([{ "id": "l1", "when": "t > 1", "stop": true, "reason": "done" }]),
            ),
        ]);
        assert_eq!(validate(&good), Vec::<String>::new());
        let mut bad = good.clone();
        bad["logic"][0]["stop"] = json!(1);
        assert!(decode_network_config(&bad).is_err());
    }
}
