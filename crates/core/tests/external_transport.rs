//! Port of `src/core/__tests__/externalTransport.test.ts` — real fluids that
//! declare `fluid.params.transport = "external"`.
//!
//! R21 (Freon-21) has density, specific heat and enthalpy in CoolProp but no
//! viscosity or conductivity.  It is rejected by default.  A flowSource-driven
//! thermal network with a custom convection expression that carries its own
//! transport can opt in, and validation then protects the promise.
//!
//! The validation block runs now; the solve block (marched-exponential
//! convergence of an R21 wall-heated tube) needs the heos adapter and the
//! steady solver and stays an `#[ignore]`d stub.

use openflume_core::config::decode_network_config;
use openflume_core::validate::validate_network;
use serde_json::{Value, json};

const P0: f64 = 1.5e6;

struct Opts {
    /// `None` = "external"; `Some(None)` = omitted; `Some(Some(s))` = `s`.
    transport: Option<Option<&'static str>>,
    n_seg: usize,
    mdot: f64,
    expression: Option<&'static str>,
    h: Option<f64>,
    corr: Option<Value>,
    pipe: bool,
    fluid_name: &'static str,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            transport: None,
            n_seg: 4,
            mdot: 0.02,
            expression: None,
            h: None,
            corr: None,
            pipe: false,
            fluid_name: "R21",
        }
    }
}

fn r21_tube(opts: Opts) -> Value {
    let n = opts.n_seg;
    let a = 0.1;
    let transport = opts.transport.unwrap_or(Some("external"));
    let mut nodes = vec![json!({ "id": "in", "type": "boundary", "x": 0, "y": 0,
                                 "pressure": P0, "temperature": 300 })];
    let mut branches = Vec::new();
    let mut conductors = Vec::new();
    let mut prev = "in".to_string();
    for j in 1..=n {
        nodes.push(
            json!({ "id": format!("f{j}"), "type": "internal", "x": j, "y": 0,
                           "pressure": P0, "temperature": 300, "volume": 1e-6 }),
        );
        // The first branch imposes the flow.  The others are viscosity-free
        // resistances, which also fix the node pressures (a chain of
        // flowSources leaves them undetermined).
        let component = if opts.pipe && j == 2 {
            json!({ "type": "pipe", "length": 1, "diameter": 0.01, "roughness": 1e-5 })
        } else if j == 1 {
            json!({ "type": "flowSource", "massFlow": opts.mdot })
        } else {
            json!({ "type": "resistance", "k": 0.01, "area": 1e-4 })
        };
        branches.push(
            json!({ "id": format!("b{j}"), "from": prev, "to": format!("f{j}"),
                              "component": component }),
        );
        let area = a / n as f64;
        let ty = if let Some(corr) = &opts.corr {
            json!({ "kind": "convection", "area": area, "correlation": corr })
        } else if let Some(h) = opts.h {
            json!({ "kind": "convection", "area": area, "h": h })
        } else {
            json!({ "kind": "convection", "area": area, "correlation": {
                "model": "custom", "diameter": 0.01,
                "expression": opts.expression.unwrap_or("params.h0"),
                "params": { "h0": 500 } } })
        };
        conductors.push(
            json!({ "id": format!("c{j}"), "from": format!("f{j}"), "to": "wall", "type": ty }),
        );
        prev = format!("f{j}");
    }
    nodes.push(json!({ "id": "out", "type": "boundary", "x": n + 1, "y": 0,
                       "pressure": P0, "temperature": 300 }));
    branches.push(json!({ "id": "bo", "from": prev, "to": "out",
                          "component": { "type": "resistance", "k": 0.01, "area": 1e-4 } }));
    let mut params = json!({ "fluidName": opts.fluid_name });
    if let Some(t) = transport {
        params["transport"] = json!(t);
    }
    json!({
        "meta": { "name": "r21 external transport", "version": 2 },
        "settings": { "mode": "steady", "tolerance": 1e-9, "maxIterations": 300, "relaxation": 0.9 },
        "fluid": { "model": "realFluid", "params": params },
        "nodes": nodes,
        "solidNodes": [{ "id": "wall", "type": "ambient", "x": 0, "y": 100, "temperature": 340 }],
        "conductors": conductors,
        "branches": branches,
    })
}

fn validate(config: &Value) -> Vec<String> {
    validate_network(&decode_network_config(config).unwrap())
}

