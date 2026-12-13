//! Port of the `defineComponent compiler` block of `usercode.test.ts`,
//! rewritten for the Rhai sandbox (same behaviours asserted), plus the
//! sandbox-confinement guarantees that replace the trusted-JS caveats.

use indexmap::IndexMap;
use openflume_core::schema::ComponentSourceFormat;
use openflume_core::usercode::sandbox::{
    UserCodePhase, UserHeatArgs, UserPressureDropArgs, check_user_code_syntax,
    compile_inline_pressure_drop, compile_user_component,
};

const SRC: &str = r#"
const metadata = #{
    name: "softCheck",
    label: "Soft check valve",
    params: [#{ name: "K", "default": 12, min: 0 }],
};

fn pressure_drop(args) {
    args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
}

fn heat(args) {
    args.params.K * args.mdot
}
"#;

fn params(k: f64) -> IndexMap<String, f64> {
    IndexMap::from([("K".to_string(), k)])
}

fn pd_args(
    params: &IndexMap<String, f64>,
    mdot: f64,
    area: Option<f64>,
) -> UserPressureDropArgs<'_> {
    UserPressureDropArgs {
        mdot,
        rho: 1000.0,
        mu: 1e-3,
        t: 0.0,
        temperature: None,
        p_from: None,
        p_to: None,
        area,
        params,
        fluid: None,
    }
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.0), "{a} vs {b}");
}

#[test]
fn compiles_and_evaluates_a_define_component_source() {
    let def = compile_user_component(SRC, "lib/softCheck").unwrap();
    assert_eq!(def.metadata.name, "softCheck");
    assert_eq!(def.metadata.label.as_deref(), Some("Soft check valve"));
    assert_eq!(def.metadata.params.as_ref().unwrap().len(), 1);
    assert_eq!(def.metadata.params.as_ref().unwrap()[0].default, 12.0);
    assert_eq!(def.metadata.params.as_ref().unwrap()[0].min, Some(0.0));
    let p = params(12.0);
    let dp = def
        .pressure_drop(&pd_args(&p, 0.5, Some(0.01)), "lib/softCheck")
        .unwrap();
    close(dp, (12.0 * 0.5 * 0.5) / (2.0 * 1000.0 * 0.01 * 0.01));
    assert!(def.has_heat());
    let q = def
        .heat(
            &UserHeatArgs {
                mdot: 2.0,
                t_up: 300.0,
                cp: 4180.0,
                p: None,
                h: None,
                area: None,
                params: &p,
                fluid: None,
            },
            "lib/softCheck",
        )
        .unwrap();
    assert_eq!(q, 24.0);
}

#[test]
fn wraps_syntax_errors_with_source_id_and_compile_phase() {
    let e = compile_user_component("fn pressure_drop(args) {", "lib/broken").unwrap_err();
    assert_eq!(e.source_id, "lib/broken");
    assert_eq!(e.phase, UserCodePhase::Compile);
    assert!(e.to_string().starts_with("[lib/broken] compile: "));
}

#[test]
fn rejects_sources_that_do_not_define_a_valid_component() {
    let msg = |src: &str| {
        compile_user_component(src, "lib/x")
            .unwrap_err()
            .to_string()
    };
    assert!(msg("let x = 1;").contains("metadata"));
    assert!(msg("const metadata = #{};\nfn pressure_drop(a) { 0.0 }").contains("metadata.name"));
    assert!(msg("const metadata = #{ name: \"x\" };").contains("pressure_drop"));
    assert!(
        msg("const metadata = #{ name: \"x\", params: [#{ name: \"a\" }] };\nfn pressure_drop(a) { 0.0 }")
            .contains("finite numeric default")
    );
    assert!(
        msg("const metadata = #{ name: \"x\", params: 3 };\nfn pressure_drop(a) { 0.0 }")
            .contains("metadata.params must be an array")
    );
    // pressure_drop must take exactly one argument.
    assert!(
        msg("const metadata = #{ name: \"x\" };\nfn pressure_drop() { 0.0 }")
            .contains("pressure_drop")
    );
}

#[test]
fn wraps_define_time_throws() {
    let e = compile_user_component("throw \"boom\";", "lib/throws").unwrap_err();
    assert_eq!(e.phase, UserCodePhase::Define);
    assert!(e.message.contains("boom"), "{}", e.message);
}

