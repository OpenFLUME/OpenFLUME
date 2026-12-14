//! Port of `src/core/__tests__/controllers.test.ts` — the PID controller layer.
//!
//! The validation block and the actuation cases (transient solves through
//! `controller_runtime`), each with its embedded `validate_network(cfg) == []`
//! assertion, all run.
//!
//! Type-level rejections of the TS validation table (`type: "bangbang"`,
//! `on: "stepStart"` on a PID controller, `quantity: "enthalpy"`, a node
//! quantity on a branch sense, `kind` outside the union) are decode errors in
//! the typed schema; the remaining reference/range/steady-mode rows run here.

mod support;

use openflume_core::config::decode_network_config;
use openflume_core::schema::{ControllerConfig, NetworkConfig};
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

fn nodes() -> Value {
    json!([
        { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
        { "id": "M", "type": "internal", "x": 0.5, "y": 0, "pressure": 150000, "temperature": 300, "volume": 0.01 },
        { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 },
    ])
}

fn make_valve_config(controller: Value) -> Value {
    json!({
        "meta": { "name": "ctrl-valve", "version": 2 },
        "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.3, "tolerance": 1e-9, "maxIterations": 200 },
        "fluid": { "model": "incompressible", "preset": "water" },
        "nodes": nodes(),
        "branches": [
            { "id": "v1", "from": "A", "to": "M",
              "component": { "type": "valve", "area": 0.01, "cd": 0.6, "position": 0.5 } },
            { "id": "r2", "from": "M", "to": "B",
              "component": { "type": "resistance", "k": 8, "area": 0.01 } },
        ],
        "controllers": [controller],
    })
}

const R2_QUAD: f64 = 8.0 / (2.0 * 998.0 * 0.01 * 0.01); // Pa per (kg/s)²

fn valve_quad(pos: f64) -> f64 {
    let cd_a = 0.6 * 0.01 * pos;
    1.0 / (2.0 * 998.0 * cd_a * cd_a)
}

fn solve(config: &Value) -> openflume_core::schema::TransientResult {
    support::solve::transient(&decode_network_config(config).unwrap())
}

fn out(res: &openflume_core::schema::TransientResult, id: &str) -> f64 {
    res.final_controller_outputs.as_ref().unwrap()[id]
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

mod pid_controllers_valve_actuation {
    use super::*;

    #[test]
    fn network_validates_and_the_valve_controller_is_wired() {
        let cfg = make_valve_config(json!({
            "id": "vpc", "type": "pid",
            "sense": { "kind": "branch", "id": "v1", "quantity": "massFlow" },
            "setpoint": 60, "gains": { "kp": 0.01, "ki": 0.5, "kd": 0 },
            "output": { "kind": "valvePosition", "id": "v1" },
            "limits": { "min": 0.1, "max": 1 }, "initialOutput": 0.3,
        }));
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }

    fn vpc(setpoint: f64, initial: f64) -> Value {
        make_valve_config(json!({
            "id": "vpc", "type": "pid",
            "sense": { "kind": "branch", "id": "v1", "quantity": "massFlow" },
            "setpoint": setpoint, "gains": { "kp": 0.01, "ki": 0.5, "kd": 0 },
            "output": { "kind": "valvePosition", "id": "v1" },
            "limits": { "min": 0.1, "max": 1 }, "initialOutput": initial,
        }))
    }

    #[test]
    fn opens_the_valve_toward_an_unreachable_flow_setpoint_and_clamps_at_the_max_limit() {
        // Setpoint 60 kg/s > wide-open flow ≈ 43 kg/s.
        let res = solve(&vpc(60.0, 0.3));
        assert!(res.converged);
        let m = &res.branches["v1"].mdot;
        assert_close!(m[1], (1e5 / (valve_quad(0.3) + R2_QUAD)).sqrt(), 6);
        assert!(m[m.len() - 1] > m[1]);
        assert_eq!(out(&res, "vpc"), 1.0);
        assert_close!(
            m[m.len() - 1],
            (1e5 / (valve_quad(1.0) + R2_QUAD)).sqrt(),
            4
        );
    }

    #[test]
    fn closes_the_valve_to_the_min_limit_when_the_setpoint_is_below_the_achievable_flow() {
        let res = solve(&vpc(5.0, 0.8));
        assert!(res.converged);
        let m = &res.branches["v1"].mdot;
        assert_close!(m[1], (1e5 / (valve_quad(0.8) + R2_QUAD)).sqrt(), 6);
        assert_eq!(out(&res, "vpc"), 0.1);
        assert!(m[m.len() - 1] < m[1]);
        assert_close!(
            m[m.len() - 1],
            (1e5 / (valve_quad(0.1) + R2_QUAD)).sqrt(),
            4
        );
    }
}

mod pid_controllers_flow_source_actuation {
    use super::*;

    fn config() -> Value {
        json!({
            "meta": { "name": "ctrl-flowsource", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.2, "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": [
                { "id": "A", "type": "boundary", "x": 0, "y": 0, "pressure": 200000, "temperature": 300 },
                { "id": "M", "type": "internal", "x": 0.5, "y": 0, "pressure": 100000, "temperature": 300, "volume": 0.01 },
                { "id": "B", "type": "boundary", "x": 1, "y": 0, "pressure": 100000, "temperature": 300 },
            ],
            "branches": [
                { "id": "fs", "from": "A", "to": "M",
                  "component": { "type": "flowSource", "massFlow": 10, "massFlowSchedule": [[0, 10], [1, 10]] } },
                { "id": "r2", "from": "M", "to": "B",
                  "component": { "type": "resistance", "k": 8, "area": 0.01 } },
            ],
            "controllers": [{
                "id": "fc", "type": "pid",
                "sense": { "kind": "node", "id": "M", "quantity": "pressure" },
                "setpoint": 150000, "gains": { "kp": 0, "ki": 0.05, "kd": 0 },
                "output": { "kind": "flowRate", "id": "fs" }, "initialOutput": 10,
            }],
        })
    }

    #[test]
    fn network_validates() {
        assert_eq!(validate(&config()), Vec::<String>::new());
    }

    #[test]
    fn drives_the_flow_source_toward_a_pressure_setpoint_override_applies_to_the_next_step() {
        let res = solve(&config());
        assert!(res.converged);
        let m = &res.branches["fs"].mdot;
        // Step 1 runs with the seeded initialOutput; the override written
        // after step 1 applies from step 2.
        assert_close!(m[1], 10.0, 9);
        let e1 = 150000.0 - (100000.0 + R2_QUAD * 100.0);
        assert_close!(m[2], 0.05 * e1 * 0.01, 6);
        let m_star = (50000.0 / R2_QUAD).sqrt();
        assert_close!(m[m.len() - 1], m_star, 1);
        assert_close!(out(&res, "fc"), m_star, 1);
    }
}

mod pid_controllers_boundary_pressure_actuation {
    use super::*;

    fn config() -> Value {
        json!({
            "meta": { "name": "ctrl-boundary", "version": 2 },
            "settings": { "mode": "transient", "dt": 0.01, "endTime": 0.2, "tolerance": 1e-9, "maxIterations": 200 },
            "fluid": { "model": "incompressible", "preset": "water" },
            "nodes": nodes(),
            "branches": [
                { "id": "r1", "from": "A", "to": "M", "component": { "type": "resistance", "k": 8, "area": 0.01 } },
                { "id": "r2", "from": "M", "to": "B", "component": { "type": "resistance", "k": 8, "area": 0.01 } },
            ],
            "controllers": [{
                "id": "bc", "type": "pid",
                "sense": { "kind": "branch", "id": "r1", "quantity": "massFlow" },
                "setpoint": 40, "gains": { "kp": 0, "ki": 5e5, "kd": 0 },
                "output": { "kind": "boundaryPressure", "id": "A" },
                "limits": { "min": 1.2e5, "max": 3e5 }, "initialOutput": 200000,
            }],
        })
    }

    #[test]
    fn network_validates() {
        assert_eq!(validate(&config()), Vec::<String>::new());
    }

    #[test]
    fn raises_the_upstream_boundary_pressure_toward_a_flow_setpoint() {
        let res = solve(&config());
        assert!(res.converged);
        let m = &res.branches["r1"].mdot;
        assert_close!(m[1], (1e5 / (2.0 * R2_QUAD)).sqrt(), 6);
        assert_close!(m[m.len() - 1], 40.0, 1);
        let p_star = 1e5 + 2.0 * R2_QUAD * 40.0 * 40.0;
        let bc = out(&res, "bc");
        assert_close!(bc, p_star, -3);
        assert!((1.2e5..=3e5).contains(&bc));
    }
}

mod pid_controllers_validation {
    use super::*;

    fn base() -> Value {
        make_valve_config(json!({
            "id": "c", "type": "pid",
            "sense": { "kind": "node", "id": "M", "quantity": "pressure" },
            "setpoint": 150000, "gains": { "kp": 1e-6, "ki": 0, "kd": 0 },
            "output": { "kind": "valvePosition", "id": "v1" },
        }))
    }

    #[test]
    fn accepts_a_well_formed_controller() {
        assert_eq!(validate(&base()), Vec::<String>::new());
    }

    #[test]
    fn rejects_bad_references_kinds_ranges_and_steady_mode() {
        // (mutation of the controller JSON, expected message fragment)
        type Mutation = Box<dyn Fn(&mut Value)>;
        let cases: Vec<(Mutation, &str)> = vec![
            (
                Box::new(|c| {
                    c["sense"] = json!({ "kind": "node", "id": "ghost", "quantity": "pressure" })
                }),
                "sense references missing node: ghost",
            ),
            (
                Box::new(|c| {
                    c["sense"] = json!({ "kind": "branch", "id": "ghost", "quantity": "massFlow" })
                }),
                "sense references missing branch: ghost",
            ),
            (
                Box::new(|c| c["output"] = json!({ "kind": "valvePosition", "id": "r2" })),
                "must be a valve branch",
            ),
            (
                Box::new(|c| c["output"] = json!({ "kind": "flowRate", "id": "v1" })),
                "must be a flowSource branch",
            ),
            (
                Box::new(|c| c["output"] = json!({ "kind": "boundaryPressure", "id": "M" })),
                "must be a boundary node",
            ),
            (
                Box::new(|c| c["output"] = json!({ "kind": "heatInput", "id": "ghost" })),
                "output references missing node: ghost",
            ),
            (
                Box::new(|c| c["limits"] = json!({ "min": 1, "max": 0 })),
                "limits.min must be <= limits.max",
            ),
        ];
        for (mutate, fragment) in &cases {
            let mut cfg = base();
            mutate(&mut cfg["controllers"][0]);
            let errs = validate(&cfg);
            assert!(
                errs.iter().any(|e| e.contains(fragment)),
                "expected {fragment:?} in {errs:?}"
            );
        }

        // Steady mode: controllers are transient-only.
        let mut steady = base();
        steady["settings"] = json!({ "mode": "steady", "tolerance": 1e-9, "maxIterations": 200 });
        assert!(
            validate(&steady)
                .iter()
                .any(|e| e.contains("Controllers require settings.mode \"transient\""))
        );
    }

    #[test]
    fn rejects_non_finite_setpoint_and_gains() {
        // Infinity / NaN are not JSON: poison the decoded config.
        let mut cfg: NetworkConfig = decode_network_config(&base()).unwrap();
        if let Some(ControllerConfig::Pid(p)) = cfg.controllers.as_mut().and_then(|c| c.first_mut())
        {
            p.setpoint = f64::INFINITY;
            p.gains.kd = f64::NAN;
        }
        let errs = validate_network(&cfg);
        assert!(
            errs.iter()
                .any(|e| e.contains("setpoint must be a finite number"))
        );
        assert!(
            errs.iter()
                .any(|e| e.contains("gains.kd must be a finite number"))
        );
    }

    #[test]
    fn closed_enum_rows_of_the_ts_table_are_decode_errors() {
        for mutate in [
            (|c: &mut Value| c["type"] = json!("bangbang")) as fn(&mut Value),
            |c| c["on"] = json!("stepStart"),
            |c| c["sense"] = json!({ "kind": "node", "id": "M", "quantity": "enthalpy" }),
            |c| c["sense"] = json!({ "kind": "branch", "id": "v1", "quantity": "pressure" }),
        ] {
            let mut cfg = base();
            mutate(&mut cfg["controllers"][0]);
            assert!(decode_network_config(&cfg).is_err());
        }
    }
}