mod external_transport_fluids_validation {
    use super::*;

    #[test]
    fn still_rejects_r21_by_default_and_the_message_names_the_opt_in() {
        let errs = validate(&r21_tube(Opts {
            transport: Some(None),
            ..Opts::default()
        }));
        assert!(
            errs.iter()
                .any(|e| e.contains("\"R21\"") && e.contains("no viscosity"))
        );
        assert!(errs.iter().any(|e| e.contains("transport = \"external\"")));
    }

    #[test]
    fn accepts_r21_declared_external_in_a_flow_source_network_with_a_custom_h() {
        assert_eq!(validate(&r21_tube(Opts::default())), Vec::<String>::new());
    }

    #[test]
    fn accepts_a_literal_h_convection_conductor_on_an_external_fluid() {
        let cfg = r21_tube(Opts {
            h: Some(500.0),
            ..Opts::default()
        });
        assert_eq!(validate(&cfg), Vec::<String>::new());
    }

    #[test]
    fn allows_a_user_param_that_happens_to_be_called_mu() {
        // params.mu is not declared, but the check is about built-in scope names.
        let cfg = r21_tube(Opts {
            expression: Some("params.mu * 0 + 500"),
            ..Opts::default()
        });
        let errs: Vec<_> = validate(&cfg)
            .into_iter()
            .filter(|e| e.contains("custom h expression"))
            .collect();
        assert_eq!(errs, Vec::<String>::new());
    }

    #[test]
    fn rejects_pipe_friction_on_an_external_fluid_with_a_clear_error() {
        let errs = validate(&r21_tube(Opts {
            pipe: true,
            ..Opts::default()
        }));
        assert!(
            errs.iter().any(|e| e.contains("Branch b2")
                && e.contains("\"pipe\"")
                && e.contains("viscosity"))
        );
    }

    #[test]
    fn rejects_a_built_in_convection_correlation_on_an_external_fluid() {
        let cfg = r21_tube(Opts {
            corr: Some(json!({ "model": "dittusBoelter", "diameter": 0.01 })),
            ..Opts::default()
        });
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.contains("dittusBoelter") && e.contains("viscosity"))
        );
    }

    #[test]
    fn rejects_a_custom_expression_that_reads_the_absent_built_in_transport() {
        for expr in [
            "0.023 * (G * D / mu)^0.8 * k / D",
            "Re * 0 + 500",
            "Pr * 0 + 500",
            "k / D",
        ] {
            let errs = validate(&r21_tube(Opts {
                expression: Some(expr),
                ..Opts::default()
            }));
            assert!(
                errs.iter().any(|e| e.contains("custom h expression reads")),
                "{expr}: {errs:?}"
            );
        }
    }

    #[test]
    fn rejects_an_unknown_transport_declaration() {
        let cfg = r21_tube(Opts {
            transport: Some(Some("builtin")),
            ..Opts::default()
        });
        assert!(
            validate(&cfg)
                .iter()
                .any(|e| e.contains("params.transport must be"))
        );
    }

    #[test]
    fn does_not_change_the_verdict_on_a_fluid_that_has_transport_and_no_declaration() {
        let cfg = r21_tube(Opts {
            transport: Some(None),
            fluid_name: "Water",
            ..Opts::default()
        });
        let errs: Vec<_> = validate(&cfg)
            .into_iter()
            .filter(|e| e.contains("viscosity"))
            .collect();
        assert_eq!(errs, Vec::<String>::new());
    }
}

mod external_transport_fluids_solve {
    use super::*;

    #[test]
    fn the_wall_heated_tubes_validate() {
        for n in [50, 100] {
            let cfg = r21_tube(Opts {
                n_seg: n,
                ..Opts::default()
            });
            assert_eq!(validate(&cfg), Vec::<String>::new());
        }
    }

    #[test]
    #[ignore = "pending: heos adapter + solver port"]
    fn solves_an_r21_wall_heated_tube_and_converges_to_the_marched_exponential_approach() {
        // TS: 50- and 100-segment solves vs an RK4 march of dT/dA =
        // h(Tw − T)/(ṁ cp(T)) with the same EOS: e2 < 0.6 e1,
        // |2·T2 − T1 − T| < 0.05, and the wall heat equals the enthalpy rise
        // to 1e-3.
        unimplemented!("externalTransport › solve");
    }
}
