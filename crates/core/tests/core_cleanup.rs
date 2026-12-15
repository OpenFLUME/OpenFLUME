//! Port of `coreCleanup.test.ts`: the bounded core cleanup —
//!  - user-component definitions (purity, loud failure on unknown entries);
//!  - FluidAssignment identity (context-level; the standalone factory cases are
//!    in `fluid_assignment.rs`);
//!  - non-real user branch heat receiving the branch fluid + upstream P;
//!  - atomic real-fluid boundary updates (`transient::apply_boundary_conditions`);
//!  - controller-runtime anti-windup, runtime physical guards and duplicate
//!    target protection.
//!
//! Not portable: "compiles a fresh definition per branch so closure state is
//! isolated" relies on JavaScript closures over a mutable `let calls`; user
//! components here are Rhai functions, which cannot capture mutable state at
//! all, so the isolation holds by construction (a script-level `let` is not
//! visible inside `fn` bodies).  The TS `vi`-style fluid stubs of the
//! boundary-update cases are replaced by real EOS states: a two-phase-dome
//! failure for the atomicity case.

use openflume_core::math::DetMath;

mod support;

use openflume_core::components::Valve;
use openflume_core::config::decode_network_config;
use openflume_core::controller_runtime::ControllerRuntime;
use openflume_core::fluids::{FluidModelExt, create_fluid_model_from_spec};
use openflume_core::schema::NetworkConfig;
use openflume_core::solver::{
    SolverContext, SteadyOptions, build_solver_context, create_initial_state, solve_steady,
};
use openflume_core::transient::apply_boundary_conditions;
use serde_json::{Value, json};
use support::solve::cfg;

const K_CODE: &str = r#"
    const metadata = #{ name: "kRes", params: [#{ name: "K", "default": 8 }] };
    fn pressure_drop(args) {
        args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
    }
"#;

fn base_nodes() -> Value {
    json!([
        { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
        { "id": "M", "type": "internal", "x": 1, "y": 0, "pressure": 150000, "temperature": 300, "volume": 0.01 },
        { "id": "B", "type": "boundary", "x": 2, "y": 0, "pressure": 100000, "temperature": 300 }
    ])
}

fn two_boundary(branches: Value, extra: Value) -> NetworkConfig {
    let mut v = json!({
        "meta": { "name": "x", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
            { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 }
        ],
        "branches": branches
    });
    for (k, e) in extra.as_object().unwrap() {
        v[k] = e.clone();
    }
    decode_network_config(&v).unwrap()
}

mod component_factory {
    use super::*;
    use openflume_core::components::DropContext;

    #[test]
    fn pure_definitions_return_identical_results_for_identical_args() {
        let c = two_boundary(
            json!([{ "id": "u1", "from": "A", "to": "B",
                "component": { "type": "userComponent", "component": "kRes", "params": { "K": 8 }, "area": 0.01 } }]),
            json!({ "componentLibrary": { "kRes": { "code": K_CODE } } }),
        );
        let ctx = build_solver_context(&c).unwrap();
        let comp = &ctx.branches[0].component;
        let dctx = DropContext::default();
        let d1 = comp.pressure_drop(0.5, 998.0, 1e-3, &dctx).unwrap();
        let d2 = comp.pressure_drop(0.5, 998.0, 1e-3, &dctx).unwrap();
        assert_eq!(d1, d2); // bitwise identical for a pure callback
    }

    #[test]
    fn still_fails_loudly_on_unknown_library_entries_and_unknown_component_types() {
        let c = two_boundary(
            json!([{ "id": "u1", "from": "A", "to": "B", "component": { "type": "userComponent", "component": "ghost" } }]),
            json!({}),
        );
        let err = build_solver_context(&c)
            .map(|_| ())
            .expect_err("unknown entry")
            .to_string();
        assert!(
            err.contains("unknown componentLibrary entry \"ghost\""),
            "{err}"
        );
        // An unknown component `type` is a decode error in the typed schema.
        assert!(decode_network_config(&json!({
            "meta": { "name": "x", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 }
            ],
            "branches": [{ "id": "u1", "from": "A", "to": "B", "component": { "type": "banana" } }]
        })).is_err());
    }
}

mod fluid_assignment {
    use super::*;

