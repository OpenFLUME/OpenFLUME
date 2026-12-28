//! The Rhai component sandbox: compiling user components and the
//! sandbox-confinement guarantees.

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

/// Fluid-call cap and cooperative cancellation (review of PR #70: a loop of
/// uncached fluid calls counted one operation each and could stall a solve).
mod fluid_calls_and_cancellation {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    use openflume_core::dual::Dual;
    use openflume_core::fluids::{
        FluidCapabilities, FluidMetadata, FluidModel, FluidResult, IncompressibleLiquid, PHState,
        PTState, PTStateDual, SatProperty, SatProps,
    };
    use openflume_core::solver::CancelToken;
    use openflume_core::usercode::sandbox::{
        MAX_FLUID_CALLS, UserCodeErrorKind, enter_cancel_scope,
    };

    /// Water whose `(P, T)` state (`density`, …) takes `delay` per call:
    /// stands in for an uncached EOS flash with a deterministic cost.
    #[derive(Debug)]
    struct SlowFluid {
        inner: IncompressibleLiquid,
        delay: Duration,
    }

    macro_rules! delegate {
        ($($name:ident($($a:ident: $t:ty),*) -> $r:ty;)*) => {
            $(fn $name(&self, $($a: $t),*) -> $r { self.inner.$name($($a),*) })*
        };
    }

    impl FluidModel for SlowFluid {
        fn state_pt(&self, p: f64, t: f64) -> FluidResult<PTState> {
            std::thread::sleep(self.delay);
            self.inner.state_pt(p, t)
        }
        fn state_pt_dual(&self, p: Dual, t: f64) -> FluidResult<PTStateDual> {
            self.inner.state_pt_dual(p, t)
        }
        /// No analytic partials or PT duals are declared: the solve takes
        /// the finite-difference Jacobian, whose property calls the
        /// cancellation cases count.
        fn capabilities(&self) -> FluidCapabilities {
            FluidCapabilities {
                derivatives_ph: false,
                dual_pt: false,
                ..self.inner.capabilities()
            }
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        delegate! {
            metadata() -> FluidMetadata<'_>;
            temperature_from_enthalpy(p: f64, h: f64) -> FluidResult<f64>;
            temperature_from_internal_energy(p: f64, u: f64) -> FluidResult<f64>;
            saturation(p: f64) -> FluidResult<SatProps>;
            saturation_property(p: f64, prop: SatProperty) -> FluidResult<f64>;
            state_ph(p: f64, h: f64) -> FluidResult<PHState>;
            enthalpy_pq(p: f64, q: f64) -> FluidResult<f64>;
            internal_energy_ph(p: f64, h: f64) -> FluidResult<f64>;
            enthalpy_from_internal_energy(p: f64, u: f64) -> FluidResult<f64>;
        }
    }

    fn fluid(delay: Duration) -> Arc<dyn FluidModel> {
        Arc::new(SlowFluid {
            inner: IncompressibleLiquid::new(1000.0, 1e-3, 4180.0),
            delay,
        })
    }

    const LOOP_FOREVER: &str = r#"
const metadata = #{ name: "spin" };
fn pressure_drop(args) {
    let s = 0.0;
    loop { s += args.fluid.density(1.0e5 + s, 300.0); }
    s
}
"#;

    fn args<'a>(
        p: &'a IndexMap<String, f64>,
        f: &'a Arc<dyn FluidModel>,
    ) -> UserPressureDropArgs<'a> {
        UserPressureDropArgs {
            fluid: Some(f),
            ..pd_args(p, 1.0, Some(1e-4))
        }
    }

    #[test]
    fn an_endless_loop_of_fluid_calls_stops_at_the_call_cap() {
        let def = compile_user_component(LOOP_FOREVER, "lib/spin").unwrap();
        let (p, f) = (IndexMap::new(), fluid(Duration::ZERO));
        let err = def.pressure_drop(&args(&p, &f), "lib/spin").unwrap_err();
        assert_eq!(err.kind, UserCodeErrorKind::FluidCallLimit, "{err}");
        assert_eq!(err.phase, UserCodePhase::Evaluate);
        assert!(
            err.message.contains(&MAX_FLUID_CALLS.to_string()),
            "{}",
            err.message
        );
        // The counter is per invocation: a well-behaved call afterwards runs.
        let ok = compile_user_component(
            "const metadata = #{ name: \"one\" };\nfn pressure_drop(args) { args.fluid.density(1.0e5, 300.0) }",
            "lib/one",
        )
        .unwrap();
        close(ok.pressure_drop(&args(&p, &f), "lib/one").unwrap(), 1000.0);
    }

    #[test]
    fn a_cancel_during_a_script_aborts_it_promptly() {
        // 1 ms per call: uncancelled, the invocation would run to the cap
        // (MAX_FLUID_CALLS × 1 ms = 10 s).
        let def = compile_user_component(LOOP_FOREVER, "lib/spin").unwrap();
        let (p, f) = (IndexMap::new(), fluid(Duration::from_millis(1)));
        let token = CancelToken::new();
        let _scope = enter_cancel_scope(Some(&token));
        let canceller = {
            let token = token.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                token.cancel();
            })
        };
        let started = Instant::now();
        let err = def.pressure_drop(&args(&p, &f), "lib/spin").unwrap_err();
        let elapsed = started.elapsed();
        canceller.join().unwrap();
        assert_eq!(err.kind, UserCodeErrorKind::Cancelled, "{err}");
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
    }

    #[test]
    fn a_cancelled_scope_also_stops_pure_arithmetic_loops() {
        let def = compile_user_component(
            "const metadata = #{ name: \"busy\" };\nfn pressure_drop(args) { let i = 0; loop { i += 1; } }",
            "lib/busy",
        )
        .unwrap();
        let p = IndexMap::new();
        let token = CancelToken::new();
        token.cancel();
        let err = {
            let _scope = enter_cancel_scope(Some(&token));
            def.pressure_drop(&pd_args(&p, 1.0, None), "lib/busy")
                .unwrap_err()
        };
        assert_eq!(err.kind, UserCodeErrorKind::Cancelled, "{err}");
        // Outside the scope the same loop hits the operation limit instead.
        let err = def
            .pressure_drop(&pd_args(&p, 1.0, None), "lib/busy")
            .unwrap_err();
        assert_eq!(err.kind, UserCodeErrorKind::Script, "{err}");
    }
}

