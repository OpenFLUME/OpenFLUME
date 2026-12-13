//! Port of the validation half of `src/core/__tests__/multiFluid.test.ts`.
//!
//! The "FluidAssignment identity" cases are in `fluid_assignment.rs` (the
//! `build_solver_context` ones stay pending there with the solver port); the
//! solve of the two-loop heat exchanger is a solver case and stays an
//! `#[ignore]`d stub next to its `validate_network == []` assertion.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn pipe(id: &str, from: &str, to: &str, length: f64, diameter: f64) -> Value {
    json!({ "id": id, "from": from, "to": to,
            "component": { "type": "pipe", "length": length, "diameter": diameter, "roughness": 1e-5 } })
}

fn two_loop_hx() -> Value {
    json!({
        "meta": { "name": "two-loop-hx", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-8, "maxIterations": 500, "relaxation": 0.9 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "fluids": { "oil": { "model": "incompressible", "params": { "rho": 850, "mu": 0.03, "cp": 2000 } } },
        "nodes": [
            { "id": "w_in", "type": "boundary", "x": 0, "y": 1, "pressure": 200_000, "temperature": 290 },
            { "id": "w_j", "type": "internal", "x": 1, "y": 1, "pressure": 150_000, "temperature": 290, "volume": 0.001 },
            { "id": "w_out", "type": "boundary", "x": 2, "y": 1, "pressure": 100_000, "temperature": 290 },
            { "id": "o_in", "type": "boundary", "x": 0, "y": 0, "pressure": 200_000, "temperature": 360, "fluid": "oil" },
            { "id": "o_j", "type": "internal", "x": 1, "y": 0, "pressure": 150_000, "temperature": 360, "volume": 0.001, "fluid": "oil" },
            { "id": "o_out", "type": "boundary", "x": 2, "y": 0, "pressure": 100_000, "temperature": 360, "fluid": "oil" },
        ],
        "solidNodes": [
            { "id": "wall", "type": "solid", "x": 1, "y": 0.5, "temperature": 325, "mass": 1, "cp": 500 },
        ],
        "conductors": [
            { "id": "cv_w", "from": "w_j", "to": "wall", "type": { "kind": "convection", "h": 800, "area": 0.05 } },
            { "id": "cv_o", "from": "o_j", "to": "wall", "type": { "kind": "convection", "h": 400, "area": 0.05 } },
        ],
        "branches": [
            pipe("w1", "w_in", "w_j", 0.5, 0.02),
            pipe("w2", "w_j", "w_out", 0.5, 0.02),
            pipe("o1", "o_in", "o_j", 0.5, 0.02),
            pipe("o2", "o_j", "o_out", 0.5, 0.02),
        ],
    })
}

fn single_fluid_pipe() -> Value {
    json!({
        "meta": { "name": "single", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 100 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": [
            { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200_000, "temperature": 300 },
            { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100_000, "temperature": 300 },
        ],
        "branches": [pipe("p1", "A", "B", 1.0, 0.02)],
    })
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

mod two_isolated_incompressible_continua_coupled_by_a_wall {
    use super::*;

    #[test]
    fn validates() {
        assert_eq!(validate(&two_loop_hx()), Vec::<String>::new());
    }

    #[test]
    fn assigns_distinct_models_and_solves_with_per_continuum_density() {
        use openflume_core::solver::{
            SteadyOptions, build_solver_context, create_initial_state, solve_steady,
        };
        use std::sync::Arc;
        let config = decode_network_config(&two_loop_hx()).unwrap();
        assert!(validate_network(&config).is_empty());
        let ctx = build_solver_context(&config).unwrap();
        let fa = &ctx.fluid_assignment;
        assert!(Arc::ptr_eq(fa.node("w_j").unwrap(), &ctx.fluid));
        assert!(!Arc::ptr_eq(fa.node("o_j").unwrap(), &ctx.fluid));
        assert!(Arc::ptr_eq(fa.branch("o1").unwrap(), fa.node("o_in").unwrap()));
        assert!(Arc::ptr_eq(fa.branch("w1").unwrap(), &ctx.fluid));
        let state = create_initial_state(&ctx, &config).unwrap();
        let rho = |id: &str| state.node_rho[ctx.node_idx(id).unwrap()];
        assert!((rho("w_j") - 998.0).abs() < 0.5e-6);
        assert!((rho("o_j") - 850.0).abs() < 0.5e-6);
        let res = solve_steady(&config, SteadyOptions::default()).unwrap();
        assert!(res.converged);
        assert!((res.nodes["w_j"].density - 998.0).abs() < 0.5e-4);
        assert!((res.nodes["o_j"].density - 850.0).abs() < 0.5e-4);
        assert!(res.nodes["o_j"].temperature < 360.0);
        assert!(res.nodes["w_j"].temperature > 290.0);
        assert!(res.nodes["w_j"].temperature < res.nodes["o_j"].temperature);
    }
}

mod multi_fluid_validation {
    use super::*;

    #[test]
    fn rejects_a_branch_that_joins_unlike_fluids() {
        let mut config = two_loop_hx();
        config["branches"]
            .as_array_mut()
            .unwrap()
            .push(pipe("mix", "w_j", "o_j", 0.2, 0.01));
        let errors = validate(&config);
        assert!(
            errors
                .iter()
                .any(|e| e.contains("connects different fluids"))
        );
        assert!(errors.iter().any(|e| e.contains("mix")));
    }

    #[test]
    fn accepts_mixed_eos_classes_unlike_fluids_couple_only_through_walls() {
        let mut config = single_fluid_pipe();
        config["fluids"] = json!({ "n2": { "model": "idealGas", "preset": "air" } });
        assert_eq!(validate(&config), Vec::<String>::new());
    }

    #[test]
    fn rejects_species_transport_when_named_fluids_are_present() {
        let config = json!({
            "meta": { "name": "species-multi", "version": 2 },
            "settings": { "mode": "steady", "tolerance": 1e-6, "maxIterations": 100 },
            "fluid": { "model": "idealGas", "preset": "air" },
            "fluids": { "extra": { "model": "idealGas", "preset": "air" } },
            "species": { "names": ["N2", "O2"], "molecularWeights": [0.028, 0.032] },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 1e5, "temperature": 300 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 1e5, "temperature": 300 },
            ],
            "branches": [{ "id": "b1", "from": "A", "to": "B",
                           "component": { "type": "orifice", "area": 0.001, "cd": 0.6 } }],
        });
        assert!(
            validate(&config)
                .iter()
                .any(|e| e.contains("not supported in multi-fluid networks"))
        );
    }

    #[test]
    fn rejects_a_node_that_names_a_missing_fluid() {
        let mut config = single_fluid_pipe();
        config["nodes"][0]["fluid"] = json!("ghost");
        assert!(
            validate(&config)
                .iter()
                .any(|e| e.contains("unknown fluid \"ghost\""))
        );
    }

    #[test]
    fn rejects_an_empty_named_fluid_key() {
        let mut config = single_fluid_pipe();
        config["fluids"] = json!({ "": { "model": "incompressible", "preset": "water" } });
        assert!(
            validate(&config)
                .iter()
                .any(|e| e.contains("Named fluid keys must be non-empty"))
        );
    }
}