#[test]
fn compiles_inline_pressure_drop_bodies() {
    let f = compile_inline_pressure_drop(
        "return args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area);",
        "inline/k",
    )
    .unwrap();
    let p = params(12.0);
    let dp = f.call(&pd_args(&p, -0.5, Some(0.01))).unwrap();
    close(dp, -(12.0 * 0.25) / (2.0 * 1000.0 * 0.0001));
}

#[test]
fn inline_compiler_rejects_non_finite_results() {
    let p = IndexMap::new();
    let a = pd_args(&p, 1.0, None);
    let f = compile_inline_pressure_drop("return 1.0 / 0.0;", "inline/inf").unwrap();
    assert!(f.call(&a).unwrap_err().message.contains("finite number"));
    let g = compile_inline_pressure_drop("return \"x\";", "inline/str").unwrap();
    let e = g.call(&a).unwrap_err();
    assert_eq!(e.phase, UserCodePhase::Evaluate);
    // An integer result is accepted as a number.
    let h = compile_inline_pressure_drop("return 3;", "inline/int").unwrap();
    assert_eq!(h.call(&a).unwrap(), 3.0);
}

#[test]
fn check_user_code_syntax_compiles_but_does_not_execute() {
    use ComponentSourceFormat::{DefineComponent, Inline};
    assert_eq!(
        check_user_code_syntax("const metadata = #{};", DefineComponent),
        None
    );
    assert_eq!(check_user_code_syntax("return args.mdot;", Inline), None);
    assert!(check_user_code_syntax("return 1 +", Inline).is_some());
    assert!(
        check_user_code_syntax("", Inline)
            .unwrap()
            .contains("non-empty")
    );
    // No-execution: a body that would throw at runtime still passes.
    assert_eq!(
        check_user_code_syntax("throw \"side effect\";", Inline),
        None
    );
}

mod sandbox_confinement {
    use super::*;

    fn run_inline(body: &str) -> Result<f64, String> {
        let p = IndexMap::new();
        compile_inline_pressure_drop(body, "inline/t")
            .map_err(|e| e.to_string())?
            .call(&pd_args(&p, 1.0, None))
            .map_err(|e| e.to_string())
    }

    #[test]
    fn eval_import_and_file_access_are_unavailable() {
        assert!(run_inline("eval(\"1+1\"); return 1.0;").is_err());
        assert!(run_inline("import \"fs\" as fs; return 1.0;").is_err());
        assert!(run_inline("return open(\"/etc/passwd\");").is_err());
        assert!(run_inline("return timestamp();").is_err());
    }

    #[test]
    fn runaway_loops_and_recursion_are_bounded_deterministically() {
        let e = run_inline("let i = 0; loop { i += 1; } return 1.0;").unwrap_err();
        assert!(e.contains("operations"), "{e}");
        let e = run_inline("fn f(n) { f(n + 1) }\nreturn f(0);").unwrap_err();
        assert!(
            e.to_lowercase().contains("stack") || e.contains("call"),
            "{e}"
        );
        // Same failure every time (op counts, not wall clock).
        assert_eq!(
            run_inline("let i = 0; loop { i += 1; } return 1.0;").unwrap_err(),
            run_inline("let i = 0; loop { i += 1; } return 1.0;").unwrap_err()
        );
    }

    #[test]
    fn string_and_array_sizes_are_bounded() {
        assert!(run_inline("let s = \"x\"; for i in 0..20 { s += s; } return 1.0;").is_err());
        assert!(run_inline("let a = []; for i in 0..100000 { a.push(i); } return 1.0;").is_err());
    }

    #[test]
    fn components_cannot_keep_state_between_calls() {
        // Functions cannot see globals, so a counter cannot be shared.
        let src = r#"
            const metadata = #{ name: "counter" };
            let calls = 0;
            fn pressure_drop(args) { calls += 1; calls }
        "#;
        let def = compile_user_component(src, "lib/counter").unwrap();
        let p = IndexMap::new();
        let a = pd_args(&p, 1.0, None);
        assert!(def.pressure_drop(&a, "lib/counter").is_err());
    }

    #[test]
    fn evaluation_is_deterministic_and_does_not_rerun_top_level() {
        let src = r#"
            const metadata = #{ name: "det" };
            fn pressure_drop(args) { args.mdot * 2.0 }
        "#;
        let def = compile_user_component(src, "lib/det").unwrap();
        let p = IndexMap::new();
        let v: Vec<f64> = (0..3)
            .map(|_| {
                def.pressure_drop(&pd_args(&p, 1.5, None), "lib/det")
                    .unwrap()
            })
            .collect();
        assert_eq!(v, [3.0, 3.0, 3.0]);
    }
}