/// The solver hands its cancel token to user scripts: a Ctrl-C (CLI),
/// KeyboardInterrupt (Python) or Stop (app) interrupts a script that is
/// grinding through uncached EOS flashes instead of waiting for it.
mod solve_cancellation_reaches_scripts {
    use std::time::Duration;

    use openflume_core::config::decode_network_config;
    use openflume_core::solver::{CancelToken, SteadyOptions, solve_steady};
    use serde_json::json;

    /// Up to MAX_FLUID_CALLS − 1 distinct (uncached) Nitrogen flashes per
    /// call, then a plain K-resistance law.
    const GRIND: &str = r#"
        const metadata = #{ name: "grind" };
        fn pressure_drop(args) {
            let s = 0.0;
            if args.fluid != () {
                for i in 0..9999 { s += args.fluid.density(1.0e5 + i * 7.3 + args.mdot, 300.0); }
            }
            8.0 * args.mdot * abs(args.mdot) / (2.0 * args.rho * 1.0e-4) + 0.0 * s
        }
    "#;

    /// CPU time of the calling thread, which runs the solve and its
    /// scripts.  Wall time also counts the time the scheduler gives other
    /// processes, and a parallel test run stretched it past the bound.
    /// Windows has no safe binding for the thread clock: there the test
    /// measures wall time.
    fn solve_clock() -> Duration {
        #[cfg(unix)]
        {
            let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
            Duration::new(
                u64::try_from(t.tv_sec).expect("thread CPU time is non-negative"),
                u32::try_from(t.tv_nsec).expect("tv_nsec is below 10⁹"),
            )
        }
        #[cfg(not(unix))]
        {
            use std::sync::OnceLock;
            static START: OnceLock<std::time::Instant> = OnceLock::new();
            START.get_or_init(std::time::Instant::now).elapsed()
        }
    }

    #[test]
    fn a_cancel_interrupts_a_script_inside_a_solve() {
        let c = decode_network_config(&json!({
            "meta": { "name": "grind", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100, "relaxation": 0.9 },
            "fluid": { "model": "realFluid", "params": { "fluidName": "Nitrogen" } },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "M", "type": "internal", "x": 1, "y": 0, "pressure": 150000, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 2, "y": 0, "pressure": 100000, "temperature": 300 }
            ],
            "branches": [
                { "id": "u1", "from": "A", "to": "M", "component": { "type": "userComponent", "component": "grind" } },
                { "id": "u2", "from": "M", "to": "B", "component": { "type": "userComponent", "component": "grind" } }
            ],
            "componentLibrary": { "grind": { "code": GRIND } }
        }))
        .unwrap();
        let token = CancelToken::new();
        let canceller = {
            let token = token.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                token.cancel();
            })
        };
        let started = solve_clock();
        let res = solve_steady(
            &c,
            SteadyOptions {
                cancel: Some(token),
                ..Default::default()
            },
        );
        let elapsed = solve_clock() - started;
        canceller.join().unwrap();
        // Every residual and FD Jacobian column costs ~10⁴ flashes per
        // branch, so an uncancelled solve keeps grinding.  The solve thread
        // spends at most the 100 ms before the cancel, wall time being an
        // upper bound on its CPU time, plus the time a script takes to see
        // the cancel: 0.27 to 0.32 s on an M-series Mac, idle or with three
        // busy processes per core (1.8 s of wall time then).  The bound is
        // loose for CI; the mid-invocation
        // interruption itself is pinned deterministically by
        // `a_cancel_during_a_script_aborts_it_promptly`.
        assert!(elapsed < Duration::from_secs(2), "took {elapsed:?}");
        let res = res.expect("a cancelled solve returns its partial result");
        assert_eq!(res.aborted, Some(true));
        assert!(!res.converged);
    }
}