    fn simple_ctx() -> SolverContext {
        let c = decode_network_config(&json!({
            "meta": { "name": "fa", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": base_nodes(),
            "branches": [
                { "id": "r1", "from": "A", "to": "M", "component": { "type": "resistance", "k": 8, "area": 0.01 } },
                { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }
            ]
        }))
        .unwrap();
        build_solver_context(&c).unwrap()
    }

    #[test]
    fn is_single_fluid_backed_every_lookup_returns_the_context_fluid_itself() {
        let ctx = simple_ctx();
        for id in ["r1", "r2"] {
            assert!(std::sync::Arc::ptr_eq(
                ctx.fluid_assignment.branch(id).unwrap(),
                &ctx.fluid
            ));
        }
        for id in ["A", "M"] {
            assert!(std::sync::Arc::ptr_eq(
                ctx.fluid_assignment.node(id).unwrap(),
                &ctx.fluid
            ));
        }
    }

    #[test]
    fn fails_loudly_on_unknown_ids() {
        let ctx = simple_ctx();
        let e = ctx
            .fluid_assignment
            .branch("ghost")
            .unwrap_err()
            .to_string();
        assert!(e.contains("unknown branch \"ghost\""), "{e}");
        let e = ctx.fluid_assignment.node("ghost").unwrap_err().to_string();
        assert!(e.contains("unknown node \"ghost\""), "{e}");
    }
}

#[test]
fn user_branch_heat_passes_the_branch_fluid_and_upstream_pressure_to_the_heat_callback() {
    // A --u1--> M --r2--> B, incompressible water (h = cp·T).  The user heat
    // callback is GATED on the fluid accessor and upstream P: without them it
    // returns 0 and M stays at 300 K; with them it returns ṁ·cp·5 W, so the
    // steady energy balance gives T_M = 300 + 5 = 305 K exactly.
    const HEAT_CODE: &str = r#"
        const metadata = #{ name: "heatedRes", params: [#{ name: "K", "default": 8 }] };
        fn pressure_drop(args) {
            args.params.K * args.mdot * abs(args.mdot) / (2.0 * args.rho * args.area * args.area)
        }
        fn heat(args) {
            if args.fluid == () || args.P == () { return 0.0; }
            let rho_up = args.fluid.density(args.P, args.Tup);
            if rho_up > 0.0 { args.mdot * args.cp * 5.0 } else { 0.0 }
        }
    "#;
    let c = decode_network_config(&json!({
        "meta": { "name": "userheat", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": base_nodes(),
        "branches": [
            { "id": "u1", "from": "A", "to": "M",
              "component": { "type": "userComponent", "component": "heatedRes", "params": { "K": 8 }, "area": 0.01 } },
            { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }
        ],
        "componentLibrary": { "heatedRes": { "code": HEAT_CODE } }
    }))
    .unwrap();
    let res = solve_steady(&c, SteadyOptions::default()).unwrap();
    assert!(res.converged);
    assert!(
        (res.nodes["M"].temperature - 305.0).abs() < 0.5e-6,
        "{}",
        res.nodes["M"].temperature
    );
}

mod apply_boundary_conditions_atomic_real_fluid_updates {
    use super::*;

    fn boundary_config(fluid: &str, node: Value) -> NetworkConfig {
        cfg(json!({
            "settings": { "mode": "transient", "dt": 1, "endTime": 1, "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "realFluid", "params": { "fluidName": fluid } },
            "nodes": [node, { "id": "B", "type": "boundary", "pressure": 1e5, "temperature": 300 }],
            "branches": [{ "id": "b1", "from": "A", "to": "B", "component": { "type": "flowSource", "massFlow": 0 } }]
        }))
    }

    #[test]
    fn commits_the_full_p_t_h_rho_mu_phase_candidate_together_on_success() {
        let c = boundary_config(
            "Nitrogen",
            json!({ "id": "A", "type": "boundary", "pressure": 1e5, "temperature": 300,
            "pressureSchedule": [[0, 1e5], [1, 2e5]] }),
        );
        let ctx = build_solver_context(&c).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        apply_boundary_conditions(&ctx, &mut st, 1.0).unwrap();
        let i = ctx.node_index["A"];
        // The model the solver built (the default backend), not a fresh HEOS
        // `RealFluid`: the candidate must be that model's (P, h) state.
        let f = create_fluid_model_from_spec(&c.fluid).unwrap();
        let h = f.enthalpy_pt(2e5, 300.0).unwrap();
        let ph = f.state_ph(2e5, h).unwrap();
        assert_eq!(st.node_p[i], 2e5);
        assert_eq!(st.node_t[i], ph.t);
        assert_eq!(st.node_h.as_ref().unwrap()[i], h);
        assert_eq!(st.node_rho[i], ph.rho);
        assert_eq!(st.node_mu[i], ph.mu);
        assert!(st.node_phase.as_ref().unwrap()[i].is_some());
    }

    #[test]
    fn throws_with_context_and_leaves_the_previous_state_untouched_on_failure() {
        // Water at exactly the saturation temperature of 1 atm: the EOS rejects
        // the PT flash ("Two-phase dome").
        let c = boundary_config(
            "Water",
            json!({ "id": "A", "type": "boundary", "pressure": 2e5, "temperature": 373.1243,
            "pressureSchedule": [[0, 2e5], [1, 101325]] }),
        );
        let ctx = build_solver_context(&c).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        let i = ctx.node_index["A"];
        let before = st.clone();
        let err = apply_boundary_conditions(&ctx, &mut st, 1.0)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(
                "real-fluid update failed for boundary node \"A\" at t=1 (P=101325, T=373.1243)"
            ),
            "{err}"
        );
        assert!(err.contains("Two-phase dome"), "{err}");
        // No mixed state: every field still holds the previous consistent values.
        assert_eq!(st.node_p[i], before.node_p[i]);
        assert_eq!(st.node_t[i], before.node_t[i]);
        assert_eq!(
            st.node_h.as_ref().unwrap()[i],
            before.node_h.as_ref().unwrap()[i]
        );
        assert_eq!(st.node_rho[i], before.node_rho[i]);
        assert_eq!(st.node_mu[i], before.node_mu[i]);
        assert_eq!(
            st.node_phase.as_ref().unwrap()[i],
            before.node_phase.as_ref().unwrap()[i]
        );
    }

    #[test]
    fn uses_boundary_quality_when_pressure_changes_on_a_saturated_boundary() {
        let c = boundary_config(
            "Nitrogen",
            json!({ "id": "A", "type": "boundary", "pressure": 101325, "quality": 0.25,
            "pressureSchedule": [[0, 101325], [1, 150000]] }),
        );
        let ctx = build_solver_context(&c).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        apply_boundary_conditions(&ctx, &mut st, 1.0).unwrap();
        let i = ctx.node_index["A"];
        let f = create_fluid_model_from_spec(&c.fluid).unwrap();
        let expected_h = f.enthalpy_pq(150000.0, 0.25).unwrap();
        assert!((st.node_h.as_ref().unwrap()[i] - expected_h).abs() < 0.5e-6);
        let q = st.node_quality.as_ref().unwrap()[i].unwrap();
        assert!((q - 0.25).abs() < 0.5e-6, "{q}");
    }
}

mod controller_runtime {
    use super::*;
    use serde_json::json;

    fn valve_config(controllers: Value) -> NetworkConfig {
        decode_network_config(&json!({
            "meta": { "name": "ctrl", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.1, "tolerance": 1e-9, "maxIterations": 100 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": base_nodes(),
            "branches": [
                { "id": "v1", "from": "A", "to": "M", "component": { "type": "valve", "area": 0.01, "cd": 0.6, "position": 0.5 } },
                { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } }
            ],
            "controllers": controllers
        }))
        .unwrap()
    }

    fn pid(
        id: &str,
        sense: Value,
        setpoint: f64,
        gains: Value,
        output: Value,
        limits: Option<Value>,
    ) -> Value {
        let mut c = json!({ "id": id, "type": "pid", "sense": sense, "setpoint": setpoint, "gains": gains, "output": output });
        if let Some(l) = limits {
            c["limits"] = l;
        }
        c
    }

    fn mass_flow_sense() -> Value {
        json!({ "kind": "branch", "id": "v1", "quantity": "massFlow" })
    }

    fn close(a: f64, b: f64, digits: i32) {
        assert!((a - b).abs() < 0.5 * 10f64.dpowi(-digits), "{a} vs {b}");
    }

    #[test]
    fn conditional_integration_no_windup_while_saturated_immediate_recovery_on_error_reversal() {
        let c = valve_config(json!([pid(
            "c",
            mass_flow_sense(),
            10.0,
            json!({ "kp": 0, "ki": 1, "kd": 0 }),
            json!({ "kind": "valvePosition", "id": "v1" }),
            Some(json!({ "min": 0.1, "max": 1 }))
        )]));
        let mut ctx = build_solver_context(&c).unwrap();
        let j = ctx.branch_index["v1"];
        let mut rt = ControllerRuntime::new(&c, &ctx).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        // Deep saturation: error = +10 for five executions.  Plain integration
        // would accumulate I = 50; conditional integration pins the integral so
        // the output sits exactly ON the limit.
        st.mdots[j] = 0.0;
        for _ in 0..5 {
            rt.execute_pid(&mut ctx, &st, 1.0).unwrap();
        }
        assert_eq!(rt.final_outputs()["c"], 1.0);
        // Error reverses to −0.5: with a wound-up integral the output would stay
        // pinned for ~100 executions; with anti-windup it leaves in ONE.
        st.mdots[j] = 10.5;
        rt.execute_pid(&mut ctx, &st, 1.0).unwrap();
        close(rt.final_outputs()["c"], 0.5, 12);
    }

    #[test]
    fn clamps_a_valve_position_output_to_the_physical_range_even_without_configured_limits() {
        let c = valve_config(json!([pid(
            "c",
            mass_flow_sense(),
            10.0,
            json!({ "kp": 1, "ki": 0, "kd": 0 }),
            json!({ "kind": "valvePosition", "id": "v1" }),
            None
        )]));
        let mut ctx = build_solver_context(&c).unwrap();
        let j = ctx.branch_index["v1"];
        let mut rt = ControllerRuntime::new(&c, &ctx).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        st.mdots[j] = 0.0; // error = +10 → raw output 10
        rt.execute_pid(&mut ctx, &st, 1.0).unwrap();
        assert_eq!(rt.final_outputs()["c"], 1.0);
        let valve = ctx.branches[j]
            .component
            .as_any()
            .downcast_ref::<Valve>()
            .unwrap();
        assert_eq!(valve.position_override, Some(1.0));
        st.mdots[j] = 20.0; // error = −10 → raw −10 → clamped to 0
        rt.execute_pid(&mut ctx, &st, 1.0).unwrap();
        assert_eq!(rt.final_outputs()["c"], 0.0);
    }

    #[test]
    fn rejects_a_non_positive_boundary_pressure_output_at_runtime() {
        let c = valve_config(json!([pid(
            "c",
            json!({ "kind": "node", "id": "M", "quantity": "pressure" }),
            100000.0,
            json!({ "kp": 1, "ki": 0, "kd": 0 }),
            json!({ "kind": "boundaryPressure", "id": "A" }),
            None
        )]));
        let mut ctx = build_solver_context(&c).unwrap();
        let mut rt = ControllerRuntime::new(&c, &ctx).unwrap();
        let st = create_initial_state(&ctx, &c).unwrap(); // sense reads 1.5e5 → error = −5e4
        let e = rt.execute_pid(&mut ctx, &st, 1.0).unwrap_err().to_string();
        assert!(e.contains("non-positive boundary pressure"), "{e}");
        // The invalid output must NOT have been written to the override map.
        assert!(!ctx.boundary_pressure_override.contains_key("A"));
    }

    #[test]
    fn throws_on_a_non_finite_output() {
        let c = valve_config(json!([pid(
            "c",
            mass_flow_sense(),
            10.0,
            json!({ "kp": 1, "ki": 0, "kd": 0 }),
            json!({ "kind": "valvePosition", "id": "v1" }),
            None
        )]));
        let mut ctx = build_solver_context(&c).unwrap();
        let j = ctx.branch_index["v1"];
        let mut rt = ControllerRuntime::new(&c, &ctx).unwrap();
        let mut st = create_initial_state(&ctx, &c).unwrap();
        st.mdots[j] = f64::NAN;
        let e = rt.execute_pid(&mut ctx, &st, 1.0).unwrap_err().to_string();
        assert!(e.contains("non-finite output"), "{e}");
    }

    #[test]
    fn rejects_duplicate_actuation_targets_at_construction_naming_both_controllers() {
        let ctrl = |id: &str| {
            pid(
                id,
                json!({ "kind": "node", "id": "M", "quantity": "pressure" }),
                1e5,
                json!({ "kp": 1, "ki": 0, "kd": 0 }),
                json!({ "kind": "valvePosition", "id": "v1" }),
                None,
            )
        };
        let c = valve_config(json!([ctrl("c1"), ctrl("c2")]));
        let ctx = build_solver_context(&c).unwrap();
        let e = ControllerRuntime::new(&c, &ctx).unwrap_err().to_string();
        assert!(
            e.contains(
                "Controllers \"c1\" and \"c2\" both write output target \"valvePosition:v1\""
            ),
            "{e}"
        );
    }

    #[test]
    fn create_initial_state_builds_a_state_usable_with_the_controller_runtime() {
        let c = valve_config(json!([]));
        let ctx = build_solver_context(&c).unwrap();
        assert_eq!(create_initial_state(&ctx, &c).unwrap().mdots.len(), 2);
    }
}
